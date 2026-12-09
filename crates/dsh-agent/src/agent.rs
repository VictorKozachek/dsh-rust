//! Агентский цикл: шаги модели, исполнение инструментов, события хода.
//!
//! Один ход (`run`) — это последовательность шагов: запрос к модели, при необходимости исполнение
//! вызванных инструментов и следующий запрос. Ход завершается, когда модель ответила без вызовов
//! инструментов, либо при исчерпании лимита шагов, ошибке провайдера или отмене.
//!
//! Цикл не знает про транспорт и журнал: он принимает провайдера, реестр инструментов и приёмник
//! событий. Запись в журнал сессии — задача вызывающей стороны (ADR-0001 §2–3).

use std::path::PathBuf;
use std::sync::Arc;

use dsh_core::{
    CoreError, FinishReason, LlmEvent, LlmProvider, LlmRequest, LlmSink, LlmUsage, Message,
    ToolCall, ToolContext, ToolOutput,
};
use dsh_llm::ToolCallAccumulator;
use dsh_policy::{Decision, Policy};
use dsh_tools::ToolRegistry;

/// Предел шагов по умолчанию.
pub const DEFAULT_MAX_STEPS: u32 = 32;

/// Настройки агентского цикла.
#[derive(Debug, Clone)]
pub struct AgentConfig {
    /// Модель, передаваемая провайдеру.
    pub model: String,
    /// Системная инструкция (добавляется в начало истории при создании запроса).
    pub system_prompt: Option<String>,
    /// Предел шагов на один ход.
    pub max_steps: u32,
    /// Температура сэмплирования.
    pub temperature: Option<f32>,
    /// Лимит токенов ответа.
    pub max_tokens: Option<u32>,
}

impl AgentConfig {
    /// Настройки с моделью и остальными значениями по умолчанию.
    #[must_use]
    pub fn new(model: impl Into<String>) -> Self {
        Self {
            model: model.into(),
            system_prompt: None,
            max_steps: DEFAULT_MAX_STEPS,
            temperature: None,
            max_tokens: None,
        }
    }

    /// Задать системную инструкцию.
    #[must_use]
    pub fn with_system_prompt(mut self, prompt: impl Into<String>) -> Self {
        self.system_prompt = Some(prompt.into());
        self
    }

    /// Задать предел шагов.
    #[must_use]
    pub fn with_max_steps(mut self, steps: u32) -> Self {
        self.max_steps = steps.max(1);
        self
    }
}

/// Событие хода, которое получает вызывающая сторона.
#[derive(Debug, Clone, PartialEq)]
pub enum AgentEvent {
    /// Начался шаг с указанным номером (с нуля).
    StepStarted {
        /// Номер шага.
        step: u32,
    },
    /// Фрагмент текста ответа.
    TextDelta(String),
    /// Фрагмент рассуждения модели.
    ReasoningDelta(String),
    /// Инструмент вызван: идентификатор, имя и аргументы.
    ToolCallStarted {
        /// Идентификатор вызова (связывает вызов и результат в журнале).
        call_id: String,
        /// Имя инструмента.
        name: String,
        /// Аргументы вызова.
        arguments: serde_json::Value,
    },
    /// Инструмент завершился.
    ToolCallFinished {
        /// Идентификатор вызова.
        call_id: String,
        /// Имя инструмента.
        name: String,
        /// Результат выполнения.
        output: ToolOutput,
    },
    /// Ход завершён: причина и суммарный расход.
    TurnFinished {
        /// Причина завершения.
        reason: FinishReason,
        /// Суммарный расход токенов за ход.
        usage: LlmUsage,
    },
}

/// Приёмник событий хода.
pub trait AgentSink: Send {
    /// Принять событие.
    ///
    /// # Errors
    ///
    /// Возвращает ошибку, чтобы прервать ход (например, при отмене по Ctrl-C).
    fn on_event(&mut self, event: AgentEvent) -> Result<(), CoreError>;
}

impl AgentSink for Vec<AgentEvent> {
    fn on_event(&mut self, event: AgentEvent) -> Result<(), CoreError> {
        self.push(event);
        Ok(())
    }
}

/// Итог хода.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnOutcome {
    /// Причина завершения последнего шага.
    pub reason: FinishReason,
    /// Сколько шагов выполнено.
    pub steps: u32,
    /// Суммарный расход токенов за ход.
    pub usage: LlmUsage,
}

