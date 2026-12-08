//! Проекция сессии: состояние, выводимое из журнала.
//!
//! Проекция — производная: её всегда можно пересчитать из журнала. Чекпоинты
//! (`projection-<seq>.json`) сокращают старт до «снапшот + хвост» (ADR-0006 §3).

use dsh_core::{LlmUsage, Message, SessionEvent, SessionEventEnvelope};
use serde::{Deserialize, Serialize};

use crate::error::SessionError;
use crate::layout::SessionPaths;
use crate::reader::SessionReader;

/// Состояние сессии, выведенное из журнала.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Projection {
    /// Сообщения в порядке применения.
    #[serde(default)]
    pub messages: Vec<Message>,
    /// Последний учтённый `seq`.
    #[serde(default)]
    pub last_seq: u64,
    /// Число завершённых ходов.
    #[serde(default)]
    pub turns: u32,
    /// Суммарный расход токенов.
    #[serde(default)]
    pub usage_total: LlmUsage,
    /// Были ли ошибки в журнале.
    #[serde(default)]
    pub has_errors: bool,
}

impl Projection {
    /// Применить одно событие журнала.
    pub fn apply(&mut self, envelope: &SessionEventEnvelope) {
        self.last_seq = self.last_seq.max(envelope.seq);
        match &envelope.event {
            SessionEvent::UserMessage { message, .. } => self.messages.push(message.clone()),
            SessionEvent::AssistantMessage { message, .. } => self.messages.push(message.clone()),
            SessionEvent::ToolResult {
                call_id, output, ..
            } => self
                .messages
                .push(Message::tool_result(call_id.clone(), output.clone())),
            SessionEvent::TurnFinished { usage, .. } => {
                self.turns += 1;
                self.usage_total.prompt_tokens += usage.prompt_tokens;
                self.usage_total.completion_tokens += usage.completion_tokens;
                self.usage_total.total_tokens += usage.total_tokens;
            }
            SessionEvent::Error { .. } => self.has_errors = true,
            SessionEvent::SessionCreated { .. }
            | SessionEvent::TurnStarted { .. }
            | SessionEvent::ToolCallRequested { .. } => {}
        }
    }
}

/// Хранилище чекпоинтов проекции.
#[derive(Debug, Clone)]
pub struct ProjectionStore {
    paths: SessionPaths,
}

impl ProjectionStore {
    /// Хранилище в каталоге сессии.
    #[must_use]
    pub fn new(paths: SessionPaths) -> Self {
        Self { paths }
    }

    /// Загрузить самый свежий чекпоинт.
    ///
    /// # Errors
    ///
    /// Ошибка ввода-вывода или повреждённый чекпоинт.
    pub async fn load_latest(&self) -> Result<Option<Projection>, SessionError> {
        let mut reader = match tokio::fs::read_dir(self.paths.root()).await {
            Ok(reader) => reader,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(SessionError::Io(error)),
        };

        let mut best: Option<(u64, Projection)> = None;
        while let Some(entry) = reader.next_entry().await? {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(seq) = checkpoint_seq(&name) else {
                continue;
            };
            let bytes = tokio::fs::read(entry.path()).await?;
            let projection: Projection = serde_json::from_slice(&bytes)?;
            if best.as_ref().is_none_or(|(best_seq, _)| seq > *best_seq) {
                best = Some((seq, projection));
            }
        }
        Ok(best.map(|(_, projection)| projection))
    }

    /// Сохранить чекпоинт и удалить устаревшие (оставляем два последних).
    ///
    /// # Errors
    ///
    /// Ошибка ввода-вывода или сериализации.
    pub async fn save(&self, projection: &Projection) -> Result<(), SessionError> {
        let path = self.paths.projection(projection.last_seq);
        let tmp = path.with_extension("json.tmp");
        tokio::fs::write(&tmp, serde_json::to_vec(projection)?).await?;
        tokio::fs::rename(&tmp, &path).await?;
        self.prune(2).await?;
        Ok(())
    }

    /// Оставить `keep` самых свежих чекпоинтов.
    async fn prune(&self, keep: usize) -> Result<(), SessionError> {
        let mut found: Vec<(u64, std::path::PathBuf)> = Vec::new();
        let mut reader = tokio::fs::read_dir(self.paths.root()).await?;
        while let Some(entry) = reader.next_entry().await? {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(seq) = checkpoint_seq(&name) {
                found.push((seq, entry.path()));
            }
        }
        found.sort_by_key(|(seq, _)| *seq);
        if found.len() > keep {
            for (_, path) in found.drain(..found.len() - keep) {
                tokio::fs::remove_file(path).await?;
            }
        }
        Ok(())
    }
}

