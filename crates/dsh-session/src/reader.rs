//! Потоковое чтение журнала сессии.
//!
//! Читатель не загружает журнал целиком: он идёт по сегментам, отдаёт события потоком и уважает
//! предел `limit`. Каждый сегмент ограничен по размеру при записи, поэтому память читателя
//! не зависит от длины истории (ADR-0006 §2).

use std::path::Path;

use dsh_core::SessionEventEnvelope;
use futures_util::Stream;
use tokio::io::{AsyncBufReadExt, BufReader};

use crate::error::SessionError;
use crate::layout::{JournalIndex, SessionPaths};

/// Читатель журнала сессии.
#[derive(Debug, Clone)]
pub struct SessionReader {
    paths: SessionPaths,
    index: JournalIndex,
}

impl SessionReader {
    /// Открыть журнал сессии по каталогу.
    ///
    /// # Errors
    ///
    /// [`SessionError::NotFound`], если каталог или индекс отсутствуют.
    pub async fn open(root: impl AsRef<Path>) -> Result<Self, SessionError> {
        let paths = SessionPaths::new(root.as_ref());
        if !paths.root().exists() {
            return Err(SessionError::NotFound(paths.root().display().to_string()));
        }
        let index = paths.read_index().await?;
        Ok(Self { paths, index })
    }

    /// Пути журнала.
    #[must_use]
    pub fn paths(&self) -> &SessionPaths {
        &self.paths
    }

    /// Индекс сегментов.
    #[must_use]
    pub fn index(&self) -> &JournalIndex {
        &self.index
    }

    /// Последний записанный `seq`.
    #[must_use]
    pub fn last_seq(&self) -> u64 {
        self.index.last_seq()
    }

