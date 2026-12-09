//! Итоговая конфигурация dsh-rust: типы, значения по умолчанию и валидация.
//!
//! Конфигурация собирается из трёх источников по возрастанию приоритета:
//! значения по умолчанию → файл TOML → переменные окружения (см. [`crate::load`]).
//! Здесь описана только форма данных: никакого I/O и никакого чтения env.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::ConfigError;
use crate::paths;
use crate::secret::Secret;

/// Параметры модели по умолчанию.
pub const DEFAULT_MODEL: &str = "deepseek-chat";

/// Базовый URL OpenAI-совместимого API по умолчанию.
pub const DEFAULT_BASE_URL: &str = "https://api.deepseek.com";

/// Предел размера вывода инструмента по умолчанию (64 КиБ).
pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 64 * 1024;

/// Таймаут запроса к модели по умолчанию, секунды.
pub const DEFAULT_TIMEOUT_SECS: u64 = 120;

/// Значения модели.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelConfig {
    /// Имя модели, например `deepseek-chat`.
    pub name: String,
    /// Температура сэмплирования.
    pub temperature: f32,
    /// Максимум токенов в ответе модели.
    pub max_tokens: u32,
}

impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            name: DEFAULT_MODEL.to_owned(),
            temperature: 0.2,
            max_tokens: 4096,
        }
    }
}

/// Параметры LLM-провайдера.
///
/// `api_key` сериализуется маской (см. [`Secret`]), поэтому конфигурацию безопасно печатать.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LlmConfig {
    /// Базовый URL API, включая схему (`https://…`).
    pub base_url: String,
    /// Ключ доступа; пустой — ключ не задан.
    pub api_key: Secret,
    /// Таймаут одного запроса к модели, секунды.
    pub timeout_secs: u64,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.to_owned(),
            api_key: Secret::default(),
            timeout_secs: DEFAULT_TIMEOUT_SECS,
        }
    }
}

/// Параметры инструментов.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ToolsConfig {
    /// Предел размера вывода инструмента в байтах; больший вывод усекается.
    pub max_output_bytes: usize,
    /// Корень воркспейса: инструменты не выходят за его пределы.
    pub workspace: PathBuf,
}

impl Default for ToolsConfig {
    fn default() -> Self {
        Self {
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
            workspace: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        }
    }
}

/// Пути, которые использует сервис. Всегда абсолютные.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PathsConfig {
    /// Каталог конфигурации (`~/.config/dsh-rust` на Linux).
    pub config_dir: PathBuf,
    /// Каталог данных (`~/.local/share/dsh-rust` на Linux).
    pub data_dir: PathBuf,
    /// Каталог журналов сессий.
    pub sessions_dir: PathBuf,
    /// Каталог баз памяти.
    pub memory_dir: PathBuf,
    /// Каталог состояния демона (токен, pid-файл).
    pub server_dir: PathBuf,
}

impl Default for PathsConfig {
    fn default() -> Self {
        paths::paths_for(&paths::default_data_dir())
    }
}

/// Итоговая конфигурация сервиса.
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct Config {
    /// Модель и её параметры.
    pub model: ModelConfig,
    /// LLM-провайдер и учётные данные.
    pub llm: LlmConfig,
    /// Инструменты и их пределы.
    pub tools: ToolsConfig,
    /// Пути.
    pub paths: PathsConfig,
    /// Пределы ресурсов сервиса.
    #[serde(default)]
    pub limits: LimitsConfig,
}

/// Пределы ресурсов: сколько можно завести, чтобы одна команда не съела машину.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LimitsConfig {
    /// Максимум живых сессий в одном воркспейсе.
    #[serde(default = "default_max_sessions_per_workspace")]
    pub max_sessions_per_workspace: usize,
    /// Максимум живых сессий во всём сервисе.
    #[serde(default = "default_max_sessions_total")]
    pub max_sessions_total: usize,
}

fn default_max_sessions_per_workspace() -> usize {
    12
}

fn default_max_sessions_total() -> usize {
    64
}

impl Default for LimitsConfig {
    fn default() -> Self {
        Self {
            max_sessions_per_workspace: default_max_sessions_per_workspace(),
            max_sessions_total: default_max_sessions_total(),
        }
    }
}

impl Config {
    /// Проверить инварианты конфигурации.
    ///
    /// # Errors
    ///
    /// Возвращает [`ConfigError`], если `llm.base_url` не является http(s)-URL,
    /// `model.name` пуст или `tools.max_output_bytes` равен нулю.
    pub fn validate(&self) -> Result<(), ConfigError> {
        let base_url = self.llm.base_url.trim();
        if !(base_url.starts_with("http://") || base_url.starts_with("https://")) {
            return Err(ConfigError::InvalidBaseUrl(self.llm.base_url.clone()));
        }
        if self.model.name.trim().is_empty() {
            return Err(ConfigError::EmptyModel);
        }
        if self.tools.max_output_bytes == 0 {
            return Err(ConfigError::ZeroMaxOutputBytes);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        let config = Config::default();
        assert!(config.validate().is_ok());
        assert_eq!(config.model.name, DEFAULT_MODEL);
        assert_eq!(config.llm.base_url, DEFAULT_BASE_URL);
        assert_eq!(config.tools.max_output_bytes, DEFAULT_MAX_OUTPUT_BYTES);
        assert!(config.llm.api_key.is_empty());
    }

    #[test]
    fn default_paths_are_absolute_and_inside_data_dir() {
        let config = Config::default();
        assert!(
            config.paths.data_dir.is_absolute(),
            "{:?}",
            config.paths.data_dir
        );
        assert!(
            config
                .paths
                .sessions_dir
                .starts_with(&config.paths.data_dir)
        );
        assert!(config.paths.memory_dir.starts_with(&config.paths.data_dir));
        assert!(config.paths.server_dir.starts_with(&config.paths.data_dir));
        assert!(config.paths.config_dir.is_absolute());
    }

    #[test]
    fn rejects_non_http_base_url() {
        let mut config = Config::default();
        config.llm.base_url = "ftp://example.com".to_owned();
        assert!(matches!(
            config.validate(),
            Err(ConfigError::InvalidBaseUrl(_))
        ));
    }

    #[test]
    fn rejects_empty_model() {
        let mut config = Config::default();
        config.model.name = "   ".to_owned();
        assert!(matches!(config.validate(), Err(ConfigError::EmptyModel)));
    }

    #[test]
    fn rejects_zero_max_output_bytes() {
        let mut config = Config::default();
        config.tools.max_output_bytes = 0;
        assert!(matches!(
            config.validate(),
            Err(ConfigError::ZeroMaxOutputBytes)
        ));
    }

    #[test]
    fn serialized_config_never_contains_raw_key() {
        let mut config = Config::default();
        config.llm.api_key = Secret::new("sk-0123456789abcdef");
        let json = serde_json::to_string(&config).expect("конфигурация сериализуется");
        assert!(!json.contains("0123456789"), "{json}");
        assert!(json.contains("sk-…cdef"), "{json}");
    }
}
