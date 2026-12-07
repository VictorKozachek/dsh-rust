//! События сессии и агента.
//!
//! [`SessionEvent`] — факт append-only журнала сессии (источник истины, даёт replay).
//! Каждая запись журнала оборачивается в [`SessionEventEnvelope`] с монотонным `seq` и
//! временем `time`, чтобы журнал был самодостаточным и воспроизводимым побайтно.
//! [`AgentEvent`] — событие для потребителей в реальном времени (CLI/UI).
//!
//! Порядок восстанавливается по `turn_id` + `step`: шаг модели → запрошенные им tool-calls →
//! результаты → следующий шаг.

use serde::{Deserialize, Serialize};

use crate::llm::LlmUsage;
use crate::message::Message;
use crate::tool::{ToolCall, ToolOutput};

/// Причина завершения хода (turn).
///
/// Доменное понятие: не путать с [`crate::llm::FinishReason`] — это причина остановки
/// конкретного шага у провайдера, а `TurnEndReason` описывает, почему ход агента закончился.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnEndReason {
    /// Модель завершила ответ, инструментов больше не требуется.
    Completed,
    /// Ход прерван отменой (`CancellationToken`, Ctrl-C).
    Cancelled,
    /// Достигнут лимит шагов агентского цикла.
    MaxSteps,
    /// Ход завершён из-за ошибки.
    Error,
    /// Ход прерван извне (сигнал, закрытие сессии, отключение клиента).
    Interrupted,
}

/// Запись журнала сессии: один факт, случившийся в сессии.
///
/// Сериализуется как объект с тегом `type` в `snake_case` — формат поля `event` записи
/// `events.jsonl` (см. [`SessionEventEnvelope`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SessionEvent {
    /// Сессия создана.
    SessionCreated {
        /// Идентификатор сессии.
        session_id: String,
        /// Модель, с которой работает сессия.
        model: String,
        /// Время создания сессии в миллисекундах Unix epoch (UTC).
        created_at_ms: i64,
    },
    /// Начался новый ход диалога.
    TurnStarted {
        /// Идентификатор хода, уникальный внутри сессии.
        turn_id: String,
    },
    /// Пользователь отправил сообщение.
    UserMessage {
        /// Идентификатор хода, в рамках которого пришло сообщение.
        turn_id: String,
        /// Сообщение пользователя.
        message: Message,
    },
    /// Модель вернула сообщение на шаге `step`.
    AssistantMessage {
        /// Идентификатор хода.
        turn_id: String,
        /// Номер шага модели внутри хода (с нуля).
        step: u32,
        /// Сообщение модели (текст и/или `tool_calls`).
        message: Message,
    },
    /// Модель запросила вызов инструмента на шаге `step`.
    ToolCallRequested {
        /// Идентификатор хода.
        turn_id: String,
        /// Номер шага модели внутри хода (с нуля).
        step: u32,
        /// Запрошенный вызов.
        call: ToolCall,
    },
    /// Инструмент вернул результат на шаге `step`.
    ToolResult {
        /// Идентификатор хода.
        turn_id: String,
        /// Номер шага модели, в рамках которого выполнялся вызов (с нуля).
        step: u32,
        /// Идентификатор вызова, к которому относится результат.
        call_id: String,
        /// Результат выполнения.
        output: ToolOutput,
    },
    /// Ход завершён.
    TurnFinished {
        /// Идентификатор хода.
        turn_id: String,
        /// Почему ход закончился.
        reason: TurnEndReason,
    },
    /// В сессии произошла ошибка.
    Error {
        /// Идентификатор хода, если ошибка к нему относится.
        turn_id: Option<String>,
        /// Номер шага, если ошибка к нему относится.
        step: Option<u32>,
        /// Описание ошибки для журнала (без секретов).
        message: String,
    },
}

