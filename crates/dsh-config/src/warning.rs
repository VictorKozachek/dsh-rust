//! Предупреждения загрузки конфигурации: подозрительно, но не смертельно.
//!
//! В отличие от [`crate::ConfigError`], предупреждение не прерывает загрузку: конфигурация
//! применяется, а CLI печатает предупреждение в stderr (ADR-0001, п. 6 — секреты и их хранение).

use std::fmt;
use std::path::PathBuf;

/// Предупреждение, обнаруженное при загрузке конфигурации.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigWarning {
    /// Файл конфигурации содержит ключ, но доступен кому-то кроме владельца (права шире `0600`).
    FilePermissions {
        /// Путь к файлу конфигурации.
        path: PathBuf,
        /// Фактические права доступа (маска `0o777`).
        mode: u32,
    },
}

impl fmt::Display for ConfigWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FilePermissions { path, mode } => {
                let path = path.display();
                write!(
                    f,
                    "файл {path} содержит ключ, а его права {mode:04o} шире 0600 — выполните `chmod 600 {path}`"
                )
            }
        }
    }
}
