//! # dsh-llm — провайдеры LLM для dsh-rust
//!
//! Крейт содержит:
//!
//! * [`OpenAiCompatProvider`] — OpenAI-совместимый провайдер (DeepSeek и аналоги) с потоковым
//!   разбором SSE: текстовые дельты, reasoning-дельты, фрагменты вызовов инструментов, расход токенов;
//! * [`MockProvider`] — детерминированный провайдер для тестов, без сети;
//! * [`SseParser`] — инкрементальный парсер Server-Sent Events, устойчивый к разрезанию потока;
//! * [`ToolCallAccumulator`] — сборка вызовов инструментов из фрагментов с сохранением сырых аргументов.
//!
//! ## Пример
//!
//! ```
//! use dsh_llm::{OpenAiCompatConfig, OpenAiCompatProvider};
//!
//! let config = OpenAiCompatConfig::new("https://api.deepseek.com", "ключ", "deepseek-chat");
//! let provider = OpenAiCompatProvider::new(config).expect("провайдер создаётся");
//! assert!(provider.chat_url().ends_with("/chat/completions"));
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod assembler;
pub mod mock;
pub mod provider;
pub mod sse;

pub use assembler::ToolCallAccumulator;
pub use mock::MockProvider;
pub use provider::{DEFAULT_TIMEOUT_SECS, OpenAiCompatConfig, OpenAiCompatProvider};
pub use sse::{SseEvent, SseParser};