/// Конверт записи журнала сессии.
///
/// В `events.jsonl` запись выглядит так:
///
/// ```json
/// { "seq": 7, "time": "2026-12-07T19:15:00Z",
///   "event": { "type": "turn_started", "turn_id": "t-1" } }
/// ```
///
/// `seq` — монотонный номер события в журнале без дыр (начиная с 0), по нему проверяется
/// целостность журнала при replay. `time` — момент записи в формате RFC 3339 (UTC); ядро
/// его не парсит и не генерирует (это делает владелец журнала), поэтому тип — `String`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionEventEnvelope {
    /// Монотонный номер события в журнале без дыр, начиная с 0.
    pub seq: u64,
    /// Время записи в формате RFC 3339 (UTC), например `2026-12-07T19:15:00Z`.
    pub time: String,
    /// Само событие.
    pub event: SessionEvent,
}

impl SessionEventEnvelope {
    /// Собрать запись журнала.
    pub fn new(seq: u64, time: impl Into<String>, event: SessionEvent) -> Self {
        Self {
            seq,
            time: time.into(),
            event,
        }
    }

    /// Номер следующей записи журнала (для писателя `events.jsonl`).
    pub fn next_seq(&self) -> u64 {
        self.seq.saturating_add(1)
    }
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
    /// Начался ход.
    TurnStarted {
        /// Идентификатор хода.
        turn_id: String,
    },
    /// Пришёл фрагмент текста ответа.
    TextDelta {
        /// Идентификатор хода.
        turn_id: String,
        /// Номер шага модели внутри хода (с нуля).
        step: u32,
        /// Фрагмент текста.
        delta: String,
    },
    /// Пришёл фрагмент reasoning-контента.
    ReasoningDelta {
        /// Идентификатор хода.
        turn_id: String,
        /// Номер шага модели внутри хода (с нуля).
        step: u32,
        /// Фрагмент рассуждения.
        delta: String,
    },
    /// Модель запросила вызов инструмента.
    ToolCallRequested {
        /// Идентификатор хода.
        turn_id: String,
        /// Номер шага модели внутри хода (с нуля).
        step: u32,
        /// Запрошенный вызов.
        call: ToolCall,
    },
    /// Вызов инструмента завершён.
    ToolCallFinished {
        /// Идентификатор хода.
        turn_id: String,
        /// Номер шага модели внутри хода (с нуля).
        step: u32,
        /// Идентификатор вызова.
        call_id: String,
        /// Результат выполнения.
        output: ToolOutput,
    },
    /// Ход завершён.
    TurnFinished {
        /// Идентификатор хода.
        turn_id: String,
        /// Почему ход закончился.
        reason: TurnEndReason,
        /// Суммарный расход токенов по ходу.
        usage: LlmUsage,
    },
    /// Сессия или ход упали с ошибкой.
    Failed {
        /// Идентификатор хода, если ошибка к нему относится.
        turn_id: Option<String>,
        /// Номер шага, если ошибка к нему относится.
        step: Option<u32>,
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
        ToolCall::new(
            "call_1",
            "read_file",
            serde_json::json!({ "path": "README.md" }),
        )
    }

    #[test]
    fn event_envelope_round_trip() {
        let event = SessionEvent::ToolCallRequested {
            turn_id: "t-1".into(),
            step: 2,
            call: sample_call(),
        };
        let envelope = SessionEventEnvelope::new(7, "2026-12-07T19:15:00Z", event);

        let json = serde_json::to_value(&envelope).expect("сериализация");
        assert_eq!(json["seq"], 7);
        assert_eq!(json["time"], "2026-12-07T19:15:00Z");
        assert_eq!(json["event"]["type"], "tool_call_requested");
        assert_eq!(json["event"]["turn_id"], "t-1");
        assert_eq!(json["event"]["step"], 2);

        let restored: SessionEventEnvelope = serde_json::from_value(json).expect("десериализация");
        assert_eq!(restored, envelope);
        assert_eq!(restored.next_seq(), 8);
    }

