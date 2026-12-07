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
    /// Ход заблокирован политикой: ожидает подтверждения человека (approval, M3).
    Blocked,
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
        /// Суммарный расход токенов за ход (сумма по шагам).
        usage: LlmUsage,
    },
    /// В сессии произошла ошибка.
    ///
    /// Инвариант: `step` без `turn_id` бессмыслен — допустимы только пары
    /// `None/None` (ошибка уровня сессии) и `Some/Some|None` (ошибка внутри хода).
    /// Гарантируется конструкторами [`SessionEvent::error`],
    /// [`SessionEvent::error_in_turn`] и [`SessionEvent::validate`].
    Error {
        /// Идентификатор хода, если ошибка к нему относится.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        turn_id: Option<String>,
        /// Номер шага, если ошибка к нему относится.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<u32>,
        /// Описание ошибки для журнала (без секретов).
        message: String,
    },
}

impl SessionEvent {
    /// Ошибка уровня сессии (вне хода).
    pub fn error(message: impl Into<String>) -> Self {
        Self::Error {
            turn_id: None,
            step: None,
            message: message.into(),
        }
    }

    /// Ошибка внутри хода; `step` указывается только вместе с ходом.
    pub fn error_in_turn(
        turn_id: impl Into<String>,
        step: Option<u32>,
        message: impl Into<String>,
    ) -> Self {
        Self::Error {
            turn_id: Some(turn_id.into()),
            step,
            message: message.into(),
        }
    }

    /// Проверить инварианты события.
    ///
    /// # Errors
    ///
    /// Возвращает [`crate::CoreError::InvalidArgument`], если событие бессмысленно:
    /// сейчас это единственный случай — `step` без `turn_id`.
    pub fn validate(&self) -> Result<(), crate::CoreError> {
        match self {
            Self::Error {
                turn_id: None,
                step: Some(_),
                ..
            } => Err(crate::CoreError::InvalidArgument(
                "SessionEvent::Error: step без turn_id недопустим".to_owned(),
            )),
            _ => Ok(()),
        }
    }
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
    ///
    /// Инвариант тот же, что у [`SessionEvent::Error`]: `step` без `turn_id` недопустим.
    Failed {
        /// Идентификатор хода, если ошибка к нему относится.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        turn_id: Option<String>,
        /// Номер шага, если ошибка к нему относится.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<u32>,
        /// Описание ошибки для отображения.
        error: String,
    },
}

impl AgentEvent {
    /// Ошибка уровня сессии (вне хода).
    pub fn failed(error: impl Into<String>) -> Self {
        Self::Failed {
            turn_id: None,
            step: None,
            error: error.into(),
        }
    }

    /// Ошибка внутри хода; `step` указывается только вместе с ходом.
    pub fn failed_in_turn(
        turn_id: impl Into<String>,
        step: Option<u32>,
        error: impl Into<String>,
    ) -> Self {
        Self::Failed {
            turn_id: Some(turn_id.into()),
            step,
            error: error.into(),
        }
    }

