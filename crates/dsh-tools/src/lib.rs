//! # dsh-tools — инструменты dsh-rust
//!
//! Встроенные инструменты работают только внутри корня воркспейса: путь разрешается
//! [`ToolPolicy`], выход за корень (включая символические ссылки) запрещён, вывод ограничен
//! по размеру. Инструменты регистрируются в [`ToolRegistry`], который отдаёт модели их схемы.
//!
//! ## Пример
//!
//! ```no_run
//! use std::sync::Arc;
//! use dsh_tools::{ToolPolicy, ToolRegistry, ReadFile};
//!
//! let policy = Arc::new(ToolPolicy::new(".").expect("политика"));
//! let mut registry = ToolRegistry::new();
//! registry.register(Arc::new(ReadFile::new(policy)));
//! assert_eq!(registry.names(), vec!["read_file"]);
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod fs;
pub mod memory;
pub mod policy;
pub mod registry;

pub use fs::{ListDir, ReadFile, WriteFile};
pub use memory::{MemorySearch, MemoryWrite};
pub use policy::ToolPolicy;
pub use registry::ToolRegistry;
