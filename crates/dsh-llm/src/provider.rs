//! OpenAI-совместимый провайдер с потоковым разбором SSE.
//!
//! Провайдер обслуживает любой сервис с контрактом `POST /chat/completions` и `stream: true`
//! (DeepSeek, OpenAI-совместимые шлюзы). Он не ретраит и не кэширует: политика повторов —
//! на границе шага агентского цикла (ADR-0001 §6).

use async_trait::async_trait;
use dsh_core::{
    ContentPart, CoreError, FinishReason, LlmEvent, LlmProvider, LlmRequest, LlmSink, LlmUsage,
    Message, Role, ToolSpec,
};
use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::assembler::ToolCallAccumulator;
use crate::sse::{SseEvent, SseParser};

/// Таймаут запроса по умолчанию, секунды.
pub const DEFAULT_TIMEOUT_SECS: u64 = 120;

/// Настройки OpenAI-совместимого провайдера.
#[derive(Debug, Clone)]
pub struct OpenAiCompatConfig {
    /// Базовый URL API без завершающего `/`, например `https://api.deepseek.com`.
    pub base_url: String,
    /// Ключ доступа. Передаётся вызывающей стороной из `Secret::expose()`, в логи не попадает.
    pub api_key: String,
    /// Модель по умолчанию, если в запросе не указана.
    pub model: String,
    /// Таймаут одного запроса, секунды.
    pub timeout_secs: u64,
}

impl OpenAiCompatConfig {
    /// Настройки с таймаутом по умолчанию.
    #[must_use]
    pub fn new(
        base_url: impl Into<String>,
        api_key: impl Into<String>,
        model: impl Into<String>,
    ) -> Self {
        Self {
            base_url: base_url.into(),
            api_key: api_key.into(),
            model: model.into(),
            timeout_secs: DEFAULT_TIMEOUT_SECS,
        }
    }

    /// Задать таймаут запроса.
    #[must_use]
    pub fn with_timeout_secs(mut self, seconds: u64) -> Self {
        self.timeout_secs = seconds;
        self
    }
}

/// Провайдер, работающий с OpenAI-совместимым API.
#[derive(Debug, Clone)]
pub struct OpenAiCompatProvider {
    config: OpenAiCompatConfig,
    client: reqwest::Client,
}

impl OpenAiCompatProvider {
    /// Создать провайдера с собственным HTTP-клиентом.
    ///
    /// # Errors
    ///
    /// Возвращает [`CoreError::Provider`], если не удалось собрать HTTP-клиент
    /// (например, из-за несовместимой конфигурации TLS).
    pub fn new(config: OpenAiCompatConfig) -> Result<Self, CoreError> {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(config.timeout_secs))
            .build()
            .map_err(|error| {
                CoreError::Provider(format!("не удалось создать HTTP-клиент: {error}"))
            })?;
        Ok(Self { config, client })
    }

    /// Создать провайдера с готовым HTTP-клиентом (например, с общим пулом соединений).
    #[must_use]
    pub fn with_client(config: OpenAiCompatConfig, client: reqwest::Client) -> Self {
        Self { config, client }
    }

    /// Адрес эндпоинта чата.
    #[must_use]
    pub fn chat_url(&self) -> String {
        format!(
            "{}/chat/completions",
            self.config.base_url.trim_end_matches('/')
        )
    }

    /// Собрать тело запроса.
    fn build_body(&self, request: &LlmRequest) -> Result<Value, CoreError> {
        let model = if request.model.is_empty() {
            self.config.model.clone()
        } else {
            request.model.clone()
        };
        let messages: Vec<Value> = request
            .messages
            .iter()
            .map(message_json)
            .collect::<Result<_, _>>()?;

        let mut body = json!({
            "model": model,
            "messages": messages,
            "stream": true,
            "stream_options": { "include_usage": true },
        });
        if !request.tools.is_empty() {
            let tools: Vec<Value> = request.tools.iter().map(tool_json).collect();
            body["tools"] = json!(tools);
            body["tool_choice"] = json!("auto");
        }
        if let Some(temperature) = request.temperature {
            body["temperature"] = json!(temperature);
        }
        if let Some(max_tokens) = request.max_tokens {
            body["max_tokens"] = json!(max_tokens);
        }
        Ok(body)
    }
}

