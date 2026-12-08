//! Восстановление журнала после падения (ADR-0007 §7).
//!
//! Если сервер упал посреди хода, в журнале остаётся `turn_started` без `turn_finished`,
//! а у инструментов — вызовы без результатов. При старте такие записи закрываются синтетикой:
//! модель при следующем ходе должна увидеть правду («ход прерван», «результат неизвестен»),
//! а не продолжать с оборванной историей.

use std::collections::HashMap;
use std::path::Path;

use dsh_core::{LlmUsage, SessionEvent, TurnEndReason};

use crate::error::SessionError;
use crate::layout::SessionPaths;
use crate::reader::SessionReader;
use crate::writer::SessionWriter;

/// Что пришлось починить.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepairReport {
    /// Сколько незакрытых ходов закрыто.
    pub closed_turns: usize,
    /// Сколько вызовов инструментов получило «результат неизвестен».
    pub unknown_results: usize,
}

impl RepairReport {
    /// Были ли изменения.
    #[must_use]
    pub fn changed(&self) -> bool {
        self.closed_turns > 0 || self.unknown_results > 0
    }
}

/// Починить журнал сессии, если он оборван.
///
/// # Errors
///
/// Ошибки чтения или записи журнала.
pub async fn repair_session(root: &Path) -> Result<RepairReport, SessionError> {
    let reader = SessionReader::open(root).await?;
    let meta = SessionPaths::new(root).read_meta().await?;
    let events = reader.read_range(1, u64::MAX).await?;

    let mut open_turn: Option<String> = None;
    let mut pending_calls: HashMap<String, String> = HashMap::new();
    let mut finished_turns: Vec<String> = Vec::new();

    for envelope in &events {
        match &envelope.event {
            SessionEvent::TurnStarted { turn_id } => open_turn = Some(turn_id.clone()),
            SessionEvent::TurnFinished { turn_id, .. } => {
                finished_turns.push(turn_id.clone());
                if open_turn.as_deref() == Some(turn_id.as_str()) {
                    open_turn = None;
                }
            }
            SessionEvent::AssistantMessage { message, .. } => {
                for call in &message.tool_calls {
                    pending_calls.insert(call.id.clone(), call.name.clone());
                }
            }
            SessionEvent::ToolResult { call_id, .. } => {
                pending_calls.remove(call_id);
            }
            _ => {}
        }
    }

    let mut report = RepairReport::default();
    if open_turn.is_none() && pending_calls.is_empty() {
        return Ok(report);
    }

    let mut writer = SessionWriter::open(root, &meta.id, &meta.model).await?;

    // Сначала закрываем «висящие» вызовы инструментов: модель должна знать, что результат неизвестен.
    for (call_id, name) in pending_calls {
        writer
            .append(SessionEvent::ToolResult {
                turn_id: open_turn.clone().unwrap_or_default(),
                step: 0,
                call_id,
                output: dsh_core::ToolOutput {
                    content: format!(
                        "результат неизвестен: сервер был перезапущен во время вызова `{name}`"
                    ),
                    is_error: true,
                },
            })
            .await?;
        report.unknown_results += 1;
    }

    // Затем закрываем сам ход.
    if let Some(turn_id) = open_turn {
        writer
            .append(SessionEvent::TurnFinished {
                turn_id,
                reason: TurnEndReason::Interrupted,
                usage: LlmUsage::default(),
            })
            .await?;
        report.closed_turns += 1;
    }

    writer.close().await?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::{Message, ToolCall};

    async fn write_open_turn(dir: &Path) {
        let mut writer = SessionWriter::open(dir, "s1", "m").await.expect("открытие");
        writer
            .append(SessionEvent::TurnStarted {
                turn_id: "t1".to_owned(),
            })
            .await
            .expect("запись");
        let call = ToolCall::from_raw("call_1", "read_file", r#"{"path":"a.txt"}"#).expect("вызов");
        let mut message = Message::assistant("думаю");
        message.tool_calls = vec![call];
        writer
            .append(SessionEvent::AssistantMessage {
                turn_id: "t1".to_owned(),
                step: 0,
                message,
            })
            .await
            .expect("запись");
        // Краш: результата инструмента и закрытия хода нет.
        writer.close().await.expect("закрытие");
    }

    #[tokio::test]
    async fn closes_interrupted_turn_and_unknown_results() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_open_turn(dir.path()).await;

        let report = repair_session(dir.path()).await.expect("починка");
        assert_eq!(report.closed_turns, 1);
        assert_eq!(report.unknown_results, 1);
        assert!(report.changed());

        // Повторный запуск ничего не меняет: починка идемпотентна.
        let again = repair_session(dir.path()).await.expect("починка");
        assert!(!again.changed());

        let reader = SessionReader::open(dir.path()).await.expect("чтение");
        let events = reader.read_range(1, u64::MAX).await.expect("события");
        let has_interrupted = events.iter().any(|event| {
            matches!(
                &event.event,
                SessionEvent::TurnFinished {
                    reason: TurnEndReason::Interrupted,
                    ..
                }
            )
        });
        assert!(has_interrupted);
        let has_unknown = events.iter().any(|event| match &event.event {
            SessionEvent::ToolResult { output, .. } => output.is_error,
            _ => false,
        });
        assert!(has_unknown);
    }

    #[tokio::test]
    async fn closed_turn_needs_no_repair() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut writer = SessionWriter::open(dir.path(), "s1", "m")
            .await
            .expect("открытие");
        writer
            .append(SessionEvent::TurnStarted {
                turn_id: "t1".to_owned(),
            })
            .await
            .expect("запись");
        writer
            .append(SessionEvent::TurnFinished {
                turn_id: "t1".to_owned(),
                reason: TurnEndReason::Completed,
                usage: LlmUsage::default(),
            })
            .await
            .expect("запись");
        writer.close().await.expect("закрытие");

        let report = repair_session(dir.path()).await.expect("починка");
        assert!(!report.changed());
    }
}