/// Номер чекпоинта из имени файла `projection-<seq>.json`.
fn checkpoint_seq(name: &str) -> Option<u64> {
    let rest = name.strip_prefix("projection-")?.strip_suffix(".json")?;
    rest.parse().ok()
}

/// Пересобрать проекцию: последний чекпоинт + хвост журнала.
///
/// # Errors
///
/// Ошибки чтения журнала.
pub async fn rebuild(reader: &SessionReader) -> Result<Projection, SessionError> {
    let store = ProjectionStore::new(reader.paths().clone());
    let mut projection = store.load_latest().await?.unwrap_or_default();
    let since = projection.last_seq;
    for envelope in reader.read_range(since.saturating_add(1), u64::MAX).await? {
        projection.apply(&envelope);
    }
    Ok(projection)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::writer::SessionWriter;
    use dsh_core::{Message, SessionEvent, ToolOutput, TurnEndReason};

    async fn write_turn(dir: &std::path::Path) {
        let mut writer = SessionWriter::open(dir, "s1", "m").await.expect("открытие");
        writer
            .append(SessionEvent::UserMessage {
                turn_id: "t1".to_owned(),
                message: Message::user("привет"),
            })
            .await
            .expect("запись");
        writer
            .append(SessionEvent::ToolResult {
                turn_id: "t1".to_owned(),
                step: 1,
                call_id: "call_1".to_owned(),
                output: ToolOutput {
                    content: "результат".to_owned(),
                    is_error: false,
                },
            })
            .await
            .expect("запись");
        writer
            .append(SessionEvent::AssistantMessage {
                turn_id: "t1".to_owned(),
                step: 1,
                message: Message::assistant("готово"),
            })
            .await
            .expect("запись");
        writer
            .append(SessionEvent::TurnFinished {
                turn_id: "t1".to_owned(),
                reason: TurnEndReason::Completed,
                usage: LlmUsage::new(10, 5, 15),
            })
            .await
            .expect("запись");
        writer.close().await.expect("закрытие");
    }

    #[tokio::test]
    async fn projection_reflects_journal() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_turn(dir.path()).await;
        let reader = SessionReader::open(dir.path()).await.expect("чтение");
        let projection = rebuild(&reader).await.expect("проекция");

        assert_eq!(projection.messages.len(), 3);
        assert_eq!(projection.messages[0].text(), "привет");
        assert_eq!(projection.messages[2].text(), "готово");
        assert_eq!(projection.turns, 1);
        assert_eq!(projection.usage_total, LlmUsage::new(10, 5, 15));
        assert_eq!(projection.last_seq, 4);
    }

    #[tokio::test]
    async fn checkpoint_shortens_rebuild() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_turn(dir.path()).await;
        let reader = SessionReader::open(dir.path()).await.expect("чтение");
        let store = ProjectionStore::new(reader.paths().clone());

        let mut projection = rebuild(&reader).await.expect("проекция");
        store.save(&projection).await.expect("чекпоинт");

        // Дописываем ещё один ход поверх чекпоинта.
        let mut writer = SessionWriter::open(dir.path(), "s1", "m")
            .await
            .expect("запись");
        writer
            .append(SessionEvent::UserMessage {
                turn_id: "t2".to_owned(),
                message: Message::user("ещё"),
            })
            .await
            .expect("запись");
        writer.close().await.expect("закрытие");

        let reader = SessionReader::open(dir.path()).await.expect("чтение");
        projection = rebuild(&reader).await.expect("проекция");
        assert_eq!(projection.messages.len(), 4);
        assert_eq!(projection.messages[3].text(), "ещё");
        assert_eq!(projection.turns, 1);
    }

    #[tokio::test]
    async fn prune_keeps_latest_checkpoints() {
        let dir = tempfile::tempdir().expect("tempdir");
        let reader = SessionReader::open({
            write_turn(dir.path()).await;
            dir.path()
        })
        .await
        .expect("чтение");
        let store = ProjectionStore::new(reader.paths().clone());

        for seq in [1u64, 2, 3] {
            let projection = Projection {
                last_seq: seq,
                ..Projection::default()
            };
            store.save(&projection).await.expect("чекпоинт");
        }
        let latest = store
            .load_latest()
            .await
            .expect("загрузка")
            .expect("чекпоинт есть");
        assert_eq!(latest.last_seq, 3);
        let mut count = 0;
        let mut entries = tokio::fs::read_dir(dir.path()).await.expect("каталог");
        while let Some(entry) = entries.next_entry().await.expect("запись") {
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with("projection-")
            {
                count += 1;
            }
        }
        assert_eq!(count, 2, "должны остаться два последних чекпоинта");
    }
}
