//! Сборка итоговой конфигурации: файл TOML, переменные окружения, пути и предупреждения.
//!
//! Порядок источников (по возрастанию приоритета): значения по умолчанию → файл → env.
//! Функции модуля не читают процессное окружение напрямую — окружение приходит через [`EnvVars`],
//! поэтому тесты не зависят от состояния процесса и не мешают друг другу.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::config::{Config, LimitsConfig, LlmConfig, ModelConfig, ToolsConfig};
use crate::error::ConfigError;
use crate::paths;
use crate::secret::Secret;
use crate::warning::ConfigWarning;

/// Переменная окружения с путём к файлу конфигурации.
pub const ENV_CONFIG: &str = "DSH_RUST_CONFIG";

/// Переменная окружения с ключом API.
pub const ENV_API_KEY: &str = "DSH_RUST_API_KEY";

/// Переменная окружения с базовым URL провайдера.
pub const ENV_BASE_URL: &str = "DSH_RUST_BASE_URL";

/// Переменная окружения с именем модели.
pub const ENV_MODEL: &str = "DSH_RUST_MODEL";

/// Переменная окружения с корнем воркспейса.
pub const ENV_WORKSPACE: &str = "DSH_RUST_WORKSPACE";

/// Переменная окружения, переопределяющая каталог данных.
pub const ENV_HOME: &str = "DSH_RUST_HOME";

/// Значения переменных окружения, влияющих на конфигурацию.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct EnvVars {
    /// `$DSH_RUST_CONFIG` — путь к файлу конфигурации.
    pub config: Option<PathBuf>,
    /// `$DSH_RUST_API_KEY`.
    pub api_key: Option<String>,
    /// `$DSH_RUST_BASE_URL`.
    pub base_url: Option<String>,
    /// `$DSH_RUST_MODEL`.
    pub model: Option<String>,
    /// `$DSH_RUST_WORKSPACE`.
    pub workspace: Option<PathBuf>,
    /// `$DSH_RUST_HOME`.
    pub home: Option<PathBuf>,
}

impl EnvVars {
    /// Прочитать переменные окружения текущего процесса.
    ///
    /// Пустые значения игнорируются: пустая переменная — это «не задано», а не пустой путь
    /// (иначе `DSH_RUST_MODEL=` ломал бы конфигурацию вместо того, чтобы оставить дефолт).
    #[must_use]
    pub fn from_process() -> Self {
        Self {
            config: non_empty(ENV_CONFIG).map(PathBuf::from),
            api_key: non_empty(ENV_API_KEY),
            base_url: non_empty(ENV_BASE_URL),
            model: non_empty(ENV_MODEL),
            workspace: non_empty(ENV_WORKSPACE).map(PathBuf::from),
            home: non_empty(ENV_HOME).map(PathBuf::from),
        }
    }
}

/// Прочитать переменную окружения, считая пустое значение отсутствующим.
fn non_empty(key: &str) -> Option<String> {
    match std::env::var(key) {
        Ok(value) if !value.trim().is_empty() => Some(value),
        _ => None,
    }
}

/// Параметры загрузки.
#[derive(Debug, Clone)]
pub struct LoadOptions {
    /// Путь из `--config`: если задан, файл обязан существовать.
    pub config_path: Option<PathBuf>,
    /// Значения переменных окружения.
    pub env: EnvVars,
    /// Текущий каталог для абсолютизации относительных путей.
    pub cwd: PathBuf,
}

impl LoadOptions {
    /// Собрать параметры загрузки из процесса: `--config` и переменные окружения.
    #[must_use]
    pub fn from_process(config_path: Option<PathBuf>) -> Self {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self {
            config_path,
            env: EnvVars::from_process(),
            cwd,
        }
    }
}

/// Результат загрузки конфигурации.
#[derive(Debug)]
pub struct LoadedConfig {
    /// Итоговая конфигурация.
    pub config: Config,
    /// Файл, из которого прочитаны значения (если он был).
    pub source: Option<PathBuf>,
    /// Несмертельные замечания: например, права файла шире `0600`.
    pub warnings: Vec<ConfigWarning>,
}

