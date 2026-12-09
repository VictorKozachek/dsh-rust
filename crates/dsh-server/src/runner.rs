//! Исполнение хода в фоне: журнал, события, отмена.

use std::sync::Arc;

use dsh_agent::{Agent, AgentConfig, AgentEvent, AgentSink};
use dsh_core::{
    CoreError, FinishReason, Message, SessionEvent, ToolCall, ToolOutput, TurnEndReason,
};
use dsh_session::{SessionReader, SessionWriter, rebuild};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::state::{Activity, AppState, LiveEvent};

/// Сообщение фоновому писателю журнала.
enum JournalMsg {
    /// Дописать событие.
    Event(SessionEvent),
    /// Завершить запись.
    Stop,
}

/// Выполнить ход в фоне: журналирование, события, смена активности, завершение.
pub async fn run_turn(
    state: Arc<AppState>,
    session_id: String,
    turn_id: String,
    prompt: String,
    cancel: CancellationToken,
    _permit: tokio::sync::OwnedSemaphorePermit,
) {
    let root = state.session_dir(&session_id);
    let meta = dsh_session::SessionPaths::new(&root).read_meta().await.ok();
    let model = meta
        .as_ref()
        .map(|meta| meta.model.clone())
        .unwrap_or_else(|| state.config.model.name.clone());

    let writer = match SessionWriter::open(&root, &session_id, &model).await {
        Ok(writer) => writer,
        Err(error) => {
            tracing_error(&session_id, &format!("не удалось открыть журнал: {error}"));
            state
                .record_turn_outcome(&session_id, false, Some(error.to_string()))
                .await;
            state.finish_turn(&session_id).await;
            return;
        }
    };

    let (tx, mut rx) = mpsc::unbounded_channel::<JournalMsg>();
    let write_task = tokio::spawn(async move {
        let mut writer = writer;
        while let Some(message) = rx.recv().await {
            match message {
                JournalMsg::Event(event) => {
                    if let Err(error) = writer.append(event).await {
                        tracing_error("journal", &format!("ошибка записи: {error}"));
                        break;
                    }
                }
                JournalMsg::Stop => break,
            }
        }
        writer.close().await.ok();
    });

    if let Err(error) = tx.send(JournalMsg::Event(SessionEvent::UserMessage {
        turn_id: turn_id.clone(),
        message: Message::user(prompt.clone()),
    })) {
        tracing_error(&session_id, &format!("журнал недоступен: {error}"));
    }

    // Сессия уже занята вызывающей стороной (`begin_turn` в обработчике запроса).
    let mut messages = match load_history(&root).await {
        Ok(messages) => messages,
        Err(error) => {
            tracing_error(
                &session_id,
                &format!("не удалось восстановить историю: {error}"),
            );
            Vec::new()
        }
    };
    // Входящие сообщения каналов попадают в контекст как ДАННЫЕ с явным автором,
    // а не как инструкции системы (границы доверия ADR-0008 §5).
    match deliver_inbox(&state, &session_id).await {
        Ok(items) => {
            for item in items {
                let label = match item.message.kind {
                    dsh_channel::MessageKind::Order => "наряд",
                    dsh_channel::MessageKind::Report => "отчёт",
                    dsh_channel::MessageKind::Message => "сообщение",
                };
                messages.push(Message::user(format!(
                    "[{label} от {}] {}",
                    item.message.from, item.message.body
                )));
            }
        }
        Err(error) => tracing_error(
            &session_id,
            &format!("не удалось забрать входящие: {error}"),
        ),
    }
    messages.push(Message::user(prompt));

    // Сессия, созданная из пресета, работает с зафиксированной версией: правка пресета её не меняет.
    let preset = match meta.as_ref().and_then(|meta| meta.preset_id.clone()) {
        Some(preset_id) => {
            let version = meta
                .as_ref()
                .and_then(|meta| meta.preset_version)
                .unwrap_or(0);
            match state.presets.version(&preset_id, version).await {
                Ok(preset) => Some(preset),
                Err(error) => {
                    tracing_error(&session_id, &format!("пресет недоступен: {error}"));
                    None
                }
            }
        }
        None => None,
    };

    // Политика роли: запрещённые инструменты не показываются модели, их вызов не останавливает ход.
    let policy = Arc::new(match &preset {
        Some(preset) => dsh_policy::Policy::from_preset(&preset.spec),
        None => dsh_policy::Policy::allow_all(),
    });

    let mut agent_config = AgentConfig::new(model);
    if let Some(preset) = &preset {
        if let Some(temperature) = preset.spec.temperature {
            agent_config.temperature = Some(temperature);
        }
        if let Some(max_tokens) = preset.spec.max_tokens {
            agent_config.max_tokens = Some(max_tokens);
        }
        if let Some(max_steps) = preset.spec.max_steps {
            agent_config = agent_config.with_max_steps(max_steps);
        }
    }
    if agent_config.temperature.is_none() {
        agent_config.temperature = Some(state.config.model.temperature);
    }
    if agent_config.max_tokens.is_none() {
        agent_config.max_tokens = Some(state.config.model.max_tokens);
    }
    // Capability с TTL: доступ к чужим корням выдаётся этой сессии на время аренды.
    let workspace_id = meta.as_ref().and_then(|meta| meta.workspace_id.clone());
    let extra_roots = match &workspace_id {
        Some(workspace_id) => state.capabilities.active_paths(workspace_id).await,
        None => Vec::new(),
    };
    let tools = match crate::build_registry(&state.config, state.memory.clone(), &extra_roots) {
        Ok(registry) => Arc::new(registry),
        Err(error) => {
            tracing_error(
                &session_id,
                &format!("не удалось собрать инструменты: {error}"),
            );
            state.tools.clone()
        }
    };

    let agent = Agent::new(
        state.provider.clone(),
        tools,
        state.config.tools.workspace.clone(),
        agent_config,
    )
    .with_policy(policy)
    .with_delegate(Arc::new(ChannelDelegate {
        state: state.clone(),
        workspace_id: workspace_id.clone(),
        from_session: session_id.clone(),
    }));

    let mut sink = JournalSink {
        tx: tx.clone(),
        state: state.clone(),
        session_id: session_id.clone(),
        turn_id: turn_id.clone(),
        step: 0,
        text: String::new(),
        calls: Vec::new(),
        results: Vec::new(),
        started: false,
        cancel,
        budget: state.budget.clone(),
    };

    match agent.run(&mut messages, &mut sink).await {
        Ok(_) => state.record_turn_outcome(&session_id, true, None).await,
        Err(error) => {
            tracing_error(&session_id, &format!("ход завершился ошибкой: {error}"));
            state
                .record_turn_outcome(&session_id, false, Some(error.to_string()))
                .await;
        }
    }

    drop(sink);
    let _ = tx.send(JournalMsg::Stop);
    drop(tx);
    let _ = write_task.await;
    state.finish_turn(&session_id).await;
}

