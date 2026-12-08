//! # dsh-agent — агентский цикл dsh-rust
//!
//! Один ход — последовательность шагов: запрос к модели, исполнение вызванных инструментов,
//! следующий запрос. Цикл не знает про транспорт и журнал: он принимает провайдера, реестр
//! инструментов и приёмник событий (ADR-0001 §2–3).
//!
//! ## Пример
//!
//! ```no_run
//! use std::sync::Arc;
//! use dsh_agent::{Agent, AgentConfig, AgentEvent};
//! use dsh_llm::MockProvider;
//! use dsh_tools::ToolRegistry;
//!
//! # async fn demo() {
//! let provider = Arc::new(MockProvider::new(vec![]));
//! let agent = Agent::new(provider, Arc::new(ToolRegistry::new()), ".", AgentConfig::new("m"));
//! let mut messages = Vec::new();
//! let mut events: Vec<AgentEvent> = Vec::new();
//! let _ = agent.run(&mut messages, &mut events).await;
//! # }
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod agent;

pub use agent::{Agent, AgentConfig, AgentEvent, AgentSink, DEFAULT_MAX_STEPS, TurnOutcome};