/// Агентский цикл.
pub struct Agent {
    provider: Arc<dyn LlmProvider>,
    tools: Arc<ToolRegistry>,
    cwd: PathBuf,
    config: AgentConfig,
    policy: Option<Arc<Policy>>,
    delegate: Option<Arc<dyn dsh_core::DelegateSink>>,
}

impl Agent {
    /// Создать цикл поверх провайдера и реестра инструментов.
    #[must_use]
    pub fn new(
        provider: Arc<dyn LlmProvider>,
        tools: Arc<ToolRegistry>,
        cwd: impl Into<PathBuf>,
        config: AgentConfig,
    ) -> Self {
        Self {
            provider,
            tools,
            cwd: cwd.into(),
            config,
            policy: None,
            delegate: None,
        }
    }

    /// Задать приёмник делегирования (ADR-0011): действие уходит дежурной роли.
    #[must_use]
    pub fn with_delegate(mut self, sink: Arc<dyn dsh_core::DelegateSink>) -> Self {
        self.delegate = Some(sink);
        self
    }

    /// Задать политику инструментов (ADR-0011): запрещённые инструменты не показываются модели,
    /// а их вызов возвращает результат-ошибку и не останавливает ход.
    #[must_use]
    pub fn with_policy(mut self, policy: Arc<Policy>) -> Self {
        self.policy = Some(policy);
        self
    }

    /// Выполнить один ход, дописывая сообщения в `messages`.
    ///
    /// # Errors
    ///
    /// Возвращает [`CoreError`], если провайдер вернул ошибку, приёмник прервал ход
    /// или исчерпан лимит шагов.
    pub async fn run(
        &self,
        messages: &mut Vec<Message>,
        sink: &mut dyn AgentSink,
    ) -> Result<TurnOutcome, CoreError> {
        let mut usage_total = LlmUsage::default();
        let mut specs = self.tools.specs();
        if let Some(policy) = &self.policy {
            let names: Vec<String> = specs.iter().map(|spec| spec.name.clone()).collect();
            let allowed = policy.allowed_tools(&names);
            specs.retain(|spec| allowed.contains(&spec.name));
        }

        for step in 0..self.config.max_steps {
            sink.on_event(AgentEvent::StepStarted { step })?;

            let mut request = LlmRequest::new(self.config.model.clone(), messages.clone());
            request.tools = specs.clone();
            request.temperature = self.config.temperature;
            request.max_tokens = self.config.max_tokens;

            let (reason, calls, text) = {
                let mut collector = Collector::new(&mut *sink);
                let usage = self.provider.stream(request, &mut collector).await?;
                usage_total.prompt_tokens += usage.prompt_tokens;
                usage_total.completion_tokens += usage.completion_tokens;
                usage_total.total_tokens += usage.total_tokens;
                (
                    collector.reason.clone(),
                    collector.take_calls(),
                    std::mem::take(&mut collector.text),
                )
            };
            let calls_empty = calls.is_empty();

            if text.is_empty() {
                messages.push(Message::assistant_tool_calls(calls.clone()));
            } else {
                let mut message = Message::assistant(text);
                message.tool_calls = calls.clone();
                messages.push(message);
            }

            if calls_empty {
                let outcome = TurnOutcome {
                    reason,
                    steps: step + 1,
                    usage: usage_total,
                };
                sink.on_event(AgentEvent::TurnFinished {
                    reason: outcome.reason.clone(),
                    usage: outcome.usage,
                })?;
                return Ok(outcome);
            }

            self.execute_calls(&calls, messages, sink).await?;
        }

        Err(CoreError::MaxSteps(self.config.max_steps))
    }

