//! # dsh-core — домен dsh-rust
//!
//! Ядро без I/O: сообщения, инструменты, события и контракты провайдера LLM.
//! Крейт не зависит от `tokio`, `reqwest` и `clap` — провайдеры, хранилища и CLI
//! подключаются через трейты (см. `docs/adr/0001-architecture.md`).
//!
//! ## Состав
//!
//! - [`message`] — [`Role`], [`ContentPart`], [`Message`];
//! - [`tool`] — [`ToolCall`], [`ToolSpec`], [`ToolOutput`], трейт [`Tool`];
//! - [`llm`] — [`LlmRequest`], [`LlmEvent`], [`LlmUsage`], [`FinishReason`], трейты
//!   [`LlmProvider`]/[`LlmSink`];
//! - [`event`] — [`SessionEvent`] (журнал сессии) и [`AgentEvent`] (поток для потребителей);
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
//! let msg = Message::assistant_tool_calls(vec![ToolCall {
//!     id: "call_1".into(),
//!     name: "read_file".into(),
//!     arguments: serde_json::json!({ "path": "README.md" }),
//! }]);
//! assert_eq!(msg.role, Role::Assistant);
//! assert_eq!(msg.tool_calls.len(), 1);
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod error;
pub mod event;
pub mod llm;
pub mod message;
pub mod tool;

pub use error::CoreError;
pub use event::{AgentEvent, SessionEvent};
pub use llm::{FinishReason, LlmEvent, LlmProvider, LlmRequest, LlmSink, LlmUsage};
pub use message::{ContentPart, Message, Role};
pub use tool::{Tool, ToolCall, ToolOutput, ToolSpec};

/// Токен отмены операции — сквозной примитив отмены (ADR-0001, п. 5).
///
/// Переэкспорт `tokio_util::sync::CancellationToken`: ядро не запускает runtime,
/// но цикл агента и инструменты должны разделять один тип отмены.
pub use tokio_util::sync::CancellationToken;

/// Часто используемые типы домена: `use dsh_core::prelude::*;`.
pub mod prelude {
    pub use crate::CancellationToken;
    pub use crate::error::CoreError;
    pub use crate::event::{AgentEvent, SessionEvent};
    pub use crate::llm::{FinishReason, LlmEvent, LlmProvider, LlmRequest, LlmSink, LlmUsage};
    pub use crate::message::{ContentPart, Message, Role};
    pub use crate::tool::{Tool, ToolCall, ToolOutput, ToolSpec};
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
            sink.on_event(LlmEvent::TextDelta("эхо".into()))?;
            sink.on_event(LlmEvent::Done(FinishReason::Stop))?;
            Ok(LlmUsage::new(1, 1, 2))
        }
    }

    /// Заглушка инструмента: проверяет, что `Tool` пригоден для `dyn`.
    struct EchoTool;

    #[async_trait]
    impl Tool for EchoTool {
        fn spec(&self) -> ToolSpec {
            ToolSpec::new("echo", "Возвращает аргументы как есть")
        }

        async fn call(&self, args: serde_json::Value) -> Result<ToolOutput, CoreError> {
            Ok(ToolOutput::text(args.to_string()))
        }
    }

    // Компиляционный тест: трейт провайдера пригоден для хранения за `dyn`.
    #[test]
    fn llm_provider_is_object_safe() {
        let providers: Vec<Box<dyn LlmProvider>> = vec![Box::new(EchoProvider)];
        assert_eq!(providers.len(), 1);
    }

    // Компиляционный тест: трейт инструмента пригоден для хранения за `dyn`.
    #[test]
    fn tool_is_object_safe() {
        let tools: Vec<Box<dyn Tool>> = vec![Box::new(EchoTool)];
        assert_eq!(tools[0].spec().name, "echo");
    }

    #[test]
    fn vec_is_llm_sink() {
        let mut events: Vec<LlmEvent> = Vec::new();
        let sink: &mut dyn LlmSink = &mut events;
        sink.on_event(LlmEvent::Done(FinishReason::Stop))
            .expect("Vec<LlmEvent> принимает события");
        assert_eq!(events, vec![LlmEvent::Done(FinishReason::Stop)]);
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