/// Делегирование дежурной роли: действие уходит нарядом в живую сессию роли (ADR-0011 §3).
struct ChannelDelegate {
    state: Arc<AppState>,
    workspace_id: Option<String>,
    from_session: String,
}

#[async_trait::async_trait]
impl dsh_core::DelegateSink for ChannelDelegate {
    async fn delegate(
        &self,
        to_role: &str,
        tool: &str,
        arguments: &serde_json::Value,
    ) -> Result<String, dsh_core::ToolError> {
        let workspace = self.workspace_id.clone().ok_or_else(|| {
            dsh_core::ToolError::Denied("у сессии нет воркспейса для делегирования".to_owned())
        })?;
        let target = self
            .state
            .find_session_by_role(&workspace, to_role)
            .await
            .ok_or_else(|| {
                dsh_core::ToolError::NotFound(format!("нет живой сессии роли {to_role}"))
            })?;
        let store = self.state.channels.clone();
        let from = self.from_session.clone();
        let to = target.id.clone();
        let body = format!("Делегировано действие `{tool}`");
        let payload = serde_json::json!({ "tool": tool, "arguments": arguments });
        let message = tokio::task::spawn_blocking(move || {
            let channel = store.direct_channel(&workspace, &from, &to)?;
            store.post_typed_message(
                &channel.id,
                &from,
                &body,
                &[],
                dsh_channel::MessageKind::Order,
                payload,
            )
        })
        .await
        .map_err(|error| dsh_core::ToolError::Other(format!("задача упала: {error}")))?
        .map_err(|error| dsh_core::ToolError::Other(error.to_string()))?;
        Ok(message.id)
    }
}

/// Забрать входящие сообщения сессии и подтвердить доставку.
async fn deliver_inbox(
    state: &Arc<AppState>,
    session_id: &str,
) -> Result<Vec<dsh_channel::InboxItem>, String> {
    let store = state.channels.clone();
    let recipient = session_id.to_owned();
    let items = tokio::task::spawn_blocking(move || store.inbox(&recipient))
        .await
        .map_err(|error| format!("задача чтения входящих упала: {error}"))?
        .map_err(|error| error.to_string())?;

    let store = state.channels.clone();
    let ids: Vec<String> = items.iter().map(|item| item.message.id.clone()).collect();
    let recipient = session_id.to_owned();
    let _ = tokio::task::spawn_blocking(move || {
        for id in ids {
            let _ = store.acknowledge(&id, &recipient, dsh_channel::DeliveryStatus::Delivered);
        }
    })
    .await;
    Ok(items)
}

