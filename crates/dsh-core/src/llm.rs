//! Контракт провайдера LLM: запрос, поток событий, приёмник и трейт [`LlmProvider`].
//!
//! Ядро не знает про HTTP/SSE: провайдер сам решает, как получить поток, и передаёт его
//! в [`LlmSink`] (ADR-0001, п. 2).

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::message::Message;
use crate::tool::ToolSpec;

/// Расход токенов на один шаг модели.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmUsage {
    /// Токены промпта (вход).
    #[serde(default)]
    pub prompt_tokens: u32,
    /// Токены ответа (выход).
    #[serde(default)]
    pub completion_tokens: u32,
    /// Суммарные токены.
    #[serde(default)]
    pub total_tokens: u32,
}

impl LlmUsage {
    /// Создать счётчик расхода токенов.
    pub fn new(prompt_tokens: u32, completion_tokens: u32, total_tokens: u32) -> Self {
        Self {
            prompt_tokens,
            completion_tokens,
            total_tokens,
        }
    }
}

/// Причина завершения шага модели.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinishReason {
    /// Модель закончила ответ сама.
    Stop,
    /// Достигнут лимит длины (`max_tokens`).
    Length,
    /// Модель запросила вызовы инструментов.
    ToolCalls,
    /// Ответ отфильтрован провайдером по политике содержимого.
    ContentFilter,
    /// Иное значение, присланное провайдером (сохраняется как есть).
    Other(String),
}

impl FinishReason {
    /// Причина, при которой шаг агента должен продолжиться вызовом инструментов.
    pub fn expects_tool_calls(&self) -> bool {
        matches!(self, Self::ToolCalls)
    }
}

/// Запрос к провайдеру LLM на один шаг.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LlmRequest {
    /// Имя модели, например `deepseek-chat`.
    pub model: String,
    /// История диалога в порядке применения.
    pub messages: Vec<Message>,
    /// Доступные инструменты; пустой вектор — вызовы инструментов запрещены.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolSpec>,
    /// Температура сэмплирования; `None` — дефолт провайдера.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    /// Лимит токенов ответа; `None` — дефолт провайдера.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
}

impl LlmRequest {
    /// Запрос с обязательными полями и дефолтами для остальных.
    pub fn new(model: impl Into<String>, messages: Vec<Message>) -> Self {
        Self {
            model: model.into(),
            messages,
            tools: Vec::new(),
            temperature: None,
            max_tokens: None,
        }
    }

    /// Задать доступные инструменты (builder-стиль).
    pub fn with_tools(mut self, tools: Vec<ToolSpec>) -> Self {
        self.tools = tools;
        self
    }

    /// Задать температуру (builder-стиль).
    pub fn with_temperature(mut self, temperature: f32) -> Self {
        self.temperature = Some(temperature);
        self
    }

    /// Задать лимит токенов ответа (builder-стиль).
    pub fn with_max_tokens(mut self, max_tokens: u32) -> Self {
        self.max_tokens = Some(max_tokens);
        self
    }
}

/// Событие потока от провайдера LLM.
///
/// Сериализуется с тегом `type` и полем `data`, чтобы unit- и newtype-варианты
/// укладывались в один формат.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum LlmEvent {
    /// Очередной фрагмент видимого текста ответа.
    TextDelta(String),
    /// Фрагмент «рассуждения» модели (reasoning-контент).
    ReasoningDelta(String),
    /// Фрагмент вызова инструмента; аргументы приходят по кускам и склеиваются по `index`.
    ToolCallDelta {
        /// Порядковый номер вызова в ответе (с нуля).
        index: usize,
        /// Идентификатор вызова; приходит только в первом фрагменте.
        id: Option<String>,
        /// Имя инструмента; приходит только в первом фрагменте.
        name: Option<String>,
        /// Очередной фрагмент JSON-аргументов.
        args_delta: String,
    },
    /// Расход токенов по шагу — необязательный дубль для стриминговых клиентов: провайдер
    /// может прислать его раньше [`LlmEvent::Done`], а может не присылать вовсе.
    Usage(LlmUsage),
    /// Поток завершён: причина остановки и итоговый расход токенов за шаг.
    ///
    /// `usage` здесь всегда присутствует (даже если провайдер уже прислал [`LlmEvent::Usage`]),
    /// поэтому агентскому циклу достаточно брать расход отсюда.
    Done {
        /// Причина завершения шага.
        reason: FinishReason,
        /// Итоговый расход токенов за шаг.
        usage: LlmUsage,
    },
}

/// Приёмник событий потока от провайдера.
///
/// Реализуется потребителем (агентский цикл, UI, тест): [`LlmProvider`] лишь передаёт события.
pub trait LlmSink: Send {
    /// Принять событие потока.
    ///
    /// # Errors
    ///
    /// Возвращает [`CoreError`], чтобы прервать стриминг (например, при отмене).
    fn on_event(&mut self, event: LlmEvent) -> Result<(), CoreError>;
}

impl LlmSink for Vec<LlmEvent> {
    fn on_event(&mut self, event: LlmEvent) -> Result<(), CoreError> {
        self.push(event);
        Ok(())
    }
}