    /// Проверить инварианты события.
    ///
    /// # Errors
    ///
    /// Возвращает [`crate::CoreError::InvalidArgument`], если событие бессмысленно:
    /// сейчас это единственный случай — `step` без `turn_id`.
    pub fn validate(&self) -> Result<(), crate::CoreError> {
        match self {
            Self::Failed {
                turn_id: None,
                step: Some(_),
                ..
            } => Err(crate::CoreError::InvalidArgument(
                "AgentEvent::Failed: step без turn_id недопустим".to_owned(),
            )),
            _ => Ok(()),
        }
    }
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
                usage: LlmUsage::new(10, 20, 30),
            },
            "turn_finished",
        );
        round_trip(
            &SessionEvent::TurnFinished {
                turn_id: "t-2".into(),
                reason: TurnEndReason::Blocked,
                usage: LlmUsage::default(),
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
            (TurnEndReason::Blocked, "blocked"),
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
    fn golden_json_turn_started_envelope() {
        // Формат журнала заморожен литералом: любое изменение тегов/порядка полей
        // сломает этот тест — это и есть защита от дрейфа.
        let json = r#"{"seq":7,"time":"2026-12-07T19:15:00Z","event":{"type":"turn_started","turn_id":"t-1"}}"#;
        let expected = SessionEventEnvelope::new(
            7,
            "2026-12-07T19:15:00Z",
            SessionEvent::TurnStarted {
                turn_id: "t-1".into(),
            },
        );

        // сериализация побайтно
        assert_eq!(
            serde_json::to_string(&expected).expect("сериализация"),
            json
        );
        // десериализация
        let parsed: SessionEventEnvelope = serde_json::from_str(json).expect("десериализация");
        assert_eq!(parsed, expected);
    }

    #[test]
    fn golden_json_turn_finished_with_usage() {
        let json = r#"{"seq":8,"time":"2026-12-07T19:20:11.412Z","event":{"type":"turn_finished","turn_id":"t-1","reason":"completed","usage":{"prompt_tokens":10,"completion_tokens":20,"total_tokens":30}}}"#;
        let expected = SessionEventEnvelope::new(
            8,
            "2026-12-07T19:20:11.412Z",
            SessionEvent::TurnFinished {
                turn_id: "t-1".into(),
                reason: TurnEndReason::Completed,
                usage: LlmUsage::new(10, 20, 30),
            },
        );

        assert_eq!(
            serde_json::to_string(&expected).expect("сериализация"),
            json
        );
        let parsed: SessionEventEnvelope = serde_json::from_str(json).expect("десериализация");
        assert_eq!(parsed, expected);
    }

    #[test]
    fn golden_json_blocked_turn_finished() {
        let json = r#"{"seq":9,"time":"2026-12-07T19:21:00Z","event":{"type":"turn_finished","turn_id":"t-2","reason":"blocked","usage":{"prompt_tokens":0,"completion_tokens":0,"total_tokens":0}}}"#;
        let parsed: SessionEventEnvelope = serde_json::from_str(json).expect("десериализация");
        assert_eq!(
            parsed.event,
            SessionEvent::TurnFinished {
                turn_id: "t-2".into(),
                reason: TurnEndReason::Blocked,
                usage: LlmUsage::default(),
            }
        );
        assert_eq!(serde_json::to_string(&parsed).expect("сериализация"), json);
    }

    #[test]
    fn session_error_omits_absent_turn_and_step() {
        let event = SessionEvent::error("сессия не найдена");
        let json = serde_json::to_string(&event).expect("сериализация");
        assert_eq!(json, r#"{"type":"error","message":"сессия не найдена"}"#);
        let restored: SessionEvent = serde_json::from_str(&json).expect("десериализация");
        assert_eq!(restored, event);
        assert!(event.validate().is_ok());
    }

    #[test]
    fn session_error_in_turn_serializes_present_fields() {
        let event = SessionEvent::error_in_turn("t-3", Some(2), "провайдер недоступен");
        let json = serde_json::to_string(&event).expect("сериализация");
        assert_eq!(
            json,
            r#"{"type":"error","turn_id":"t-3","step":2,"message":"провайдер недоступен"}"#
        );

        // step опционален и внутри хода
        let without_step = SessionEvent::error_in_turn("t-3", None, "boom");
        assert_eq!(
            serde_json::to_string(&without_step).expect("сериализация"),
            r#"{"type":"error","turn_id":"t-3","message":"boom"}"#
        );
    }

    #[test]
    fn agent_failed_omits_absent_turn_and_step() {
        let event = AgentEvent::failed("провайдер недоступен");
        let json = serde_json::to_string(&event).expect("сериализация");
        assert_eq!(json, r#"{"type":"failed","error":"провайдер недоступен"}"#);
        let restored: AgentEvent = serde_json::from_str(&json).expect("десериализация");
        assert_eq!(restored, event);
        assert!(event.validate().is_ok());
    }

    #[test]
    fn failed_with_none_turn_and_none_step_round_trip() {
        round_trip(
            &AgentEvent::Failed {
                turn_id: None,
                step: None,
                error: "сессия закрыта".into(),
            },
            "failed",
        );
    }

    #[test]
    fn step_without_turn_is_rejected() {
        let session = SessionEvent::Error {
            turn_id: None,
            step: Some(3),
            message: "бессмыслица".into(),
        };
        let err = session.validate().expect_err("step без turn_id недопустим");
        assert!(matches!(err, crate::CoreError::InvalidArgument(_)));

        let agent = AgentEvent::Failed {
            turn_id: None,
            step: Some(1),
            error: "бессмыслица".into(),
        };
        assert!(agent.validate().is_err());
    }

    #[test]
    fn valid_error_shapes_pass_validation() {
        assert!(SessionEvent::error("x").validate().is_ok());
        assert!(
            SessionEvent::error_in_turn("t-1", None, "x")
                .validate()
                .is_ok()
        );
        assert!(
            SessionEvent::error_in_turn("t-1", Some(0), "x")
                .validate()
                .is_ok()
        );
        assert!(AgentEvent::failed("x").validate().is_ok());
        assert!(
            AgentEvent::failed_in_turn("t-1", Some(0), "x")
                .validate()
                .is_ok()
        );
        // Прочие события валидны по умолчанию.
        assert!(
            SessionEvent::TurnStarted {
                turn_id: "t-1".into()
            }
            .validate()
            .is_ok()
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
