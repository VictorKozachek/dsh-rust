//! Запись журнала сессии: append-only сегменты, ротация, атомарный индекс.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use dsh_core::{SessionEvent, SessionEventEnvelope};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::error::SessionError;
use crate::layout::{FORMAT_VERSION, JournalIndex, SegmentInfo, SessionMeta, SessionPaths};

/// Сегмент закрывается по размеру (4 МиБ).
pub const DEFAULT_MAX_SEGMENT_BYTES: u64 = 4 * 1024 * 1024;

/// Сегмент закрывается по числу событий.
pub const DEFAULT_MAX_SEGMENT_EVENTS: u64 = 10_000;

/// Предел размера одного события (1 МиБ).
pub const DEFAULT_MAX_EVENT_BYTES: usize = 1024 * 1024;

/// Как часто вызывать `fsync` (в событиях): батчинг вместо syscall на каждое событие.
pub const DEFAULT_FSYNC_EVERY: usize = 64;

/// Писатель журнала сессии.
///
/// Каждый вызов [`SessionWriter::append`] дописывает одну строку в текущий сегмент; при достижении
/// предела сегмент закрывается и открывается следующий. Индекс переписывается атомарно при закрытии
/// сегмента и при `flush`.
#[derive(Debug)]
pub struct SessionWriter {
    paths: SessionPaths,
    meta: SessionMeta,
    index: JournalIndex,
    file: Option<tokio::fs::File>,
    next_seq: u64,
    segment_events: u64,
    segment_bytes: u64,
    max_segment_bytes: u64,
    max_segment_events: u64,
    max_event_bytes: usize,
    fsync_every: usize,
    pending_writes: usize,
}

impl SessionWriter {
    /// Открыть (или создать) сессию в каталоге `root`.
    ///
    /// # Errors
    ///
    /// Ошибка ввода-вывода при создании каталога или записи заголовка.
    pub async fn open(
        root: impl AsRef<Path>,
        session_id: &str,
        model: &str,
    ) -> Result<Self, SessionError> {
        let paths = SessionPaths::new(root.as_ref());
        tokio::fs::create_dir_all(paths.root()).await?;
        tokio::fs::create_dir_all(paths.artifacts()).await?;

        let meta = match paths.read_meta().await {
            Ok(meta) => meta,
            Err(SessionError::NotFound(_)) => {
                let meta = SessionMeta {
                    id: session_id.to_owned(),
                    model: model.to_owned(),
                    created_at_ms: now_ms(),
                    format_version: FORMAT_VERSION,
                    truncated_tail: false,
                    workspace_id: None,
                    role: None,
                    name: None,
                    title: None,
                    preset_id: None,
                    preset_version: None,
                    archived_at_ms: None,
                };
                paths.write_meta(&meta).await?;
                meta
            }
            Err(error) => return Err(error),
        };
        let index = paths.read_index().await?;

        Ok(Self {
            next_seq: index.last_seq() + 1,
            paths,
            meta,
            index,
            file: None,
            segment_events: 0,
            segment_bytes: 0,
            max_segment_bytes: DEFAULT_MAX_SEGMENT_BYTES,
            max_segment_events: DEFAULT_MAX_SEGMENT_EVENTS,
            max_event_bytes: DEFAULT_MAX_EVENT_BYTES,
            fsync_every: DEFAULT_FSYNC_EVERY,
            pending_writes: 0,
        })
    }

    /// Открыть сессию с готовым заголовком (воркспейс, роль, пресет).
    ///
    /// Если `meta.json` уже есть, заголовок не перезаписывается: правка метаданных — отдельная операция.
    ///
    /// # Errors
    ///
    /// Ошибки ввода-вывода при создании каталога или записи заголовка.
    pub async fn open_with_meta(
        root: impl AsRef<Path>,
        meta: SessionMeta,
    ) -> Result<Self, SessionError> {
        let paths = SessionPaths::new(root.as_ref());
        tokio::fs::create_dir_all(paths.root()).await?;
        tokio::fs::create_dir_all(paths.artifacts()).await?;
        if !paths.meta().exists() {
            paths.write_meta(&meta).await?;
        }
        let mut writer = Self::open(paths.root(), &meta.id, &meta.model).await?;
        writer.meta = paths.read_meta().await?;
        Ok(writer)
    }

    /// Задать пределы ротации (для тестов и тонкой настройки).
    #[must_use]
    pub fn with_rotation(mut self, max_bytes: u64, max_events: u64) -> Self {
        self.max_segment_bytes = max_bytes.max(1);
        self.max_segment_events = max_events.max(1);
        self
    }

    /// Заголовок сессии.
    #[must_use]
    pub fn meta(&self) -> &SessionMeta {
        &self.meta
    }

    /// Последний записанный `seq`.
    #[must_use]
    pub fn last_seq(&self) -> u64 {
        self.next_seq.saturating_sub(1)
    }

    /// Число закрытых и текущего сегментов.
    #[must_use]
    pub fn segment_count(&self) -> usize {
        self.index.segments.len() + usize::from(self.file.is_some())
    }

    /// Дописать событие и вернуть его `seq`.
    ///
    /// # Errors
    ///
    /// [`SessionError::EventTooLarge`], если строка превышает предел; ошибки ввода-вывода.
    pub async fn append(&mut self, event: SessionEvent) -> Result<u64, SessionError> {
        let seq = self.next_seq;
        let envelope = SessionEventEnvelope::new(seq, now_rfc3339(), event);
        let mut line = serde_json::to_string(&envelope)?;
        if line.len() > self.max_event_bytes {
            return Err(SessionError::EventTooLarge {
                seq,
                bytes: line.len(),
            });
        }
        line.push('\n');
        let bytes = line.len() as u64;

        self.ensure_segment_open().await?;
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| SessionError::Corrupt("текущий сегмент не открыт".to_owned()))?;
        tokio::io::AsyncWriteExt::write_all(file, line.as_bytes()).await?;