    #[test]
    fn event_envelope_time_is_rfc3339_string() {
        let envelope = SessionEventEnvelope::new(
            0,
            "2026-12-07T19:15:00.123Z",
            SessionEvent::SessionCreated {
                session_id: "s-1".into(),
                model: "deepseek-chat".into(),
                created_at_ms: 1_700_000_000_000,
            },
        );
        let restored: SessionEventEnvelope =
            serde_json::from_str(&serde_json::to_string(&envelope).expect("сериализация"))
                .expect("десериализация");
        assert_eq!(restored.time, "2026-12-07T19:15:00.123Z");
        assert_eq!(restored.event, envelope.event);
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
        round_trip(
            &SessionEvent::TurnStarted {
                turn_id: "t-1".into(),
            },
            "turn_started",
        );
    }

    #[test]
    fn session_event_user_message_round_trip() {
        round_trip(
            &SessionEvent::UserMessage {
                turn_id: "t-1".into(),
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
                turn_id: "t-1".into(),
                step: 0,
                message: msg,
            },
            "assistant_message",
        );
    }

    #[test]
    fn session_event_tool_call_requested_round_trip() {
        round_trip(
            &SessionEvent::ToolCallRequested {
                turn_id: "t-1".into(),
                step: 1,
                call: sample_call(),
            },
            "tool_call_requested",
        );
    }

    #[test]
    fn session_event_tool_result_round_trip() {
        round_trip(
            &SessionEvent::ToolResult {
                turn_id: "t-1".into(),
                step: 1,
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
                turn_id: "t-1".into(),
                reason: TurnEndReason::Completed,
            },
            "turn_finished",
        );
    }

    #[test]
    fn session_event_error_round_trip() {
        round_trip(
            &SessionEvent::Error {
                turn_id: Some("t-3".into()),
                step: Some(2),
                message: "провайдер недоступен".into(),
            },
            "error",
        );
        round_trip(
            &SessionEvent::Error {
                turn_id: None,
                step: None,
                message: "сессия не найдена".into(),
            },
            "error",
        );
    }

    #[test]
    fn turn_end_reason_round_trip() {
        for (reason, tag) in [
            (TurnEndReason::Completed, "completed"),
            (TurnEndReason::Cancelled, "cancelled"),
            (TurnEndReason::MaxSteps, "max_steps"),
            (TurnEndReason::Error, "error"),
            (TurnEndReason::Interrupted, "interrupted"),
        ] {
            let json = serde_json::to_value(reason).expect("сериализация");
            assert_eq!(json, tag);
            let restored: TurnEndReason = serde_json::from_value(json).expect("десериализация");
            assert_eq!(restored, reason);
        }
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
        round_trip(
            &AgentEvent::TurnStarted {
                turn_id: "t-1".into(),
            },
            "turn_started",
        );
    }

    #[test]
    fn agent_event_text_delta_round_trip() {
        round_trip(
            &AgentEvent::TextDelta {
                turn_id: "t-1".into(),
                step: 0,
                delta: "при".into(),
            },
            "text_delta",
        );
    }

    #[test]
    fn agent_event_reasoning_delta_round_trip() {
        round_trip(
            &AgentEvent::ReasoningDelta {
                turn_id: "t-1".into(),
                step: 0,
                delta: "размышляю".into(),
            },
            "reasoning_delta",
        );
    }

    #[test]
    fn agent_event_tool_call_requested_round_trip() {
        round_trip(
            &AgentEvent::ToolCallRequested {
                turn_id: "t-1".into(),
                step: 1,
                call: sample_call(),
            },
            "tool_call_requested",
        );
    }

    #[test]
    fn agent_event_tool_call_finished_round_trip() {
        round_trip(
            &AgentEvent::ToolCallFinished {
                turn_id: "t-1".into(),
                step: 1,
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
                turn_id: "t-1".into(),
                reason: TurnEndReason::MaxSteps,
                usage: LlmUsage::new(1, 2, 3),
            },
            "turn_finished",
        );
    }

    #[test]
    fn agent_event_failed_round_trip() {
        round_trip(
            &AgentEvent::Failed {
                turn_id: Some("t-4".into()),
                step: Some(0),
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
                turn_id: "t-1".into(),
                message: msg,
            },
            "user_message",
        );
    }
}
