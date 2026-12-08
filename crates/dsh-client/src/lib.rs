//! # dsh-client — клиент протокола dsh-rust
//!
//! HTTP/REST + SSE поверх API v1 (ADR-0002). Клиент не содержит логики агента: он вызывает
//! API и отдаёт события потоком. Общий для CLI, десктопа и мобильного ядра.
//!
//! ## Пример
//!
//! ```no_run
//! use dsh_client::Client;
//!
//! # async fn demo() -> Result<(), Box<dyn std::error::Error>> {
//! let client = Client::new("http://127.0.0.1:7822", "token")?;
//! let health = client.health().await?;
//! assert_eq!(health.status, "ok");
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod client;
pub mod error;

pub use client::{
    Accepted, CancelResult, Client, Health, ListQuery, MessagePage, ServerInfo, SessionDetail,
    SessionList, SessionSummary, StreamEvent,
};
pub use error::ClientError;