        self.next_seq += 1;
        self.segment_bytes += bytes;
        self.segment_events += 1;
        self.update_current_segment(seq, bytes);
        self.pending_writes += 1;

        if self.segment_bytes >= self.max_segment_bytes
            || self.segment_events >= self.max_segment_events
        {
            self.close_segment().await?;
        } else if self.pending_writes >= self.fsync_every {
            self.flush().await?;
        }

        Ok(seq)
    }

    /// Сбросить буферы на диск и обновить индекс.
    ///
    /// # Errors
    ///
    /// Ошибки ввода-вывода.
    pub async fn flush(&mut self) -> Result<(), SessionError> {
        if let Some(file) = self.file.as_mut() {
            file.sync_all().await?;
        }
        self.pending_writes = 0;
        self.paths.write_index(&self.index).await
    }

    /// Закрыть писатель: закрыть сегмент, сбросить индекс.
    ///
    /// # Errors
    ///
    /// Ошибки ввода-вывода.
    pub async fn close(mut self) -> Result<(), SessionError> {
        self.close_segment().await?;
        self.flush().await
    }

    /// Открыть новый сегмент, если текущий не открыт.
    async fn ensure_segment_open(&mut self) -> Result<(), SessionError> {
        if self.file.is_some() {
            return Ok(());
        }
        let number = self
            .index
            .segments
            .last()
            .map_or(1, |segment| segment.number + 1);
        let path = self.paths.segment(number);
        let file = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .await?;
        self.file = Some(file);
        self.segment_events = 0;
        self.segment_bytes = 0;
        self.index.segments.push(SegmentInfo {
            number,
            first_seq: self.next_seq,
            last_seq: self.next_seq,
            bytes: 0,
            events: 0,
        });
        Ok(())
    }

    /// Обновить запись текущего сегмента в индексе.
    fn update_current_segment(&mut self, seq: u64, bytes: u64) {
        if let Some(segment) = self.index.segments.last_mut() {
            segment.last_seq = seq;
            segment.bytes += bytes;
            segment.events += 1;
        }
    }

    /// Закрыть текущий сегмент: fsync, отпустить файл, записать индекс.
    async fn close_segment(&mut self) -> Result<(), SessionError> {
        if let Some(file) = self.file.take() {
            file.sync_all().await?;
            drop(file);
        }
        self.paths.write_index(&self.index).await
    }
}

/// Текущее время в миллисекундах UNIX.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or_default()
}

/// Текущее время в RFC3339 (UTC).
fn now_rfc3339() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::{Message, TurnEndReason};

    fn user_event(text: &str) -> SessionEvent {
        SessionEvent::UserMessage {
            turn_id: "t1".to_owned(),
            message: Message::user(text),
        }
    }

    #[tokio::test]
    async fn appends_and_reads_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut writer = SessionWriter::open(dir.path(), "s1", "m")
            .await
            .expect("открытие");
        let first = writer.append(user_event("раз")).await.expect("запись");
        let second = writer.append(user_event("два")).await.expect("запись");
        assert_eq!((first, second), (1, 2));
        assert_eq!(writer.last_seq(), 2);
        writer.close().await.expect("закрытие");

        let reader = crate::reader::SessionReader::open(dir.path())
            .await
            .expect("чтение");
        assert_eq!(reader.last_seq(), 2);
    }

    #[tokio::test]
    async fn rotates_segments_by_event_count() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut writer = SessionWriter::open(dir.path(), "s1", "m")
            .await
            .expect("открытие")
            .with_rotation(1024 * 1024, 2);
        for index in 0..5 {
            writer
                .append(user_event(&format!("событие {index}")))
                .await
                .expect("запись");
        }
        writer.close().await.expect("закрытие");

        let index = SessionPaths::new(dir.path())
            .read_index()
            .await
            .expect("индекс");
        assert_eq!(index.segments.len(), 3, "{index:?}");
        assert_eq!(index.last_seq(), 5);
        assert_eq!(index.segments[0].events, 2);
        assert_eq!(index.segments[2].events, 1);
    }

    #[tokio::test]
    async fn reopens_and_continues_sequence() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut writer = SessionWriter::open(dir.path(), "s1", "m")
            .await
            .expect("открытие");
        writer.append(user_event("a")).await.expect("запись");
        writer.close().await.expect("закрытие");

        let mut reopened = SessionWriter::open(dir.path(), "s1", "m")
            .await
            .expect("повторное открытие");
        let seq = reopened.append(user_event("b")).await.expect("запись");
        assert_eq!(seq, 2);
        reopened.close().await.expect("закрытие");
    }

    #[tokio::test]
    async fn rejects_oversized_event() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut writer = SessionWriter::open(dir.path(), "s1", "m")
            .await
            .expect("открытие");
        writer.max_event_bytes = 10;
        let error = writer
            .append(SessionEvent::TurnFinished {
                turn_id: "t1".to_owned(),
                reason: TurnEndReason::Completed,
                usage: dsh_core::LlmUsage::default(),
            })
            .await
            .expect_err("слишком большое событие");
        assert!(matches!(error, SessionError::EventTooLarge { .. }));
    }
}
