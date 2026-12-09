//! # dsh-core — домен dsh-rust
//!
//! Ядро без I/O: сообщения, инструменты, события и контракты провайдера LLM.
//! Крейт не зависит от `tokio`, `reqwest` и `clap` — провайдеры, хранилища и CLI
//! подключаются через трейты (см. `docs/adr/0001-architecture.md`).
//!
//! ## Состав
//!
//! - [`message`] — [`Role`], [`ContentPart`], [`Message`];
//! - [`tool`] — [`ToolCall`], [`ToolSpec`], [`ToolOutput`], [`ToolContext`], [`ToolError`],
//!   трейт [`Tool`];
//! - [`llm`] — [`LlmRequest`], [`LlmEvent`], [`LlmUsage`], [`FinishReason`], трейты
//!   [`LlmProvider`]/[`LlmSink`];
//! - [`event`] — [`SessionEvent`] и [`SessionEventEnvelope`] (журнал сессии),
//!   [`TurnEndReason`], [`AgentEvent`] (поток для потребителей);
//! - [`error`] — [`CoreError`].
//!
//! Единственная не-доменная зависимость — [`CancellationToken`] из `tokio-util` (feature `rt`):
//! единый примитив отмены для цикла агента и инструментов (ADR-0001, п. 5).
//! Runtime ядро не запускает.
//!
//! ## Пример
//!
//! ```
//! use dsh_core::prelude::*;
//!
//! let call = ToolCall::new("call_1", "read_file", serde_json::json!({ "path": "README.md" }));
//! assert_eq!(call.raw_arguments, r#"{"path":"README.md"}"#);
//!
//! let msg = Message::assistant_tool_calls(vec![call]);
//! assert_eq!(msg.role, Role::Assistant);
//! assert_eq!(msg.tool_calls.len(), 1);
//!
//! let envelope = SessionEventEnvelope::new(
//!     0,
//!     "2026-12-07T19:15:00Z",
//!     SessionEvent::TurnStarted {
//!         turn_id: "t-1".to_owned(),
//!     },
//! );
//! assert_eq!(envelope.next_seq(), 1);
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod error;
pub mod event;
pub mod llm;
pub mod message;
pub mod tool;

pub use error::CoreError;
pub use event::{AgentEvent, SessionEvent, SessionEventEnvelope, TurnEndReason};
pub use llm::{FinishReason, LlmEvent, LlmProvider, LlmRequest, LlmSink, LlmUsage};
pub use message::{ContentPart, Message, Role};
pub use tool::{DelegateSink, Tool, ToolCall, ToolContext, ToolError, ToolOutput, ToolSpec};

/// Токен отмены операции — сквозной примитив отмены (ADR-0001, п. 5).
///
/// Переэкспорт `tokio_util::sync::CancellationToken`: ядро не запускает runtime,
/// но цикл агента и инструменты должны разделять один тип отмены.
pub use tokio_util::sync::CancellationToken;

/// Часто используемые типы домена: `use dsh_core::prelude::*;`.
pub mod prelude {
    pub use crate::CancellationToken;
    pub use crate::error::CoreError;
    pub use crate::event::{AgentEvent, SessionEvent, SessionEventEnvelope, TurnEndReason};
    pub use crate::llm::{FinishReason, LlmEvent, LlmProvider, LlmRequest, LlmSink, LlmUsage};
    pub use crate::message::{ContentPart, Message, Role};
    pub use crate::tool::{Tool, ToolCall, ToolContext, ToolError, ToolOutput, ToolSpec};
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;

    use crate::prelude::*;

    /// Заглушка провайдера: проверяет, что трейт пригоден для `dyn`.
    struct EchoProvider;

    #[async_trait]
    impl LlmProvider for EchoProvider {
        async fn stream(
            &self,
            _req: LlmRequest,
            sink: &mut dyn LlmSink,
        ) -> Result<LlmUsage, CoreError> {
            let usage = LlmUsage::new(1, 1, 2);
            sink.on_event(LlmEvent::TextDelta("эхо".into()))?;
            sink.on_event(LlmEvent::Done {
                reason: FinishReason::Stop,
                usage,
            })?;
            Ok(usage)
        }
    }

    /// Заглушка инструмента: проверяет, что `Tool` пригоден для `dyn`.
    struct EchoTool;

    #[async_trait]
    impl Tool for EchoTool {
        fn spec(&self) -> ToolSpec {
            ToolSpec::new("echo", "Возвращает аргументы как есть")
        }

        async fn call(
            &self,
            args: serde_json::Value,
            cx: &ToolContext,
        ) -> Result<ToolOutput, ToolError> {
            if cx.is_cancelled() {
                return Err(ToolError::Cancelled(cx.call_id.clone()));
            }
            Ok(ToolOutput::text(args.to_string()))
        }
    }

    // Компиляционный тест: трейт провайдера пригоден для хранения за `dyn`.
    #[test]
    fn llm_provider_is_object_safe() {
        let providers: Vec<Box<dyn LlmProvider>> = vec![Box::new(EchoProvider)];
        assert_eq!(providers.len(), 1);
    }

    // Компиляционный тест: трейт инструмента пригоден для хранения за `dyn`
    // и вызывается с контекстом вызова.
    #[test]
    fn tool_is_object_safe() {
        let tools: Vec<Box<dyn Tool>> = vec![Box::new(EchoTool)];
        assert_eq!(tools[0].spec().name, "echo");

        let cx = ToolContext::new("call_7", "/tmp");
        assert_eq!(cx.call_id, "call_7");
        assert!(!cx.is_cancelled());
    }

    #[test]
    fn tool_error_converts_into_core_error() {
        let err: CoreError = ToolError::NotFound("README.md".into()).into();
        assert!(matches!(err, CoreError::Tool(ToolError::NotFound(_))));
        assert_eq!(err.to_string(), "ошибка инструмента: не найдено: README.md");
    }

    #[test]
    fn vec_is_llm_sink() {
        let mut events: Vec<LlmEvent> = Vec::new();
        let done = LlmEvent::Done {
            reason: FinishReason::Stop,
            usage: LlmUsage::new(1, 2, 3),
        };
        let sink: &mut dyn LlmSink = &mut events;
        sink.on_event(done.clone())
            .expect("Vec<LlmEvent> принимает события");
        assert_eq!(events, vec![done]);
    }

    #[test]
    fn cancellation_token_is_re_exported() {
        let token = CancellationToken::new();
        let child = token.child_token();
        assert!(!child.is_cancelled());
        token.cancel();
        assert!(
            child.is_cancelled(),
            "отмена родителя видна дочернему токену"
        );
    }
}
