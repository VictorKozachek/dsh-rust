//! События сессии и агента.
//!
//! [`SessionEvent`] — факт append-only журнала сессии (источник истины, даёт replay).
//! [`AgentEvent`] — событие для потребителей в реальном времени (CLI/UI): то же самое,
//! но в форме, удобной для отображения (ADR-0001, п. 3 и «Последствия»).

use serde::{Deserialize, Serialize};

use crate::llm::{FinishReason, LlmUsage};
use crate::message::Message;
use crate::tool::{ToolCall, ToolOutput};

/// Запись журнала сессии: один факт, случившийся в сессии.
///
/// Сериализуется как объект с тегом `type` в `snake_case` — формат строк `events.jsonl`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SessionEvent {
    /// Сессия создана.
    SessionCreated {
        /// Идентификатор сессии.
        session_id: String,
        /// Модель, с которой работает сессия.
        model: String,
        /// Время создания в миллисекундах Unix epoch (UTC).
        created_at_ms: i64,
    },
    /// Начался новый шаг диалога.
    TurnStarted {
        /// Номер шага, начиная с 1.
        turn: u64,
    },
    /// Пользователь отправил сообщение.
    UserMessage {
        /// Номер шага, в рамках которого пришло сообщение.
        turn: u64,
        /// Сообщение пользователя.
        message: Message,
    },
    /// Модель вернула сообщение.
    AssistantMessage {
        /// Номер шага.
        turn: u64,
        /// Сообщение модели (текст и/или `tool_calls`).
        message: Message,
    },
    /// Модель запросила вызов инструмента.
    ToolCallRequested {
        /// Номер шага.
        turn: u64,
        /// Запрошенный вызов.
        call: ToolCall,
    },
    /// Инструмент вернул результат.
    ToolResult {
        /// Номер шага.
        turn: u64,
        /// Идентификатор вызова, к которому относится результат.
        call_id: String,
        /// Результат выполнения.
        output: ToolOutput,
    },
    /// Шаг завершён.
    TurnFinished {
        /// Номер шага.
        turn: u64,
        /// Причина завершения шага.
        finish_reason: FinishReason,
        /// Расход токенов по шагу.
        usage: LlmUsage,
    },
    /// В сессии произошла ошибка.
    Error {
        /// Номер шага, если ошибка к нему относится.
        turn: Option<u64>,
        /// Описание ошибки для журнала (без секретов).
        message: String,
    },
}