/// Слой файла: все поля необязательны, поверх дефолтов накладываются только заданные.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileLayer {
    model: Option<ModelLayer>,
    llm: Option<LlmLayer>,
    tools: Option<ToolsLayer>,
    limits: Option<LimitsConfig>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ModelLayer {
    name: Option<String>,
    temperature: Option<f32>,
    max_tokens: Option<u32>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct LlmLayer {
    base_url: Option<String>,
    api_key: Option<String>,
    timeout_secs: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ToolsLayer {
    max_output_bytes: Option<usize>,
    workspace: Option<PathBuf>,
}

/// Загрузить конфигурацию по правилам карточки K-002.
///
/// # Errors
///
/// Возвращает [`ConfigError::FileNotFound`], если файл указан явно (`--config` или
/// `$DSH_RUST_CONFIG`), но не существует; [`ConfigError::Parse`] — на невалидном TOML;
/// [`ConfigError::Io`] — если файл не читается; ошибки валидации — из [`Config::validate`].
pub fn load(options: &LoadOptions) -> Result<LoadedConfig, ConfigError> {
    let mut warnings = Vec::new();

    // 1. Дефолты.
    let mut model = ModelConfig::default();
    let mut llm = LlmConfig::default();
    let mut tools = ToolsConfig::default();
    let mut limits: Option<LimitsConfig> = None;
    let mut source = None;

    // 2. Файл: явный --config → $DSH_RUST_CONFIG → стандартный путь.
    if let Some(path) = resolve_config_file(options)? {
        let text = read_file(&path)?;
        let layer = parse_layer(&path, &text)?;

        if let Some(ModelLayer {
            name,
            temperature,
            max_tokens,
        }) = layer.model
        {
            model.name = name.unwrap_or(model.name);
            model.temperature = temperature.unwrap_or(model.temperature);
            model.max_tokens = max_tokens.unwrap_or(model.max_tokens);
        }
        if let Some(LlmLayer {
            base_url,
            api_key,
            timeout_secs,
        }) = layer.llm
        {
            llm.base_url = base_url.unwrap_or(llm.base_url);
            if let Some(key) = api_key {
                check_permissions(&path, &mut warnings);
                llm.api_key = Secret::new(key);
            }
            llm.timeout_secs = timeout_secs.unwrap_or(llm.timeout_secs);
        }
        limits = layer.limits;
        if let Some(ToolsLayer {
            max_output_bytes,
            workspace,
        }) = layer.tools
        {
            tools.max_output_bytes = max_output_bytes.unwrap_or(tools.max_output_bytes);
            if let Some(workspace) = workspace {
                tools.workspace = absolutize_from(&options.cwd, &workspace);
            }
        }
        source = Some(path);
    }

    // 3. Окружение перекрывает файл.
    if let Some(base_url) = options.env.base_url.clone() {
        llm.base_url = base_url;
    }
    if let Some(api_key) = options.env.api_key.clone() {
        llm.api_key = Secret::new(api_key);
    }
    if let Some(name) = options.env.model.clone() {
        model.name = name;
    }
    if let Some(workspace) = options.env.workspace.clone() {
        tools.workspace = absolutize_from(&options.cwd, &workspace);
    }

    // 4. Пути: $DSH_RUST_HOME заменяет каталог данных целиком.
    let data_dir = paths::data_dir(options.env.home.as_deref());

    let config = Config {
        model,
        llm,
        tools,
        paths: paths::paths_for(&data_dir),
        limits: limits.unwrap_or_default(),
    };
    config.validate()?;

    Ok(LoadedConfig {
        config,
        source,
        warnings,
    })
}

/// Определить файл конфигурации: явный путь обязан существовать, стандартный — нет.
fn resolve_config_file(options: &LoadOptions) -> Result<Option<PathBuf>, ConfigError> {
    if let Some(path) = options.config_path.as_ref() {
        if !path.exists() {
            return Err(ConfigError::FileNotFound(path.clone()));
        }
        return Ok(Some(path.clone()));
    }
    if let Some(path) = options.env.config.as_ref() {
        if !path.exists() {
            return Err(ConfigError::FileNotFound(path.clone()));
        }
        return Ok(Some(path.clone()));
    }
    let default_path = paths::config_dir().join("config.toml");
    if default_path.exists() {
        return Ok(Some(default_path));
    }
    Ok(None)
}

/// Прочитать файл, преобразовав ошибку ввода-вывода в [`ConfigError::Io`].
fn read_file(path: &Path) -> Result<String, ConfigError> {
    fs::read_to_string(path).map_err(|source| ConfigError::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// Разобрать TOML с точным номером строки в случае ошибки.
fn parse_layer(path: &Path, text: &str) -> Result<FileLayer, ConfigError> {
    toml::from_str(text).map_err(|err| ConfigError::Parse {
        path: path.to_path_buf(),
        line: error_line(&err, text),
        message: error_message(&err),
    })
}

/// Номер строки ошибки разбора (с единицы).
fn error_line(err: &toml::de::Error, text: &str) -> usize {
    match err.span() {
        Some(span) => {
            let end = span.start.min(text.len());
            text[..end].matches('\n').count() + 1
        }
        None => 1,
    }
}

/// Сообщение разборщика без сниппета и координат: они уже есть отдельными полями ошибки.
fn error_message(err: &toml::de::Error) -> String {
    let rendered = err.to_string();
    rendered
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && !line.starts_with("TOML parse error")
                && !line.starts_with('|')
                && !line.starts_with('^')
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Предупредить, если файл содержит ключ, а его права шире `0600`.
#[cfg(unix)]
fn check_permissions(path: &Path, warnings: &mut Vec<ConfigWarning>) {
    use std::os::unix::fs::PermissionsExt;

    if let Ok(metadata) = fs::metadata(path) {
        let mode = metadata.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            warnings.push(ConfigWarning::FilePermissions {
                path: path.to_path_buf(),
                mode,
            });
        }
    }
}

/// На платформах без POSIX-прав проверка не имеет смысла.
#[cfg(not(unix))]
fn check_permissions(_path: &Path, _warnings: &mut Vec<ConfigWarning>) {}

/// Абсолютизировать путь относительно заданного каталога (а не процесса).
fn absolutize_from(cwd: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{DEFAULT_BASE_URL, DEFAULT_MODEL};

    /// Опции загрузки без окружения и с фиксированным cwd.
    fn options(cwd: &Path) -> LoadOptions {
        LoadOptions {
            config_path: None,
            env: EnvVars::default(),
            cwd: cwd.to_path_buf(),
        }
    }

    fn write_config(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join("config.toml");
        fs::write(&path, body).expect("файл конфигурации записывается");
        path
    }

    #[test]
    fn defaults_without_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let loaded = load(&options(dir.path())).expect("загрузка без файла");
        assert!(loaded.source.is_none());
        assert_eq!(loaded.config.model.name, DEFAULT_MODEL);
        assert_eq!(loaded.config.llm.base_url, DEFAULT_BASE_URL);
        assert!(loaded.warnings.is_empty());
    }

    #[test]
    fn file_overrides_defaults() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_config(
            dir.path(),
            r#"
[model]
name = "deepseek-reasoner"
temperature = 0.7

[llm]
base_url = "https://example.com/api"

[tools]
max_output_bytes = 1024
"#,
        );
        let mut opts = options(dir.path());
        opts.config_path = Some(path);
        let loaded = load(&opts).expect("файл валиден");
        assert_eq!(loaded.config.model.name, "deepseek-reasoner");
        assert!((loaded.config.model.temperature - 0.7).abs() < f32::EPSILON);
        assert_eq!(loaded.config.llm.base_url, "https://example.com/api");
        assert_eq!(loaded.config.tools.max_output_bytes, 1024);
        // Незаданные поля остаются дефолтными.
        assert_eq!(loaded.config.model.max_tokens, 4096);
    }

    #[test]
    fn env_overrides_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_config(
            dir.path(),
            r#"
[model]
name = "from-file"
"#,
        );
        let mut opts = options(dir.path());
        opts.config_path = Some(path);
        opts.env.model = Some("from-env".to_owned());
        opts.env.base_url = Some("https://env.example".to_owned());
        let loaded = load(&opts).expect("загрузка");
        assert_eq!(loaded.config.model.name, "from-env");
        assert_eq!(loaded.config.llm.base_url, "https://env.example");
    }

    #[test]
    fn explicit_missing_file_is_an_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut opts = options(dir.path());
        opts.config_path = Some(dir.path().join("absent.toml"));
        assert!(matches!(load(&opts), Err(ConfigError::FileNotFound(_))));
    }

    #[test]
    fn missing_default_file_is_not_an_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        // Стандартный путь заведомо не существует в tempdir.
        let loaded = load(&options(dir.path())).expect("отсутствие дефолтного файла допустимо");
        assert!(loaded.source.is_none());
    }

    #[test]
    fn invalid_toml_reports_line() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_config(dir.path(), "[model]\nname = \"x\"\nbroken =\n");
        let mut opts = options(dir.path());
        opts.config_path = Some(path);
        match load(&opts) {
            Err(ConfigError::Parse { line, .. }) => assert!(line >= 3, "строка {line}"),
            other => panic!("ожидали ошибку разбора, получили {other:?}"),
        }
    }

    #[test]
    fn unknown_field_is_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_config(dir.path(), "[model]\nmodle = \"typo\"\n");
        let mut opts = options(dir.path());
        opts.config_path = Some(path);
        assert!(matches!(load(&opts), Err(ConfigError::Parse { .. })));
    }

    #[test]
    fn relative_workspace_is_absolutized_against_cwd() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_config(dir.path(), "[tools]\nworkspace = \"project\"\n");
        let mut opts = options(Path::new("/tmp/dsh-cwd"));
        opts.config_path = Some(path);
        let loaded = load(&opts).expect("загрузка");
        assert_eq!(
            loaded.config.tools.workspace,
            PathBuf::from("/tmp/dsh-cwd/project")
        );
    }

    #[test]
    fn home_env_replaces_data_dir() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut opts = options(dir.path());
        opts.env.home = Some(PathBuf::from("/tmp/dsh-state"));
        let loaded = load(&opts).expect("загрузка");
        assert_eq!(
            loaded.config.paths.data_dir,
            PathBuf::from("/tmp/dsh-state")
        );
        assert_eq!(
            loaded.config.paths.sessions_dir,
            PathBuf::from("/tmp/dsh-state/sessions")
        );
    }

    #[test]
    fn invalid_env_value_fails_validation() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut opts = options(dir.path());
        opts.env.base_url = Some("not-a-url".to_owned());
        assert!(matches!(load(&opts), Err(ConfigError::InvalidBaseUrl(_))));
    }

    #[cfg(unix)]
    #[test]
    fn world_readable_file_with_key_warns() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_config(dir.path(), "[llm]\napi_key = \"sk-0123456789abcdef\"\n");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("chmod");
        let mut opts = options(dir.path());
        opts.config_path = Some(path);
        let loaded = load(&opts).expect("загрузка");
        assert_eq!(loaded.warnings.len(), 1, "{:?}", loaded.warnings);
        assert!(matches!(
            &loaded.warnings[0],
            ConfigWarning::FilePermissions { .. }
        ));
    }

    #[cfg(unix)]
    #[test]
    fn private_file_with_key_does_not_warn() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_config(dir.path(), "[llm]\napi_key = \"sk-0123456789abcdef\"\n");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("chmod");
        let mut opts = options(dir.path());
        opts.config_path = Some(path);
        let loaded = load(&opts).expect("загрузка");
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    }

    #[test]
    fn key_is_masked_when_config_is_serialized() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut opts = options(dir.path());
        opts.env.api_key = Some("sk-0123456789abcdef".to_owned());
        let loaded = load(&opts).expect("загрузка");
        let json = serde_json::to_string(&loaded.config).expect("сериализация");
        assert!(!json.contains("0123456789"), "{json}");
        assert!(json.contains("sk-…cdef"), "{json}");
    }
}
