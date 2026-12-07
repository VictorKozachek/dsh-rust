//! Типизированные ошибки конфигурации.
//!
//! Публичные функции `dsh-config` возвращают [`ConfigError`]; `anyhow` в библиотеке не используется
//! (ADR-0001, п. 6). Сообщения содержат путь к файлу и, для TOML, номер строки — чтобы ошибку можно
//! было исправить, не догадываясь о её причине.

use std::path::PathBuf;

use thiserror::Error;

/// Ошибка загрузки или валидации конфигурации.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// Файл конфигурации указан явно (`--config` или `$DSH_RUST_CONFIG`), но не существует.
    #[error("файл конфигурации не найден: {0}")]
    FileNotFound(PathBuf),

    /// Файл конфигурации существует, но не читается (права, кодировка, I/O).
    #[error("не удалось прочитать файл конфигурации {path}: {source}")]
    Io {
        /// Путь к файлу конфигурации.
        path: PathBuf,
        /// Причина на уровне файловой системы.
        #[source]
        source: std::io::Error,
    },

    /// Файл конфигурации содержит невалидный TOML.
    #[error("некорректный TOML в {path}, строка {line}: {message}")]
    Parse {
        /// Путь к файлу конфигурации.
        path: PathBuf,
        /// Номер строки с ошибкой (нумерация с единицы).
        line: usize,
        /// Сообщение разборщика без сниппета.
        message: String,
    },

    /// `llm.base_url` не является http(s)-URL.
    #[error("некорректный llm.base_url: ожидается http(s)-URL, получено `{0}`")]
    InvalidBaseUrl(String),

    /// `model.name` пуст: модель не выбрана.
    #[error("model.name не может быть пустым: укажите модель (`--config`/`$DSH_RUST_MODEL`)")]
    EmptyModel,

    /// `tools.max_output_bytes` равен нулю: любой вывод инструмента был бы обрезан в пустоту.
    #[error("tools.max_output_bytes должен быть больше нуля")]
    ZeroMaxOutputBytes,
}