/// Преобразовать сообщение ядра в формат OpenAI.
fn message_json(message: &Message) -> Result<Value, CoreError> {
    let mut content = String::new();
    for part in &message.content {
        match part {
            ContentPart::Text { text } => content.push_str(text),
            ContentPart::ToolResult { output, .. } => content.push_str(&output.content),
            ContentPart::Image { .. } => {
                return Err(CoreError::InvalidArgument(
                    "изображения в сообщениях пока не поддерживаются".to_owned(),
                ));
            }
        }
    }

    let role = match message.role {
        Role::System => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    };
    let mut object = json!({ "role": role, "content": content });

    if !message.tool_calls.is_empty() {
        let calls: Vec<Value> = message
            .tool_calls
            .iter()
            .map(|call| {
                let arguments = if call.raw_arguments.is_empty() {
                    call.arguments.to_string()
                } else {
                    call.raw_arguments.clone()
                };
                json!({
                    "id": call.id,
                    "type": "function",
                    "function": { "name": call.name, "arguments": arguments },
                })
            })
            .collect();
        object["tool_calls"] = json!(calls);
    }
    if let Some(call_id) = &message.tool_call_id {
        object["tool_call_id"] = json!(call_id);
    }
    if let Some(name) = &message.name {
        object["name"] = json!(name);
    }
    Ok(object)
}

/// Преобразовать схему инструмента в формат OpenAI.
fn tool_json(spec: &ToolSpec) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": spec.name,
            "description": spec.description,
            "parameters": spec.parameters,
        },
    })
}

/// Чанк потокового ответа (только нужные поля; неизвестные игнорируются).
#[derive(Debug, serde::Deserialize)]
struct ChatChunk {
    #[serde(default)]
    choices: Vec<Choice>,
    #[serde(default)]
    usage: Option<UsagePayload>,
}

#[derive(Debug, serde::Deserialize)]
struct Choice {
    #[serde(default)]
    delta: Delta,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Debug, Default, serde::Deserialize)]
struct Delta {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    reasoning_content: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<ToolDelta>>,
}

#[derive(Debug, serde::Deserialize)]
struct ToolDelta {
    #[serde(default)]
    index: usize,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    function: Option<FunctionDelta>,
}

