//! Связь агентского цикла с журналом сессии.
//!
//! Приёмник событий цикла синхронный, а запись в журнал — асинхронная. Поэтому события уходят
//! в канал, а отдельная задача дописывает их в журнал по мере поступления: порядок сохраняется,
//! запись идёт параллельно с ходом, а не в конце.

use dsh_agent::{AgentEvent, AgentSink};
use dsh_core::{
    CoreError, FinishReason, Message, SessionEvent, ToolCall, ToolOutput, TurnEndReason,
};
use dsh_session::{SessionError, SessionWriter};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// Сообщение фоновому писателю журнала.
enum JournalMsg {
    /// Дописать событие.
    Event(SessionEvent),
    /// Завершить запись (после всех событий, отправленных раньше).
    Stop,
}

/// Фоновый писатель журнала и приёмник событий для цикла.
pub struct Journal {
    tx: mpsc::UnboundedSender<JournalMsg>,
    handle: JoinHandle<Result<SessionWriter, SessionError>>,
}

impl Journal {
    /// Запустить фоновую запись поверх открытого писателя.
    #[must_use]
    pub fn start(mut writer: SessionWriter) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<JournalMsg>();
        let handle = tokio::spawn(async move {
            while let Some(message) = rx.recv().await {
                match message {
                    JournalMsg::Event(event) => {
                        writer.append(event).await?;
                    }
                    JournalMsg::Stop => break,
                }
            }
            Ok(writer)
        });
        Self { tx, handle }
    }

    /// Дописать событие в журнал (например, создание сессии или сообщение пользователя).
    ///
    /// # Errors
    ///
    /// [`CoreError::Sink`], если фоновая задача записи уже завершилась.
    pub fn append(&self, event: SessionEvent) -> Result<(), CoreError> {
        self.tx
            .send(JournalMsg::Event(event))
            .map_err(|_| CoreError::Sink("журнал сессии уже закрыт".to_owned()))
    }

    /// Приёмник событий цикла, который переводит их в события журнала.
    #[must_use]
    pub fn sink(&self, turn_id: impl Into<String>) -> JournalSink {
        JournalSink {
            tx: self.tx.clone(),
            turn_id: turn_id.into(),
            step: 0,
            text: String::new(),
            calls: Vec::new(),
            results: Vec::new(),
            started: false,
        }
    }

    /// Завершить запись и вернуть писатель (для `flush`/`close`).
    ///
    /// # Errors
    ///
    /// Ошибка записи журнала или паника фоновой задачи.
    pub async fn finish(self) -> Result<SessionWriter, CoreError> {
        // Явный стоп, а не закрытие канала: клоны отправителя у приёмников не должны вешать запись.
        let _ = self.tx.send(JournalMsg::Stop);
        drop(self.tx);
        self.handle
            .await
            .map_err(|error| CoreError::Sink(format!("задача записи журнала упала: {error}")))?
            .map_err(|error| CoreError::Sink(format!("ошибка журнала: {error}")))
    }
}

/// Приёмник событий цикла, пишущий структурированные события в журнал.
pub struct JournalSink {
    tx: mpsc::UnboundedSender<JournalMsg>,
    turn_id: String,
    step: u32,
    text: String,
    calls: Vec<ToolCall>,
    results: Vec<(String, ToolOutput)>,
    started: bool,
}

impl JournalSink {
    /// Отправить событие в журнал.
    fn send(&self, event: SessionEvent) -> Result<(), CoreError> {
        self.tx
            .send(JournalMsg::Event(event))
            .map_err(|_| CoreError::Sink("журнал сессии уже закрыт".to_owned()))
    }

    /// Записать накопленный шаг: ответ ассистента с вызовами и результаты инструментов.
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
            AgentEvent::TextDelta(delta) => self.text.push_str(&delta),
            AgentEvent::ToolCallStarted {
                call_id,
                name,
                arguments,
            } => self.calls.push(ToolCall {
                id: call_id,
                name,
                raw_arguments: arguments.to_string(),
                arguments,
            }),
            AgentEvent::ToolCallFinished {
                call_id, output, ..
            } => self.results.push((call_id, output)),
            AgentEvent::TurnFinished { reason, usage } => {
                self.flush_step()?;
                self.send(SessionEvent::TurnFinished {
                    turn_id: self.turn_id.clone(),
                    reason: map_reason(&reason),
                    usage,
                })?;
            }
            AgentEvent::ReasoningDelta(_) => {}
        }
        Ok(())
    }
}