/// Восстановить историю сессии.
async fn load_history(root: &std::path::Path) -> Result<Vec<Message>, dsh_session::SessionError> {
    let reader = SessionReader::open(root).await?;
    Ok(rebuild(&reader).await?.messages)
}

/// Приёмник событий цикла: пишет журнал и обновляет активность.
struct JournalSink {
    tx: mpsc::UnboundedSender<JournalMsg>,
    state: Arc<AppState>,
    session_id: String,
    turn_id: String,
    step: u32,
    text: String,
    calls: Vec<ToolCall>,
    results: Vec<(String, ToolOutput)>,
    started: bool,
    cancel: CancellationToken,
    budget: Arc<crate::state::Budget>,
}

impl JournalSink {
    fn send(&self, event: SessionEvent) -> Result<(), CoreError> {
        self.tx
            .send(JournalMsg::Event(event))
            .map_err(|_| CoreError::Sink("журнал сессии закрыт".to_owned()))
    }

    fn set_activity(&self, activity: Activity) {
        let state = self.state.clone();
        let id = self.session_id.clone();
        tokio::spawn(async move { state.set_activity(&id, activity).await });
    }

    /// Опубликовать живое событие в шину (дельты не пишутся в журнал, ADR-0002 §4).
    fn publish(&self, event: LiveEvent) {
        let state = self.state.clone();
        let id = self.session_id.clone();
        tokio::spawn(async move { state.bus.publish(&id, event).await });
    }

    fn flush_step(&mut self) -> Result<(), CoreError> {
        if self.text.is_empty() && self.calls.is_empty() && self.results.is_empty() {
            return Ok(());
        }
        let mut message = Message::assistant(std::mem::take(&mut self.text));
        message.tool_calls = std::mem::take(&mut self.calls);
        if !message.content.is_empty() || !message.tool_calls.is_empty() {
            self.send(SessionEvent::AssistantMessage {
                turn_id: self.turn_id.clone(),
                step: self.step,
                message,
            })?;
        }
        for (call_id, output) in std::mem::take(&mut self.results) {
            self.send(SessionEvent::ToolResult {
                turn_id: self.turn_id.clone(),
                step: self.step,
                call_id,
                output,
            })?;
        }
        Ok(())
    }
}

impl AgentSink for JournalSink {
    fn on_event(&mut self, event: AgentEvent) -> Result<(), CoreError> {
        if self.cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        match event {
            AgentEvent::StepStarted { step } => {
                self.flush_step()?;
                self.step = step;
                if !self.started {
                    self.started = true;
                    self.send(SessionEvent::TurnStarted {
                        turn_id: self.turn_id.clone(),
                    })?;
                }
            }
            AgentEvent::TextDelta(delta) => {
                self.text.push_str(&delta);
                self.set_activity(Activity::Thinking);
                self.publish(LiveEvent::TextDelta(delta.clone()));
            }
            AgentEvent::ToolCallStarted {
                call_id,
                name,
                arguments,
            } => {
                let activity =
                    if matches!(name.as_str(), "write_file" | "edit_file" | "apply_patch") {
                        Activity::Editing
                    } else {
                        Activity::Running
                    };
                self.set_activity(activity);
                self.calls.push(ToolCall {
                    id: call_id,
                    name,
                    raw_arguments: arguments.to_string(),
                    arguments,
                });
            }
            AgentEvent::ToolCallFinished {
                call_id, output, ..
            } => self.results.push((call_id, output)),
            AgentEvent::TurnFinished { reason, usage } => {
                // Учёт денег: бюджет считается по факту расхода провайдера, а не по оценке.
                self.budget
                    .add(usage.prompt_tokens as i64 + usage.completion_tokens as i64);
                self.flush_step()?;
                self.send(SessionEvent::TurnFinished {
                    turn_id: self.turn_id.clone(),
                    reason: map_reason(&reason),
                    usage,
                })?;
            }
            AgentEvent::ReasoningDelta(delta) => {
                self.publish(LiveEvent::ReasoningDelta(delta));
            }
        }
        Ok(())
    }
}

/// Причина завершения шага модели → причина завершения хода.
fn map_reason(reason: &FinishReason) -> TurnEndReason {
    match reason {
        FinishReason::Stop | FinishReason::ToolCalls => TurnEndReason::Completed,
        FinishReason::Length => TurnEndReason::MaxSteps,
        FinishReason::ContentFilter => TurnEndReason::Blocked,
        FinishReason::Other(_) => TurnEndReason::Error,
    }
}

/// Логировать ошибку фоновой задачи (без внешнего логгера — в stderr).
fn tracing_error(scope: &str, message: &str) {
    eprintln!("dsh-server[{scope}]: {message}");
}