#[derive(Debug, Default, serde::Deserialize)]
struct FunctionDelta {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arguments: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
struct UsagePayload {
    #[serde(default)]
    prompt_tokens: u32,
    #[serde(default)]
    completion_tokens: u32,
    #[serde(default)]
    total_tokens: u32,
}

impl From<UsagePayload> for LlmUsage {
    fn from(payload: UsagePayload) -> Self {
        Self::new(
            payload.prompt_tokens,
            payload.completion_tokens,
            payload.total_tokens,
        )
    }
}

/// Причина завершения из строки провайдера.
fn finish_reason(raw: &str) -> FinishReason {
    match raw {
        "stop" => FinishReason::Stop,
        "length" => FinishReason::Length,
        "tool_calls" => FinishReason::ToolCalls,
        "content_filter" => FinishReason::ContentFilter,
        other => FinishReason::Other(other.to_owned()),
    }
}

/// Ошибка по HTTP-статусу ответа.
fn error_for_status(status: reqwest::StatusCode, body: &str) -> CoreError {
    let snippet: String = body.chars().take(200).collect();
    match status.as_u16() {
        401 | 403 => {
            CoreError::Provider(format!("авторизация отклонена (HTTP {status}): {snippet}"))
        }
        429 => CoreError::Provider(format!("превышен лимит запросов (HTTP 429): {snippet}")),
        500..=599 => CoreError::Provider(format!(
            "ошибка на стороне провайдера (HTTP {status}): {snippet}"
        )),
        _ => CoreError::Provider(format!(
            "неожиданный ответ провайдера (HTTP {status}): {snippet}"
        )),
    }
}

/// Состояние разбора одного шага.
#[derive(Debug, Default)]
struct StepState {
    usage: LlmUsage,
    finish: Option<FinishReason>,
    done: bool,
    accumulator: ToolCallAccumulator,
}

impl StepState {
    /// Разобрать одно SSE-событие и передать результат приёмнику.
    fn apply(&mut self, event: &SseEvent, sink: &mut dyn LlmSink) -> Result<(), CoreError> {
        if event.is_done_marker() {
            self.done = true;
            return Ok(());
        }
        let Some(data) = event.data() else {
            return Ok(());
        };
        let chunk: ChatChunk = serde_json::from_str(data)
            .map_err(|error| CoreError::Provider(format!("некорректный чанк потока: {error}")))?;

        for choice in chunk.choices {
            let delta = choice.delta;
            if let Some(text) = delta.content.filter(|text| !text.is_empty()) {
                sink.on_event(LlmEvent::TextDelta(text))?;
            }
            if let Some(reasoning) = delta.reasoning_content.filter(|text| !text.is_empty()) {
                sink.on_event(LlmEvent::ReasoningDelta(reasoning))?;
            }
            for call in delta.tool_calls.unwrap_or_default() {
                let name = call.function.as_ref().and_then(|f| f.name.clone());
                let args = call
                    .function
                    .as_ref()
                    .and_then(|f| f.arguments.clone())
                    .unwrap_or_default();
                self.accumulator
                    .push(call.index, call.id.as_deref(), name.as_deref(), &args);
                sink.on_event(LlmEvent::ToolCallDelta {
                    index: call.index,
                    id: call.id,
                    name,
                    args_delta: args,
                })?;
            }
            if let Some(raw) = choice.finish_reason {
                self.finish = Some(finish_reason(&raw));
            }
        }

        // Расход приходит вместе с финальным чанком: отдаём его после дельт этого чанка,
        // чтобы порядок событий в потоке был «текст → расход → завершение».
        if let Some(usage) = chunk.usage {
            self.usage = LlmUsage::from(usage);
            sink.on_event(LlmEvent::Usage(self.usage))?;
        }
        Ok(())
    }
}

#[async_trait]
impl LlmProvider for OpenAiCompatProvider {
    async fn stream(
        &self,
        request: LlmRequest,
        sink: &mut dyn LlmSink,
    ) -> Result<LlmUsage, CoreError> {
        let body = self.build_body(&request)?;
        let response = self
            .client
            .post(self.chat_url())
            .bearer_auth(&self.config.api_key)
            .json(&body)
            .send()
            .await
            .map_err(|error| {
                if error.is_timeout() {
                    CoreError::Provider(format!("таймаут запроса к провайдеру: {error}"))
                } else {
                    CoreError::Provider(format!("транспортная ошибка: {error}"))
                }
            })?;

        let status = response.status();
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            return Err(error_for_status(status, &text));
        }

        let mut stream = response.bytes_stream();
        let mut parser = SseParser::new();
        let mut state = StepState::default();

        while let Some(chunk) = stream.next().await {
            let chunk =
                chunk.map_err(|error| CoreError::Provider(format!("обрыв потока: {error}")))?;
            for event in parser.push(&chunk) {
                state.apply(&event, sink)?;
                if state.done {
                    break;
                }
            }
            if state.done {
                break;
            }
        }

        if !state.done
            && let Some(event) = parser.finish()
        {
            state.apply(&event, sink)?;
        }

        let reason = state.finish.clone().unwrap_or(FinishReason::Stop);
        sink.on_event(LlmEvent::Done {
            reason,
            usage: state.usage,
        })?;
        Ok(state.usage)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::{LlmSink, Message, ToolCall};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[derive(Default)]
    struct CollectSink {
        events: Vec<LlmEvent>,
    }

    impl LlmSink for CollectSink {
        fn on_event(&mut self, event: LlmEvent) -> Result<(), CoreError> {
            self.events.push(event);
            Ok(())
        }
    }

    fn provider(server: &MockServer) -> OpenAiCompatProvider {
        OpenAiCompatProvider::new(OpenAiCompatConfig::new(
            server.uri(),
            "test-key",
            "deepseek-chat",
        ))
        .expect("провайдер создаётся")
    }

    fn request() -> LlmRequest {
        LlmRequest::new("deepseek-chat", vec![Message::user("привет")])
    }

    #[tokio::test]
    async fn streams_text_and_returns_usage() {
        let server = MockServer::start().await;
        let body = concat!(
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"При\"}}]}\n\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"вет\"},\"finish_reason\":\"stop\"}],",
            "\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":7,\"total_tokens\":12}}\n\n",
            "data: [DONE]\n\n",
        );
        Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_string(body))
            .mount(&server)
            .await;

        let mut sink = CollectSink::default();
        let usage = provider(&server)
            .stream(request(), &mut sink)
            .await
            .expect("поток разобран");