/// Провайдер LLM: превращает [`LlmRequest`] в поток [`LlmEvent`].
///
/// Трейт object-safe (благодаря `async-trait`): ядро держит `Box<dyn LlmProvider>`
/// и не зависит от конкретной реализации (HTTP, mock, локальная модель).
#[async_trait]
pub trait LlmProvider: Send + Sync {
    /// Запустить шаг модели, передавая события в `sink`.
    ///
    /// # Errors
    ///
    /// Возвращает [`CoreError`], если запрос не удался, поток прерван или провайдер
    /// нарушил контракт.
    async fn stream(&self, req: LlmRequest, sink: &mut dyn LlmSink) -> Result<LlmUsage, CoreError>;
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

    #[test]
    fn usage_round_trip() {
        let usage = LlmUsage::new(10, 20, 30);
        let json = serde_json::to_value(usage).expect("сериализация");
        assert_eq!(json["total_tokens"], 30);
        let restored: LlmUsage = serde_json::from_value(json).expect("десериализация");
        assert_eq!(restored, usage);
    }

    #[test]
    fn finish_reason_round_trip() {
        for (reason, tag) in [
            (FinishReason::Stop, "stop"),
            (FinishReason::Length, "length"),
            (FinishReason::ToolCalls, "tool_calls"),
            (FinishReason::ContentFilter, "content_filter"),
        ] {
            assert_eq!(serde_json::to_value(&reason).expect("json"), tag);
            let restored: FinishReason =
                serde_json::from_value(serde_json::to_value(&reason).expect("json"))
                    .expect("десериализация");
            assert_eq!(restored, reason);
        }
    }

    #[test]
    fn finish_reason_other_round_trip() {
        let reason = FinishReason::Other("provider_specific_stop".into());
        let json = serde_json::to_value(&reason).expect("сериализация");
        assert_eq!(
            json,
            serde_json::json!({ "other": "provider_specific_stop" })
        );

        let restored: FinishReason = serde_json::from_value(json).expect("десериализация");
        assert_eq!(restored, reason);
        assert!(!reason.expects_tool_calls());
        assert!(FinishReason::ToolCalls.expects_tool_calls());
    }

    #[test]
    fn llm_event_text_delta_round_trip() {
        round_trip(&LlmEvent::TextDelta("привет".into()), "text_delta");
    }

    #[test]
    fn llm_event_reasoning_delta_round_trip() {
        round_trip(&LlmEvent::ReasoningDelta("думаю".into()), "reasoning_delta");
    }

    #[test]
    fn llm_event_tool_call_delta_round_trip() {
        let full = LlmEvent::ToolCallDelta {
            index: 0,
            id: Some("call_1".into()),
            name: Some("read_file".into()),
            args_delta: "{\"path\":".into(),
        };
        round_trip(&full, "tool_call_delta");

        let continuation = LlmEvent::ToolCallDelta {
            index: 1,
            id: None,
            name: None,
            args_delta: "\"README.md\"}".into(),
        };
        round_trip(&continuation, "tool_call_delta");
    }

    #[test]
    fn llm_event_usage_round_trip() {
        round_trip(&LlmEvent::Usage(LlmUsage::new(3, 4, 7)), "usage");
    }

    #[test]
    fn llm_event_done_round_trip() {
        let done = LlmEvent::Done {
            reason: FinishReason::ToolCalls,
            usage: LlmUsage::new(10, 20, 30),
        };
        round_trip(&done, "done");

        // `usage` всегда едет внутри `Done`, поэтому циклу достаточно читать его оттуда.
        let json = serde_json::to_value(&done).expect("сериализация");
        assert_eq!(json["data"]["reason"], "tool_calls");
        assert_eq!(
            json["data"]["usage"]["total_tokens"], 30,
            "Done несёт usage: {json}"
        );
        let restored: LlmEvent = serde_json::from_value(json).expect("десериализация");
        assert_eq!(restored, done);

        round_trip(
            &LlmEvent::Done {
                reason: FinishReason::Other("weird".into()),
                usage: LlmUsage::default(),
            },
            "done",
        );
    }

    #[test]
    fn minimal_llm_request_skips_optional_fields() {
        let req = LlmRequest::new("deepseek-chat", vec![Message::user("привет")]);
        let json = serde_json::to_value(&req).expect("сериализация");
        assert!(json.get("tools").is_none(), "пустые tools не сериализуются");
        assert!(
            json.get("temperature").is_none(),
            "None temperature не сериализуется"
        );
        assert!(
            json.get("max_tokens").is_none(),
            "None max_tokens не сериализуется"
        );
        assert_eq!(json["model"], "deepseek-chat");

        let restored: LlmRequest = serde_json::from_value(json).expect("десериализация");
        assert_eq!(restored, req);
        assert!(restored.tools.is_empty());
        assert_eq!(restored.temperature, None);
    }

    #[test]
    fn llm_request_round_trip() {
        let req = LlmRequest::new(
            "deepseek-chat",
            vec![
                crate::message::Message::system("ты — ассистент"),
                crate::message::Message::user("привет")
                    .with_part(ContentPart::image("image/jpeg", "AAAA")),
            ],
        )
        .with_tools(vec![ToolSpec::new("shell", "запускает команду")])
        .with_temperature(0.2)
        .with_max_tokens(1024);

        assert_eq!(req.messages[1].role, Role::User);
        let json = serde_json::to_value(&req).expect("сериализация");
        assert_eq!(json["tools"][0]["name"], "shell");
        let restored: LlmRequest = serde_json::from_value(json).expect("десериализация");
        assert_eq!(restored, req);
    }
}