/// Событие агента для потребителей в реальном времени (CLI, будущий HTTP API).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentEvent {
    /// Сессия открыта и готова принимать ввод.
    SessionStarted {
        /// Идентификатор сессии.
        session_id: String,
        /// Модель сессии.
        model: String,
    },
    /// Начался шаг.
    TurnStarted {
        /// Номер шага.
        turn: u64,
    },
    /// Пришёл фрагмент текста ответа.
    TextDelta {
        /// Номер шага.
        turn: u64,
        /// Фрагмент текста.
        delta: String,
    },
    /// Пришёл фрагмент reasoning-контента.
    ReasoningDelta {
        /// Номер шага.
        turn: u64,
        /// Фрагмент рассуждения.
        delta: String,
    },
    /// Модель запросила вызов инструмента.
    ToolCallRequested {
        /// Номер шага.
        turn: u64,
        /// Запрошенный вызов.
        call: ToolCall,
    },
    /// Вызов инструмента завершён.
    ToolCallFinished {
        /// Номер шага.
        turn: u64,
        /// Идентификатор вызова.
        call_id: String,
        /// Результат выполнения.
        output: ToolOutput,
    },
    /// Шаг завершён.
    TurnFinished {
        /// Номер шага.
        turn: u64,
        /// Причина завершения.
        finish_reason: FinishReason,
        /// Расход токенов по шагу.
        usage: LlmUsage,
    },
    /// Сессия или шаг упали с ошибкой.
    Failed {
        /// Номер шага, если ошибка к нему относится.
        turn: Option<u64>,
        /// Описание ошибки для отображения.
        error: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{ContentPart, Role};

    fn round_trip<T>(value: &T, expected_tag: &str)
    where
        T: Serialize + for<'de> Deserialize<'de> + PartialEq + std::fmt::Debug,
    {
        let json = serde_json::to_string(value).expect("сериализация");
        let restored: T = serde_json::from_str(&json).expect("десериализация");
        assert_eq!(
            &restored, value,
            "round-trip должен сохранять значение: {json}"
        );
        assert_eq!(
            serde_json::to_value(value).expect("json")["type"],
            expected_tag,
            "тег варианта в snake_case: {json}"
        );
    }

    fn sample_call() -> ToolCall {
        ToolCall {
            id: "call_1".into(),
            name: "read_file".into(),
            arguments: serde_json::json!({ "path": "README.md" }),
        }
    }

    #[test]
    fn session_event_session_created_round_trip() {
        round_trip(
            &SessionEvent::SessionCreated {
                session_id: "s-1".into(),
                model: "deepseek-chat".into(),
                created_at_ms: 1_700_000_000_000,
            },
            "session_created",
        );
    }

    #[test]
    fn session_event_turn_started_round_trip() {
        round_trip(&SessionEvent::TurnStarted { turn: 1 }, "turn_started");
    }

    #[test]
    fn session_event_user_message_round_trip() {
        round_trip(
            &SessionEvent::UserMessage {
                turn: 1,
                message: Message::user("привет"),
            },
            "user_message",
        );
    }

    #[test]
    fn session_event_assistant_message_round_trip() {
        let msg = Message::assistant_tool_calls(vec![sample_call()]);
        round_trip(
            &SessionEvent::AssistantMessage {
                turn: 2,
                message: msg,
            },
            "assistant_message",
        );
    }

    #[test]
    fn session_event_tool_call_requested_round_trip() {
        round_trip(
            &SessionEvent::ToolCallRequested {
                turn: 2,
                call: sample_call(),
            },
            "tool_call_requested",
        );
    }

    #[test]
    fn session_event_tool_result_round_trip() {
        round_trip(
            &SessionEvent::ToolResult {
                turn: 2,
                call_id: "call_1".into(),
                output: ToolOutput::text("ok"),
            },
            "tool_result",
        );
    }

    #[test]
    fn session_event_turn_finished_round_trip() {
        round_trip(
            &SessionEvent::TurnFinished {
                turn: 2,
                finish_reason: FinishReason::Other("weird".into()),
                usage: LlmUsage::new(5, 6, 11),
            },
            "turn_finished",
        );
    }

    #[test]
    fn session_event_error_round_trip() {
        round_trip(
            &SessionEvent::Error {
                turn: Some(3),
                message: "провайдер недоступен".into(),
            },
            "error",
        );
        round_trip(
            &SessionEvent::Error {
                turn: None,
                message: "сессия не найдена".into(),
            },
            "error",
        );
    }

    #[test]
    fn agent_event_session_started_round_trip() {
        round_trip(
            &AgentEvent::SessionStarted {
                session_id: "s-1".into(),
                model: "deepseek-chat".into(),
            },
            "session_started",
        );
    }

    #[test]
    fn agent_event_turn_started_round_trip() {
        round_trip(&AgentEvent::TurnStarted { turn: 1 }, "turn_started");
    }

    #[test]
    fn agent_event_text_delta_round_trip() {
        round_trip(
            &AgentEvent::TextDelta {
                turn: 1,
                delta: "при".into(),
            },
            "text_delta",
        );
    }

    #[test]
    fn agent_event_reasoning_delta_round_trip() {
        round_trip(
            &AgentEvent::ReasoningDelta {
                turn: 1,
                delta: "размышляю".into(),
            },
            "reasoning_delta",
        );
    }

    #[test]
    fn agent_event_tool_call_requested_round_trip() {
        round_trip(
            &AgentEvent::ToolCallRequested {
                turn: 1,
                call: sample_call(),
            },
            "tool_call_requested",
        );
    }

    #[test]
    fn agent_event_tool_call_finished_round_trip() {
        round_trip(
            &AgentEvent::ToolCallFinished {
                turn: 1,
                call_id: "call_1".into(),
                output: ToolOutput::error("файл не найден"),
            },
            "tool_call_finished",
        );
    }

    #[test]
    fn agent_event_turn_finished_round_trip() {
        round_trip(
            &AgentEvent::TurnFinished {
                turn: 1,
                finish_reason: FinishReason::Stop,
                usage: LlmUsage::new(1, 2, 3),
            },
            "turn_finished",
        );
    }

    #[test]
    fn agent_event_failed_round_trip() {
        round_trip(
            &AgentEvent::Failed {
                turn: Some(4),
                error: "таймаут".into(),
            },
            "failed",
        );
    }

    #[test]
    fn content_part_in_session_event_round_trip() {
        let msg = Message::new(Role::User)
            .with_text("что на картинке?")
            .with_part(ContentPart::image("image/png", "iVBORw0KGgo="));
        round_trip(
            &SessionEvent::UserMessage {
                turn: 1,
                message: msg,
            },
            "user_message",
        );
    }
}