        assert_eq!(usage, LlmUsage::new(5, 7, 12));
        assert!(matches!(&sink.events[0], LlmEvent::TextDelta(text) if text == "При"));
        assert!(matches!(&sink.events[1], LlmEvent::TextDelta(text) if text == "вет"));
        assert!(
            sink.events
                .iter()
                .any(|event| matches!(event, LlmEvent::Usage(_)))
        );
        assert!(matches!(
            sink.events.last(),
            Some(LlmEvent::Done { reason: FinishReason::Stop, usage }) if *usage == LlmUsage::new(5, 7, 12)
        ));
    }

    #[tokio::test]
    async fn assembles_tool_call_from_deltas() {
        let server = MockServer::start().await;
        let body = concat!(
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",",
            "\"function\":{\"name\":\"read_file\",\"arguments\":\"{\\\"path\\\":\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,",
            "\"function\":{\"arguments\":\"\\\"a.txt\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}],",
            "\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":4,\"total_tokens\":7}}\n\n",
            "data: [DONE]\n\n",
        );
        Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_string(body))
            .mount(&server)
            .await;

        let mut sink = CollectSink::default();
        provider(&server)
            .stream(request(), &mut sink)
            .await
            .expect("поток разобран");

        let mut accumulator = ToolCallAccumulator::new();
        for event in &sink.events {
            if let LlmEvent::ToolCallDelta {
                index,
                id,
                name,
                args_delta,
            } = event
            {
                accumulator.push(*index, id.as_deref(), name.as_deref(), args_delta);
            }
        }
        let calls: Vec<ToolCall> = accumulator.finish();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].id, "call_1");
        assert_eq!(calls[0].name, "read_file");
        assert_eq!(calls[0].arguments["path"], "a.txt");
        assert_eq!(calls[0].raw_arguments, "{\"path\":\"a.txt\"}");
        assert!(matches!(
            sink.events.last(),
            Some(LlmEvent::Done {
                reason: FinishReason::ToolCalls,
                ..
            })
        ));
    }

    #[tokio::test]
    async fn maps_rate_limit_to_provider_error() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .respond_with(ResponseTemplate::new(429).set_body_string("slow down"))
            .mount(&server)
            .await;

        let mut sink = CollectSink::default();
        let error = provider(&server)
            .stream(request(), &mut sink)
            .await
            .expect_err("429 — ошибка");
        match error {
            CoreError::Provider(message) => {
                assert!(message.contains("429"), "{message}");
                assert!(message.contains("лимит"), "{message}");
            }
            other => panic!("ожидали Provider, получили {other:?}"),
        }
    }

    #[tokio::test]
    async fn invalid_json_chunk_is_protocol_error() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_string("data: {not json}\n\n"))
            .mount(&server)
            .await;

        let mut sink = CollectSink::default();
        let error = provider(&server)
            .stream(request(), &mut sink)
            .await
            .expect_err("некорректный чанк");
        assert!(matches!(error, CoreError::Provider(_)));
    }

    #[tokio::test]
    async fn sends_tools_only_when_present() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_string("data: [DONE]\n\n"))
            .mount(&server)
            .await;

        let mut with_tools = request();
        with_tools.tools = vec![ToolSpec {
            name: "read_file".to_owned(),
            description: "читает файл".to_owned(),
            parameters: json!({"type": "object"}),
        }];
        let mut sink = CollectSink::default();
        provider(&server)
            .stream(with_tools, &mut sink)
            .await
            .expect("поток");

        let received = server.received_requests().await.expect("запросы");
        let body: Value = serde_json::from_slice(&received[0].body).expect("тело запроса — JSON");
        assert_eq!(body["tools"][0]["function"]["name"], "read_file");
        assert_eq!(body["tool_choice"], "auto");
        assert_eq!(body["stream"], true);
        assert_eq!(body["messages"][0]["role"], "user");
    }

    #[tokio::test]
    async fn omits_tools_when_empty() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_string("data: [DONE]\n\n"))
            .mount(&server)
            .await;

        let mut sink = CollectSink::default();
        provider(&server)
            .stream(request(), &mut sink)
            .await
            .expect("поток");

        let received = server.received_requests().await.expect("запросы");
        let body: Value = serde_json::from_slice(&received[0].body).expect("JSON");
        assert!(body.get("tools").is_none());
        assert!(body.get("tool_choice").is_none());
    }
}
