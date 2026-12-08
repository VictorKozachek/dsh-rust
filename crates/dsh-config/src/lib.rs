//! # dsh-config — конфигурация dsh-rust
//!
//! Крейт собирает конфигурацию сервиса из трёх источников: значения по умолчанию, файл TOML
//! и переменные окружения. Приоритет — от первого к последнему (см. [`load`]).
//!
//! Основные свойства:
//!
//! * **Секреты не утекают.** Ключ API живёт в [`Secret`]: `Debug`, `Display` и `Serialize` печатают
//!   маску, поэтому `dsh config show --json` безопасен по построению, а не по договорённости.
//! * **Пути абсолютны.** Относительный путь из конфигурации или env достраивается до текущего каталога,
//!   иначе поведение зависело бы от `cwd` вызывающего.
//! * **Окружение инжектируется, а не читается.** Функции принимают [`EnvVars`], поэтому тесты
//!   не зависят от переменных процесса и не конфликтуют между собой.
//! * **Ошибки типизированы.** [`ConfigError`] содержит путь и, для TOML, номер строки.
//!
//! ## Пример
//!
//! ```
//! use dsh_config::{load, LoadOptions};
//!
//! let options = LoadOptions::from_process(None);
//! let loaded = load(&options).expect("конфигурация загружается");
//! assert!(loaded.config.paths.data_dir.is_absolute());
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod config;
mod error;
mod load;
mod paths;
mod secret;
mod warning;

pub use config::{
    Config, DEFAULT_BASE_URL, DEFAULT_MAX_OUTPUT_BYTES, DEFAULT_MODEL, DEFAULT_TIMEOUT_SECS,
    LlmConfig, ModelConfig, PathsConfig, ToolsConfig,
};
pub use error::ConfigError;
pub use load::{
    ENV_API_KEY, ENV_BASE_URL, ENV_CONFIG, ENV_HOME, ENV_MODEL, ENV_WORKSPACE, EnvVars,
    LoadOptions, LoadedConfig, load,
};
pub use secret::Secret;
pub use warning::ConfigWarning;