    /// Выполнить вызовы инструментов и дописать результаты в историю.
    async fn execute_calls(
        &self,
        calls: &[ToolCall],
        messages: &mut Vec<Message>,
        sink: &mut dyn AgentSink,
    ) -> Result<(), CoreError> {
        for call in calls {
            sink.on_event(AgentEvent::ToolCallStarted {
                call_id: call.id.clone(),
                name: call.name.clone(),
                arguments: call.arguments.clone(),
            })?;

            let context = ToolContext::new(call.id.clone(), self.cwd.clone());

            // Политика проверяется ДО исполнения: отказ — результат инструмента, а не остановка хода.
            if let Some(policy) = &self.policy {
                let path = call
                    .arguments
                    .get("path")
                    .and_then(serde_json::Value::as_str);
                match policy.evaluate(&call.name, path) {
                    Decision::Deny { reason } => {
                        let output = ToolOutput {
                            content: format!("policy_denied: {reason}"),
                            is_error: true,
                        };
                        sink.on_event(AgentEvent::ToolCallFinished {
                            call_id: call.id.clone(),
                            name: call.name.clone(),
                            output: output.clone(),
                        })?;
                        messages.push(Message::tool_result(call.id.clone(), output));
                        continue;
                    }
                    Decision::Delegate { to_role } => {
                        // Действие передаётся дежурной роли: сама модель не исполняет его и не ждёт.
                        let output = match &self.delegate {
                            Some(handler) => match handler
                                .delegate(&to_role, &call.name, &call.arguments)
                                .await
                            {
                                Ok(order_id) => ToolOutput {
                                    content: format!(
                                        "delegated_to={to_role} order={order_id}: действие передано дежурному агенту"
                                    ),
                                    is_error: false,
                                },
                                Err(error) => ToolOutput {
                                    content: format!("delegate_failed: {error}"),
                                    is_error: true,
                                },
                            },
                            None => ToolOutput {
                                content: format!(
                                    "policy_denied: действие требует делегирования роли {to_role}, но приёмник не настроен"
                                ),
                                is_error: true,
                            },
                        };
                        sink.on_event(AgentEvent::ToolCallFinished {
                            call_id: call.id.clone(),
                            name: call.name.clone(),
                            output: output.clone(),
                        })?;
                        messages.push(Message::tool_result(call.id.clone(), output));
                        continue;
                    }
                    Decision::Allow => {}
                }
            }

            let output = match self
                .tools
                .call(&call.name, call.arguments.clone(), &context)
                .await
            {
                Ok(output) => output,
                Err(dsh_core::ToolError::Cancelled(_)) => return Err(CoreError::Cancelled),
                Err(error) => ToolOutput {
                    content: format!("ошибка инструмента `{}`: {error}", call.name),
                    is_error: true,
                },
            };

            sink.on_event(AgentEvent::ToolCallFinished {
                call_id: call.id.clone(),
                name: call.name.clone(),
                output: output.clone(),
            })?;
            messages.push(Message::tool_result(call.id.clone(), output));
        }
        Ok(())
    }
}

/// Приёмник потока модели: копит текст и вызовы, транслирует события наружу.
struct Collector<'a> {
    sink: &'a mut dyn AgentSink,
    accumulator: ToolCallAccumulator,
    text: String,
    reason: FinishReason,
    usage: LlmUsage,
}

impl<'a> Collector<'a> {
    fn new(sink: &'a mut dyn AgentSink) -> Self {
        Self {
            sink,
            accumulator: ToolCallAccumulator::new(),
            text: String::new(),
            reason: FinishReason::Stop,
            usage: LlmUsage::default(),
        }
    }
}

impl LlmSink for Collector<'_> {
    fn on_event(&mut self, event: LlmEvent) -> Result<(), CoreError> {
        match event {
            LlmEvent::TextDelta(delta) => {
                self.text.push_str(&delta);
                self.sink.on_event(AgentEvent::TextDelta(delta))?;
            }
            LlmEvent::ReasoningDelta(delta) => {
                self.sink.on_event(AgentEvent::ReasoningDelta(delta))?;
            }
            LlmEvent::ToolCallDelta {
                index,
                id,
                name,
                args_delta,
            } => {
                self.accumulator
                    .push(index, id.as_deref(), name.as_deref(), &args_delta);
            }
            LlmEvent::Usage(usage) => self.usage = usage,
            LlmEvent::Done { reason, usage } => {
                self.reason = reason;
                self.usage = usage;
            }
        }
        Ok(())
    }
}