/// Перевести причину завершения шага модели в причину завершения хода.
fn map_reason(reason: &FinishReason) -> TurnEndReason {
    match reason {
        FinishReason::Stop | FinishReason::ToolCalls => TurnEndReason::Completed,
        FinishReason::Length => TurnEndReason::MaxSteps,
        FinishReason::ContentFilter => TurnEndReason::Blocked,
        FinishReason::Other(_) => TurnEndReason::Error,
    }
}

/// Приёмник, транслирующий события двум приёмникам (например, stdout и журналу).
pub struct Tee<A, B> {
    /// Первый приёмник.
    pub first: A,
    /// Второй приёмник.
    pub second: B,
}

impl<A: AgentSink, B: AgentSink> AgentSink for Tee<A, B> {
    fn on_event(&mut self, event: AgentEvent) -> Result<(), CoreError> {
        self.first.on_event(event.clone())?;
        self.second.on_event(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_session::{SessionReader, rebuild};

    async fn journal(dir: &std::path::Path) -> Journal {
        let writer = SessionWriter::open(dir, "s1", "m").await.expect("открытие");
        Journal::start(writer)
    }

    #[tokio::test]
    async fn writes_assistant_message_and_results_in_order() {
        let dir = tempfile::tempdir().expect("tempdir");
        let journal = journal(dir.path()).await;
        journal
            .append(SessionEvent::SessionCreated {
                session_id: "s1".to_owned(),
                model: "m".to_owned(),
                created_at_ms: 1,
            })
            .expect("создание");
        let mut sink = journal.sink("t1");

        sink.on_event(AgentEvent::StepStarted { step: 0 })
            .expect("шаг");
        sink.on_event(AgentEvent::TextDelta("думаю".to_owned()))
            .expect("текст");
        sink.on_event(AgentEvent::ToolCallStarted {
            call_id: "call_1".to_owned(),
            name: "read_file".to_owned(),
            arguments: serde_json::json!({"path": "a.txt"}),
        })
        .expect("вызов");
        sink.on_event(AgentEvent::ToolCallFinished {
            call_id: "call_1".to_owned(),
            name: "read_file".to_owned(),
            output: ToolOutput {
                content: "данные".to_owned(),
                is_error: false,
            },
        })
        .expect("результат");
        sink.on_event(AgentEvent::TurnFinished {
            reason: FinishReason::Stop,
            usage: dsh_core::LlmUsage::new(1, 2, 3),
        })
        .expect("конец");

        let writer = journal.finish().await.expect("завершение");
        writer.close().await.expect("закрытие");

        let reader = SessionReader::open(dir.path()).await.expect("чтение");
        let events = reader.read_range(1, 100).await.expect("события");
        assert_eq!(events.len(), 5, "{events:?}");
        assert!(matches!(events[1].event, SessionEvent::TurnStarted { .. }));
        match &events[2].event {
            SessionEvent::AssistantMessage { message, .. } => {
                assert_eq!(message.text(), "думаю");
                assert_eq!(message.tool_calls.len(), 1);
                assert_eq!(message.tool_calls[0].id, "call_1");
            }
            other => panic!("ожидали AssistantMessage, получили {other:?}"),
        }
        assert!(matches!(events[3].event, SessionEvent::ToolResult { .. }));
        assert!(matches!(
            events[4].event,
            SessionEvent::TurnFinished {
                reason: TurnEndReason::Completed,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn projection_rebuilds_messages_for_resume() {
        let dir = tempfile::tempdir().expect("tempdir");
        let journal = journal(dir.path()).await;
        journal
            .append(SessionEvent::UserMessage {
                turn_id: "t1".to_owned(),
                message: Message::user("привет"),
            })
            .expect("сообщение");
        let mut sink = journal.sink("t1");
        sink.on_event(AgentEvent::StepStarted { step: 0 })
            .expect("шаг");
        sink.on_event(AgentEvent::TextDelta("ответ".to_owned()))
            .expect("текст");
        sink.on_event(AgentEvent::TurnFinished {
            reason: FinishReason::Stop,
            usage: dsh_core::LlmUsage::default(),
        })
        .expect("конец");
        let writer = journal.finish().await.expect("завершение");
        writer.close().await.expect("закрытие");

        let reader = SessionReader::open(dir.path()).await.expect("чтение");
        let projection = rebuild(&reader).await.expect("проекция");
        assert_eq!(projection.messages.len(), 2);
        assert_eq!(projection.messages[0].text(), "привет");
        assert_eq!(projection.messages[1].text(), "ответ");
    }
}
