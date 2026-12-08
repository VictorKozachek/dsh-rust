//! # dsh-memory — память dsh-rust
//!
//! Записи с провенансом, FTS5-поиск, верификация и инвалидация (ADR-0003).
//! Отличие от референса: `verified_by` хранится в схеме (аудит верификации возможен),
//! дедупликация по хешу в пределах пространства имён, `stale` — статус, а не отдельный архив.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod model;
pub mod store;

pub use model::{
    EntryClass, EntryKind, EntrySource, EntryStatus, MemoryEntry, MemoryError, NewEntry, SearchHit,
    SearchQuery,
};
pub use store::{MemoryStats, MemoryStore};
