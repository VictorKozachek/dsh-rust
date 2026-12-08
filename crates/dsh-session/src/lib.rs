//! # dsh-session — журнал сессии dsh-rust
//!
//! Append-only журнал сессии в сегментах, потоковое чтение с курсором, проекция состояния
//! с чекпоинтами и хранилище крупных артефактов (ADR-0006).
//!
//! Главное свойство: **потребление памяти не зависит от длины истории** — читатель идёт по
//! ограниченным сегментам и отдаёт события потоком, а проекция восстанавливается из последнего
//! чекпоинта плюс хвоста журнала.
//!
//! ## Пример
//!
//! ```no_run
//! use dsh_core::{Message, SessionEvent};
//! use dsh_session::{SessionReader, SessionWriter};
//!
//! # async fn demo() -> Result<(), Box<dyn std::error::Error>> {
//! let mut writer = SessionWriter::open("/tmp/s1", "s1", "deepseek-chat").await?;
//! writer.append(SessionEvent::UserMessage {
//!     turn_id: "t1".to_owned(),
//!     message: Message::user("привет"),
//! }).await?;
//! writer.close().await?;
//!
//! let reader = SessionReader::open("/tmp/s1").await?;
//! assert_eq!(reader.last_seq(), 1);
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod artifacts;
pub mod error;
pub mod layout;
pub mod projection;
pub mod reader;
pub mod repair;
pub mod writer;

pub use artifacts::{ArtifactRef, ArtifactStore, PREVIEW_BYTES};
pub use error::SessionError;
pub use layout::{FORMAT_VERSION, JournalIndex, SegmentInfo, SessionMeta, SessionPaths};
pub use projection::{Projection, ProjectionStore, rebuild};
pub use reader::SessionReader;
pub use repair::{RepairReport, repair_session};
pub use writer::{
    DEFAULT_FSYNC_EVERY, DEFAULT_MAX_EVENT_BYTES, DEFAULT_MAX_SEGMENT_BYTES,
    DEFAULT_MAX_SEGMENT_EVENTS, SessionWriter,
};