    /// Поток событий с `seq > since`, не больше `limit` штук.
    ///
    /// Недописанная последняя строка последнего сегмента (краш во время записи) пропускается:
    /// журнал считается валидным до неё.
    pub fn read_from(
        &self,
        since: u64,
        limit: usize,
    ) -> impl Stream<Item = Result<SessionEventEnvelope, SessionError>> + '_ {
        async_stream::try_stream! {
            let mut remaining = limit;
            if remaining == 0 {
                return;
            }
            let last_number = self.index.segments.last().map(|segment| segment.number);
            for segment in self.index.segments_after(since) {
                let is_last_segment = Some(segment.number) == last_number;
                let file = tokio::fs::File::open(self.paths.segment(segment.number)).await?;
                let mut lines = BufReader::new(file).lines();
                let mut pending_error: Option<SessionError> = None;
                let mut expected_seq = since.saturating_add(1);

                while let Some(line) = lines.next_line().await? {
                    if let Some(error) = pending_error.take() {
                        Err(error)?;
                    }
                    if line.trim().is_empty() {
                        continue;
                    }
                    match serde_json::from_str::<SessionEventEnvelope>(&line) {
                        Ok(envelope) => {
                            if envelope.seq <= since {
                                continue;
                            }
                            if envelope.seq < expected_seq {
                                Err(SessionError::Corrupt(format!(
                                    "нарушен порядок seq: ожидали {}, получили {}",
                                    expected_seq, envelope.seq
                                )))?;
                            }
                            expected_seq = envelope.seq + 1;
                            if remaining == 0 {
                                return;
                            }
                            remaining -= 1;
                            yield envelope;
                        }
                        Err(error) => pending_error = Some(SessionError::Serde(error)),
                    }
                }

                // Недописанная строка допустима только в самом хвосте последнего сегмента.
                if let Some(error) = pending_error
                    && !is_last_segment
                {
                    Err(error)?;
                }
            }
        }
    }

    /// Прочитать события в диапазоне `[from, to]` включительно.
    ///
    /// Используется проекцией и тестами; для отдачи клиенту — [`SessionReader::read_from`].
    ///
    /// # Errors
    ///
    /// Ошибки чтения или повреждение журнала.
    pub async fn read_range(
        &self,
        from: u64,
        to: u64,
    ) -> Result<Vec<SessionEventEnvelope>, SessionError> {
        use futures_util::StreamExt;

        let since = from.saturating_sub(1);
        let limit = usize::try_from(to.saturating_sub(since)).unwrap_or(usize::MAX);
        let mut stream = Box::pin(self.read_from(since, limit.max(1)));
        let mut events = Vec::new();
        while let Some(item) = stream.next().await {
            let envelope = item?;
            if envelope.seq <= to {
                events.push(envelope);
            } else {
                break;
            }
        }
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::writer::SessionWriter;
    use dsh_core::{Message, SessionEvent};

    fn user_event(text: &str) -> SessionEvent {
        SessionEvent::UserMessage {
            turn_id: "t1".to_owned(),
            message: Message::user(text),
        }
    }

    async fn write_events(dir: &Path, count: usize) {
        let mut writer = SessionWriter::open(dir, "s1", "m")
            .await
            .expect("открытие")
            .with_rotation(1024 * 1024, 3);
        for index in 0..count {
            writer
                .append(user_event(&format!("событие {index}")))
                .await
                .expect("запись");
        }
        writer.close().await.expect("закрытие");
    }

    #[tokio::test]
    async fn streams_from_cursor_with_limit() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_events(dir.path(), 7).await;
        let reader = SessionReader::open(dir.path()).await.expect("чтение");

        let events = reader.read_range(3, 5).await.expect("диапазон");
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].seq, 3);
        assert_eq!(events[2].seq, 5);

        let tail = reader.read_range(6, 100).await.expect("хвост");
        assert_eq!(tail.len(), 2);
        assert_eq!(tail[1].seq, 7);
    }

    #[tokio::test]
    async fn empty_range_returns_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_events(dir.path(), 3).await;
        let reader = SessionReader::open(dir.path()).await.expect("чтение");
        assert!(
            reader
                .read_range(10, 20)
                .await
                .expect("диапазон")
                .is_empty()
        );
    }

    #[tokio::test]
    async fn truncated_last_line_is_skipped() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_events(dir.path(), 3).await;

        // Имитируем краш: дописываем обрывок строки в конец последнего сегмента.
        let index = SessionPaths::new(dir.path())
            .read_index()
            .await
            .expect("индекс");
        let last = index.segments.last().expect("сегмент");
        let path = SessionPaths::new(dir.path()).segment(last.number);
        let mut file = tokio::fs::OpenOptions::new()
            .append(true)
            .open(path)
            .await
            .expect("открытие");
        tokio::io::AsyncWriteExt::write_all(&mut file, "{\"seq\":4,\"time\":\"бро".as_bytes())
            .await
            .expect("запись обрывка");

        let reader = SessionReader::open(dir.path()).await.expect("чтение");
        let events = reader.read_range(1, 10).await.expect("чтение с обрывком");
        assert_eq!(events.len(), 3, "обрывок должен быть пропущен");
    }

    #[tokio::test]
    async fn broken_line_inside_segment_is_corrupt() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_events(dir.path(), 5).await;

        // Портим первую строку первого сегмента: это не хвост, журнал повреждён.
        let path = SessionPaths::new(dir.path()).segment(1);
        let mut content = tokio::fs::read_to_string(&path)
            .await
            .expect("чтение файла");
        content = content.replacen('{', "X", 1);
        tokio::fs::write(&path, content).await.expect("запись");

        let reader = SessionReader::open(dir.path()).await.expect("чтение");
        let error = reader
            .read_range(1, 10)
            .await
            .expect_err("повреждение должно быть видно");
        assert!(matches!(error, SessionError::Serde(_)), "{error:?}");
    }

    /// Главное свойство журнала: окно читается независимо от длины истории.
    #[tokio::test]
    async fn window_read_does_not_depend_on_history_length() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut writer = SessionWriter::open(dir.path(), "s1", "m")
            .await
            .expect("открытие")
            .with_rotation(64 * 1024, 1_000);
        for index in 0..30_000 {
            writer
                .append(user_event(&format!("событие {index}")))
                .await
                .expect("запись");
        }
        writer.close().await.expect("закрытие");

        let reader = SessionReader::open(dir.path()).await.expect("чтение");
        assert_eq!(reader.last_seq(), 30_000);

        let started = std::time::Instant::now();
        let window = reader.read_range(25_000, 25_009).await.expect("окно");
        let elapsed = started.elapsed();

        assert_eq!(window.len(), 10);
        assert_eq!(window[0].seq, 25_000);
        assert!(
            elapsed < std::time::Duration::from_millis(500),
            "окно из середины должно читаться быстро, заняло {elapsed:?}"
        );
    }

    #[tokio::test]
    async fn missing_session_is_not_found() {
        let dir = tempfile::tempdir().expect("tempdir");
        let error = SessionReader::open(dir.path().join("absent"))
            .await
            .expect_err("нет сессии");
        assert!(matches!(error, SessionError::NotFound(_)));
    }
}