// Разбор собранных вызовов вынесен в отдельный шаг, чтобы не держать мутабельную ссылку
// на приёмник в структуре дольше нужного.
impl Collector<'_> {
    /// Забрать собранные вызовы инструментов (порядок по `index`).
    fn take_calls(&mut self) -> Vec<ToolCall> {
        std::mem::take(&mut self.accumulator).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::ToolCall;
    use dsh_llm::MockProvider;
    use dsh_tools::{ReadFile, ToolPolicy};

    fn tool_call(id: &str, name: &str, raw: &str) -> ToolCall {
        ToolCall::from_raw(id, name, raw).expect("валидный JSON аргументов")
    }

    fn tool_step(call: ToolCall) -> Vec<LlmEvent> {
        let raw = call.raw_arguments.clone();
        let split = raw.len() / 2;
        vec![
            LlmEvent::ToolCallDelta {
                index: 0,
                id: Some(call.id.clone()),
                name: Some(call.name.clone()),
                args_delta: raw[..split].to_owned(),
            },
            LlmEvent::ToolCallDelta {
                index: 0,
                id: None,
                name: None,
                args_delta: raw[split..].to_owned(),
            },
            LlmEvent::Done {
                reason: FinishReason::ToolCalls,
                usage: LlmUsage::new(10, 5, 15),
            },
        ]
    }

    fn text_step(text: &str) -> Vec<LlmEvent> {
        vec![
            LlmEvent::TextDelta(text.to_owned()),
            LlmEvent::Done {
                reason: FinishReason::Stop,
                usage: LlmUsage::new(20, 8, 28),
            },
        ]
    }

    /// Текст результата инструмента из сообщения роли `Tool`.
    fn tool_output_text(message: &Message) -> String {
        message
            .content
            .iter()
            .filter_map(|part| match part {
                dsh_core::ContentPart::ToolResult { output, .. } => Some(output.content.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("")
    }

    fn agent(provider: MockProvider, tools: ToolRegistry, cwd: PathBuf) -> Agent {
        Agent::new(
            Arc::new(provider),
            Arc::new(tools),
            cwd,
            AgentConfig::new("test-model"),
        )
    }

    #[tokio::test]
    async fn text_only_turn_finishes_in_one_step() {
        let provider = MockProvider::new(vec![text_step("привет")]);
        let agent = agent(provider, ToolRegistry::new(), PathBuf::from("."));
        let mut messages = vec![Message::user("привет")];
        let mut events: Vec<AgentEvent> = Vec::new();

        let outcome = agent.run(&mut messages, &mut events).await.expect("ход");

        assert_eq!(outcome.reason, FinishReason::Stop);
        assert_eq!(outcome.steps, 1);
        assert_eq!(outcome.usage, LlmUsage::new(20, 8, 28));
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[1].text(), "привет");
        assert!(matches!(
            events.last(),
            Some(AgentEvent::TurnFinished {
                reason: FinishReason::Stop,
                ..
            })
        ));
    }

    #[tokio::test]
    async fn executes_tool_and_continues_with_second_step() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("a.txt"), "содержимое\n").expect("файл");

        let call = tool_call("call_1", "read_file", r#"{"path":"a.txt"}"#);
        let provider = MockProvider::new(vec![tool_step(call), text_step("готово")]);

        let policy = Arc::new(ToolPolicy::new(dir.path()).expect("политика"));
        let mut registry = ToolRegistry::new();
        registry.register(Arc::new(ReadFile::new(policy)));

        let agent = agent(provider, registry, dir.path().to_path_buf());
        let mut messages = vec![Message::user("прочитай файл")];
        let mut events: Vec<AgentEvent> = Vec::new();

        let outcome = agent.run(&mut messages, &mut events).await.expect("ход");

        assert_eq!(outcome.steps, 2);
        assert_eq!(outcome.usage, LlmUsage::new(30, 13, 43));
        // user, assistant(tool_calls), tool_result, assistant(final)
        assert_eq!(messages.len(), 4);
        assert_eq!(messages[1].tool_calls.len(), 1);
        assert_eq!(messages[2].role, dsh_core::Role::Tool);
        assert!(
            tool_output_text(&messages[2]).contains("содержимое"),
            "{:?}",
            messages[2].content
        );
        assert_eq!(messages[3].text(), "готово");
        assert!(events.iter().any(|event| matches!(
            event,
            AgentEvent::ToolCallStarted { name, .. } if name == "read_file"
        )));
    }

    #[tokio::test]
    async fn unknown_tool_is_reported_and_loop_continues() {
        let call = tool_call("call_1", "nope", "{}");
        let provider = MockProvider::new(vec![tool_step(call), text_step("ладно")]);
        let agent = agent(provider, ToolRegistry::new(), PathBuf::from("."));
        let mut messages = vec![Message::user("сделай")];
        let mut events: Vec<AgentEvent> = Vec::new();

        let outcome = agent.run(&mut messages, &mut events).await.expect("ход");

        assert_eq!(outcome.steps, 2);
        assert_eq!(messages.len(), 4);
        assert_eq!(messages[3].text(), "ладно");
        let tool_output = tool_output_text(&messages[2]);
        assert!(tool_output.contains("ошибка инструмента"), "{tool_output}");
    }

    #[tokio::test]
    async fn denied_tool_returns_policy_error_and_turn_continues() {
        use dsh_policy::{Policy, Rule};

        let dir = tempfile::tempdir().expect("tempdir");
        let policy = Arc::new(Policy {
            rules: vec![
                Rule::deny_tool("write_file", "только чтение"),
                Rule::allow_tool("read_file"),
                Rule::allow_tool("list_dir"),
            ],
            default: dsh_policy::Effect::Deny {
                reason: "не в наборе роли".to_owned(),
            },
        });

        let call = tool_call("call_1", "write_file", r#"{"path":"a.txt","content":"x"}"#);
        let provider = MockProvider::new(vec![tool_step(call), text_step("не могу")]);
        let tools = dsh_tools::ToolRegistry::new();
        let agent = Agent::new(
            Arc::new(provider),
            Arc::new(tools),
            dir.path().to_path_buf(),
            AgentConfig::new("m"),
        )
        .with_policy(policy);

        let mut messages = vec![Message::user("запиши файл")];
        let mut events: Vec<AgentEvent> = Vec::new();
        let outcome = agent.run(&mut messages, &mut events).await.expect("ход");

        assert_eq!(outcome.steps, 2, "ход продолжается после отказа политики");
        assert_eq!(messages[3].text(), "не могу");
        let denied = messages.iter().find_map(|message| {
            message.content.iter().find_map(|part| match part {
                dsh_core::ContentPart::ToolResult { output, .. } if output.is_error => {
                    Some(output.content.clone())
                }
                _ => None,
            })
        });
        assert!(
            denied
                .as_deref()
                .unwrap_or_default()
                .contains("policy_denied"),
            "{denied:?}"
        );
        assert!(
            !dir.path().join("a.txt").exists(),
            "файл не должен создаваться"
        );
    }

    #[tokio::test]
    async fn policy_filters_tool_specs_for_model() {
        use dsh_policy::{Effect, Policy, Rule};

        let dir = tempfile::tempdir().expect("tempdir");
        let policy = Arc::new(Policy {
            rules: vec![Rule::allow_tool("read_file")],
            default: Effect::Deny {
                reason: "нет".to_owned(),
            },
        });
        let provider = MockProvider::new(vec![text_step("ок")]);
        let agent = Agent::new(
            Arc::new(provider),
            Arc::new(dsh_tools::ToolRegistry::new()),
            dir.path().to_path_buf(),
            AgentConfig::new("m"),
        )
        .with_policy(policy);
        let mut messages = vec![Message::user("x")];
        let mut events: Vec<AgentEvent> = Vec::new();
        agent.run(&mut messages, &mut events).await.expect("ход");
        // Реестр пуст, но проверяем, что политика не мешает завершению хода.
        assert!(
            events
                .iter()
                .any(|event| matches!(event, AgentEvent::TurnFinished { .. }))
        );
    }

    #[tokio::test]
    async fn max_steps_is_enforced() {
        let call = tool_call("call_1", "nope", "{}");
        let provider = MockProvider::new(vec![tool_step(call.clone()), tool_step(call)]);
        let agent = Agent::new(
            Arc::new(provider),
            Arc::new(ToolRegistry::new()),
            PathBuf::from("."),
            AgentConfig::new("test-model").with_max_steps(2),
        );
        let mut messages = vec![Message::user("цикл")];
        let mut events: Vec<AgentEvent> = Vec::new();

        let error = agent
            .run(&mut messages, &mut events)
            .await
            .expect_err("лимит шагов");
        assert!(matches!(error, CoreError::MaxSteps(2)));
    }

    #[tokio::test]
    async fn sink_error_aborts_turn() {
        struct FailingSink;
        impl AgentSink for FailingSink {
            fn on_event(&mut self, _event: AgentEvent) -> Result<(), CoreError> {
                Err(CoreError::Cancelled)
            }
        }

        let provider = MockProvider::new(vec![text_step("x")]);
        let agent = agent(provider, ToolRegistry::new(), PathBuf::from("."));
        let mut messages = vec![Message::user("x")];
        let mut sink = FailingSink;

        let error = agent
            .run(&mut messages, &mut sink)
            .await
            .expect_err("приёмник отменил ход");
        assert!(matches!(error, CoreError::Cancelled));
    }
}
