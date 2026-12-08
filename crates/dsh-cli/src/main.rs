//! # dsh — CLI dsh-rust
//!
//! Точка входа пользователя: разбор аргументов (`clap` derive), глобальные флаги
//! (`--config`, `--verbose`) и подкоманды. Ошибки собираются через `anyhow`, коды выхода
//! различают обычную ошибку выполнения (1), отмену (130) и ошибку разбора аргументов (2, печатает `clap`).

mod journal;
mod remote;

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use dsh_agent::{Agent, AgentConfig, AgentEvent, AgentSink};
use dsh_config::{Config, LoadOptions, LoadedConfig, load};
use dsh_core::{CoreError, LlmProvider, Message, SessionEvent};
use dsh_llm::OpenAiCompatProvider;
use dsh_session::{SessionPaths, SessionReader, SessionWriter, rebuild};
use dsh_tools::{ListDir, ReadFile, ToolPolicy, ToolRegistry, WriteFile};

use crate::journal::{Journal, Tee};

/// Код выхода для ошибки выполнения.
const EXIT_FAILURE: u8 = 1;

/// Код выхода при отмене (Ctrl-C), как принято для CLI.
const EXIT_CANCELLED: u8 = 130;

/// Глобальные опции и подкоманда CLI `dsh`.
#[derive(Debug, Parser)]
#[command(
    name = "dsh",
    version,
    about = "dsh — агентское ядро DeepSeek Harness (Rust)",
    long_about = "dsh — CLI агентского ядра DeepSeek Harness на Rust.\n\
                  Запускает сессию с моделью, вызывает инструменты и сохраняет журнал сессии.",
    propagate_version = true,
    arg_required_else_help = true,
    disable_help_subcommand = true
)]
struct Cli {
    /// Путь к файлу конфигурации (по умолчанию — `$DSH_RUST_CONFIG` или стандартный путь).
    #[arg(long, global = true, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Подробный вывод: источник конфигурации, вызовы инструментов, расход токенов.
    #[arg(long, short = 'v', global = true)]
    verbose: bool,

    /// Работать через демон: базовый URL (например, `http://127.0.0.1:7822`).
    #[arg(long, global = true, value_name = "URL")]
    remote: Option<String>,

    /// Токен демона; по умолчанию — из файла `server/token` каталога данных.
    #[arg(long, global = true, value_name = "TOKEN")]
    token: Option<String>,

    /// Подкоманда.
    #[command(subcommand)]
    command: Command,
}

/// Подкоманды CLI `dsh`.
#[derive(Debug, Subcommand)]
enum Command {
    /// Работа с конфигурацией.
    Config {
        /// Действие над конфигурацией.
        #[command(subcommand)]
        action: ConfigCommand,
    },
    /// Выполнить один ход агента в новой сессии.
    Run {
        /// Запрос пользователя.
        prompt: String,

        /// Модель; по умолчанию — из конфигурации.
        #[arg(long, value_name = "MODEL")]
        model: Option<String>,

        /// Предел шагов агента.
        #[arg(long, value_name = "N", default_value_t = dsh_agent::DEFAULT_MAX_STEPS)]
        max_steps: u32,
    },
    /// Показать сессии на диске.
    Sessions {
        /// Машинный вывод: JSON.
        #[arg(long)]
        json: bool,
    },
    /// Запустить демон (API v1).
    Serve {
        /// Адрес прослушивания.
        #[arg(long, default_value = "127.0.0.1:7822", value_name = "ADDR")]
        bind: String,

        /// Токен доступа; по умолчанию — из файла `server/token` или новый.
        #[arg(long, value_name = "TOKEN")]
        token: Option<String>,
    },
    /// Продолжить существующую сессию новым ходом.
    Resume {
        /// Идентификатор сессии.
        id: String,

        /// Запрос пользователя.
        prompt: String,

        /// Модель; по умолчанию — из конфигурации.
        #[arg(long, value_name = "MODEL")]
        model: Option<String>,

        /// Предел шагов агента.
        #[arg(long, value_name = "N", default_value_t = dsh_agent::DEFAULT_MAX_STEPS)]
        max_steps: u32,
    },
}

/// Действия подкоманды `dsh config`.
#[derive(Debug, Subcommand)]
enum ConfigCommand {
    /// Показать итоговую конфигурацию (файл + env + дефолты).
    Show {
        /// Машинный вывод: JSON с маскированным секретом.
        #[arg(long)]
        json: bool,
    },
}

/// Отменяемая ошибка: отличаем отмену от обычного сбоя (код 130 против 1).
#[derive(Debug)]
struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ход отменён")
    }
}

impl std::error::Error for Cancelled {}

/// Выполнить разобранную команду.
///
/// # Errors
///
/// Возвращает ошибку, если конфигурация не читается, провайдер недоступен
/// или ход агента завершился ошибкой.
async fn run(cli: Cli) -> Result<()> {
    let Cli {
        config,
        verbose,
        remote,
        token,
        command,
    } = cli;

    match command {
        Command::Config {
            action: ConfigCommand::Show { json },
        } => {
            let loaded = load(&LoadOptions::from_process(config))?;
            print_warnings(&loaded);
            if verbose {
                report_source(&loaded);
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&loaded.config)?);
            } else {
                print_human(&loaded.config);
            }
            Ok(())
        }
        Command::Run {
            prompt,
            model,
            max_steps,
        } => {
            if let Some(base) = remote.as_deref() {
                let loaded = load(&LoadOptions::from_process(config))?;
                let token = resolve_token(token.as_deref(), &loaded.config)?;
                return remote::run_turn(base, &token, None, &prompt, verbose).await;
            }
            let loaded = load(&LoadOptions::from_process(config))?;
            print_warnings(&loaded);
            if verbose {
                report_source(&loaded);
            }
            let config = loaded.config;
            let agent = build_agent(&config, model, max_steps)?;
            let session_id = new_session_id();
            let mut messages = Vec::new();
            let session = Session::create(&config, &session_id, agent.model_name()).await?;
            run_turn(agent, session, &mut messages, prompt, verbose).await
        }
        Command::Resume {
            id,
            prompt,
            model,
            max_steps,
        } => {
            if let Some(base) = remote.as_deref() {
                let loaded = load(&LoadOptions::from_process(config))?;
                let token = resolve_token(token.as_deref(), &loaded.config)?;
                return remote::run_turn(base, &token, Some(&id), &prompt, verbose).await;
            }
            let loaded = load(&LoadOptions::from_process(config))?;
            print_warnings(&loaded);
            if verbose {
                report_source(&loaded);
            }
            let config = loaded.config;
            let agent = build_agent(&config, model, max_steps)?;
            let mut messages = load_history(&config, &id).await?;
            let session = Session::open(&config, &id, agent.model_name()).await?;
            run_turn(agent, session, &mut messages, prompt, verbose).await
        }
        Command::Serve { bind, token } => {
            let loaded = load(&LoadOptions::from_process(config))?;
            print_warnings(&loaded);
            let config = loaded.config;
            let token = match token {
                Some(token) => token,
                None => {
                    dsh_server::state::load_or_create_token(&config.paths.server_dir.join("token"))
                        .await
                        .context("не удалось подготовить токен")?
                }
            };
            let addr: std::net::SocketAddr = bind.parse().context("некорректный --bind")?;
            dsh_server::serve_with(config, token, addr).await?;
            Ok(())
        }
        Command::Sessions { json } => {
            let loaded = load(&LoadOptions::from_process(config))?;
            print_warnings(&loaded);
            if let Some(base) = remote.as_deref() {
                let token = resolve_token(token.as_deref(), &loaded.config)?;
                return remote::list_sessions(base, &token, json).await;
            }
            list_sessions(&loaded.config, json).await
        }
    }
}

/// Агент, собранный из конфигурации.
struct BuiltAgent {
    agent: Agent,
    model: String,
}

impl BuiltAgent {
    /// Имя модели, с которой работает агент.
    fn model_name(&self) -> &str {
        &self.model
    }
}

/// Собрать провайдера, реестр инструментов и цикл из конфигурации.
fn build_agent(config: &Config, model: Option<String>, max_steps: u32) -> Result<BuiltAgent> {
    let api_key = config.llm.api_key.expose().to_owned();
    if api_key.is_empty() {
        anyhow::bail!(
            "не задан ключ API: укажите `llm.api_key` в конфигурации или переменную окружения \
             DSH_RUST_API_KEY (значение в лог не выводится)"
        );
    }

    let model_name = model.unwrap_or_else(|| config.model.name.clone());
    let provider = OpenAiCompatProvider::new(dsh_llm::OpenAiCompatConfig::new(
        config.llm.base_url.clone(),
        api_key,
        model_name.clone(),
    ))
    .context("не удалось создать провайдера")?;

    let policy = Arc::new(
        ToolPolicy::with_options(
            config.tools.workspace.clone(),
            true,
            config.tools.max_output_bytes,
        )
        .context("не удалось создать политику инструментов")?,
    );
    let mut registry = ToolRegistry::new();
    registry.register(Arc::new(ReadFile::new(policy.clone())));
    registry.register(Arc::new(WriteFile::new(policy.clone())));
    registry.register(Arc::new(ListDir::new(policy)));

    let mut agent_config = AgentConfig::new(model_name.clone()).with_max_steps(max_steps);
    agent_config.temperature = Some(config.model.temperature);
    agent_config.max_tokens = Some(config.model.max_tokens);

    let provider: Arc<dyn LlmProvider> = Arc::new(provider);
    let agent = Agent::new(
        provider,
        Arc::new(registry),
        config.tools.workspace.clone(),
        agent_config,
    );
    Ok(BuiltAgent {
        agent,
        model: model_name,
    })
}

/// Открытая сессия: путь на диске и журнал.
struct Session {
    id: String,
    journal: Journal,
    model: String,
}

impl Session {
    /// Создать новую сессию на диске.
    async fn create(config: &Config, id: &str, model: &str) -> Result<Self> {
        let paths = SessionPaths::new(config.paths.sessions_dir.join(id));
        std::fs::create_dir_all(paths.artifacts()).context("не удалось создать каталог сессии")?;
        let writer = SessionWriter::open(paths.root(), id, model)
            .await
            .context("не удалось открыть журнал сессии")?;
        Ok(Self {
            id: id.to_owned(),
            journal: Journal::start(writer),
            model: model.to_owned(),
        })
    }

    /// Открыть существующую сессию.
    async fn open(config: &Config, id: &str, model: &str) -> Result<Self> {
        let writer = SessionWriter::open(config.paths.sessions_dir.join(id), id, model)
            .await
            .context("не удалось открыть журнал сессии")?;
        Ok(Self {
            id: id.to_owned(),
            journal: Journal::start(writer),
            model: model.to_owned(),
        })
    }

    /// Записать создание новой сессии (только для новых).
    fn journal_created(&self) -> Result<()> {
        self.journal
            .append(SessionEvent::SessionCreated {
                session_id: self.id.clone(),
                model: self.model.clone(),
                created_at_ms: now_ms(),
            })
            .map_err(|error| anyhow::anyhow!(error))
    }
}

/// Выполнить ход в сессии: журналирование, стриминг, закрытие журнала.
async fn run_turn(
    built: BuiltAgent,
    session: Session,
    messages: &mut Vec<Message>,
    prompt: String,
    verbose: bool,
) -> Result<()> {
    if messages.is_empty() {
        session.journal_created()?;
    }
    let turn_id = format!("t-{}", now_ms());
    let user_message = Message::user(prompt);
    session
        .journal
        .append(SessionEvent::UserMessage {
            turn_id: turn_id.clone(),
            message: user_message.clone(),
        })
        .map_err(|error| anyhow::anyhow!(error))?;
    messages.push(user_message);

    let mut sink = Tee {
        first: StdoutSink { verbose },
        second: session.journal.sink(turn_id),
    };
    let outcome = built
        .agent
        .run(messages, &mut sink)
        .await
        .map_err(|error| match error {
            CoreError::Cancelled => Cancelled.into(),
            other => anyhow::anyhow!(other),
        })?;

    // Приёмник держит клон отправителя: без drop канал не закроется и запись не завершится.
    drop(sink);
    let writer = session.journal.finish().await?;
    writer.close().await.context("не удалось закрыть журнал")?;

    println!();
    eprintln!(
        "dsh: сессия {} · шагов {}, токенов {}",
        session.id, outcome.steps, outcome.usage.total_tokens
    );
    Ok(())
}

/// Загрузить историю сессии для продолжения.
async fn load_history(config: &Config, id: &str) -> Result<Vec<Message>> {
    let root = config.paths.sessions_dir.join(id);
    if !root.exists() {
        anyhow::bail!("сессия `{id}` не найдена в {}", root.display());
    }
    let reader = SessionReader::open(&root)
        .await
        .with_context(|| format!("не удалось открыть журнал сессии {id}"))?;
    let projection = rebuild(&reader)
        .await
        .with_context(|| format!("не удалось восстановить проекцию сессии {id}"))?;
    Ok(projection.messages)
}

/// Показать сессии на диске.
async fn list_sessions(config: &Config, json: bool) -> Result<()> {
    let dir = &config.paths.sessions_dir;
    if !dir.exists() {
        println!("сессий нет: {}", dir.display());
        return Ok(());
    }

    let mut rows: Vec<serde_json::Value> = Vec::new();
    let mut entries = tokio::fs::read_dir(dir)
        .await
        .with_context(|| format!("не удалось прочитать {}", dir.display()))?;
    while let Some(entry) = entries
        .next_entry()
        .await
        .context("ошибка чтения каталога сессий")?
    {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let paths = SessionPaths::new(&path);
        let Ok(meta) = paths.read_meta().await else {
            continue;
        };
        let index = paths.read_index().await.unwrap_or_default();
        rows.push(serde_json::json!({
            "id": meta.id,
            "model": meta.model,
            "created_at_ms": meta.created_at_ms,
            "last_seq": index.last_seq(),
            "segments": index.segments.len(),
        }));
    }
    rows.sort_by_key(|row| std::cmp::Reverse(row["created_at_ms"].as_i64().unwrap_or_default()));

    if json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    if rows.is_empty() {
        println!("сессий нет: {}", dir.display());
        return Ok(());
    }
    println!(
        "{:<28} {:<18} {:>10} {:>10}",
        "сессия", "модель", "событий", "сегментов"
    );
    for row in rows {
        println!(
            "{:<28} {:<18} {:>10} {:>10}",
            row["id"].as_str().unwrap_or_default(),
            row["model"].as_str().unwrap_or_default(),
            row["last_seq"].as_u64().unwrap_or_default(),
            row["segments"].as_u64().unwrap_or_default()
        );
    }
    Ok(())
}

/// Найти токен демона: явный флаг или файл `server/token`.
fn resolve_token(explicit: Option<&str>, config: &Config) -> Result<String> {
    if let Some(token) = explicit {
        return Ok(token.to_owned());
    }
    let path = config.paths.server_dir.join("token");
    std::fs::read_to_string(&path)
        .map(|token| token.trim().to_owned())
        .with_context(|| {
            format!(
                "токен не задан: укажите --token или положите его в {}",
                path.display()
            )
        })
}

/// Новый идентификатор сессии: время + pid (монотонность на одной машине).
fn new_session_id() -> String {
    format!("s-{}-{}", now_ms(), std::process::id())
}

/// Текущее время в миллисекундах UNIX.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or_default()
}

/// Приёмник событий агента: текст — в stdout, служебное — в stderr.
struct StdoutSink {
    verbose: bool,
}

impl AgentSink for StdoutSink {
    fn on_event(&mut self, event: AgentEvent) -> Result<(), CoreError> {
        match event {
            AgentEvent::TextDelta(text) => {
                print!("{text}");
                std::io::stdout().flush().map_err(|error| {
                    CoreError::Provider(format!("не удалось вывести текст: {error}"))
                })?;
            }
            AgentEvent::ToolCallStarted {
                name, arguments, ..
            } if self.verbose => {
                eprintln!("\n→ {name} {arguments}");
            }
            AgentEvent::ToolCallFinished { name, output, .. } if self.verbose => {
                let status = if output.is_error {
                    "ошибка"
                } else {
                    "готово"
                };
                eprintln!("← {name}: {status}");
            }
            AgentEvent::ReasoningDelta(_)
            | AgentEvent::StepStarted { .. }
            | AgentEvent::TurnFinished { .. }
            | AgentEvent::ToolCallStarted { .. }
            | AgentEvent::ToolCallFinished { .. } => {}
        }
        Ok(())
    }
}

/// Напечатать предупреждения загрузки в stderr, не прерывая работу.
fn print_warnings(loaded: &LoadedConfig) {
    for warning in &loaded.warnings {
        eprintln!("dsh: предупреждение: {warning}");
    }
}

/// Сообщить, откуда взята конфигурация.
fn report_source(loaded: &LoadedConfig) {
    match loaded.source.as_deref() {
        Some(path) => eprintln!("dsh: конфигурация из {}", path.display()),
        None => eprintln!("dsh: файл конфигурации не найден, используются дефолты"),
    }
}

/// Человекочитаемый вывод конфигурации: секрет уже замаскирован типом `Secret`.
fn print_human(config: &Config) {
    let rows: [(&str, String); 12] = [
        ("model.name", config.model.name.clone()),
        ("model.temperature", config.model.temperature.to_string()),
        ("model.max_tokens", config.model.max_tokens.to_string()),
        ("llm.base_url", config.llm.base_url.clone()),
        ("llm.api_key", config.llm.api_key.masked()),
        ("llm.timeout_secs", config.llm.timeout_secs.to_string()),
        (
            "tools.workspace",
            config.tools.workspace.display().to_string(),
        ),
        (
            "tools.max_output_bytes",
            config.tools.max_output_bytes.to_string(),
        ),
        (
            "paths.config_dir",
            config.paths.config_dir.display().to_string(),
        ),
        (
            "paths.data_dir",
            config.paths.data_dir.display().to_string(),
        ),
        (
            "paths.sessions_dir",
            config.paths.sessions_dir.display().to_string(),
        ),
        (
            "paths.memory_dir",
            config.paths.memory_dir.display().to_string(),
        ),
    ];
    let width = rows.iter().map(|(key, _)| key.len()).max().unwrap_or(0);
    for (key, value) in rows {
        println!("{key:<width$} = {value}");
    }
}

fn main() -> ExitCode {
    // `arg_required_else_help` печатает help и выходит с кодом 2, если подкоманда не указана.
    let cli = Cli::parse();

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("dsh: не удалось создать runtime: {error}");
            return ExitCode::from(EXIT_FAILURE);
        }
    };

    match runtime.block_on(run(cli)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            if err.downcast_ref::<Cancelled>().is_some() {
                eprintln!("dsh: {err}");
                return ExitCode::from(EXIT_CANCELLED);
            }
            eprintln!("dsh: {err:#}");
            ExitCode::from(EXIT_FAILURE)
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::error::ErrorKind;

    use super::*;

    #[test]
    fn version_flag_reports_crate_version() {
        let err =
            Cli::try_parse_from(["dsh", "--version"]).expect_err("--version завершает разбор");
        assert_eq!(err.kind(), ErrorKind::DisplayVersion);
        assert!(
            err.to_string().contains(env!("CARGO_PKG_VERSION")),
            "в выводе --version должна быть версия из CARGO_PKG_VERSION: {err}"
        );
    }

    #[test]
    fn help_lists_subcommands_and_flags() {
        let err = Cli::try_parse_from(["dsh", "--help"]).expect_err("--help завершает разбор");
        assert_eq!(err.kind(), ErrorKind::DisplayHelp);
        let help = err.to_string();
        for expected in [
            "--config",
            "--verbose",
            "config",
            "run",
            "sessions",
            "resume",
        ] {
            assert!(help.contains(expected), "в help нет `{expected}`: {help}");
        }
    }

    #[test]
    fn run_subcommand_parses_prompt_and_options() {
        let cli = Cli::try_parse_from(["dsh", "run", "привет", "--model", "m", "--max-steps", "5"])
            .expect("аргументы валидны");
        match cli.command {
            Command::Run {
                prompt,
                model,
                max_steps,
            } => {
                assert_eq!(prompt, "привет");
                assert_eq!(model.as_deref(), Some("m"));
                assert_eq!(max_steps, 5);
            }
            _ => panic!("ожидали команду run"),
        }
    }

    #[test]
    fn resume_subcommand_parses_id_and_prompt() {
        let cli =
            Cli::try_parse_from(["dsh", "resume", "s-1", "продолжай"]).expect("аргументы валидны");
        match cli.command {
            Command::Resume { id, prompt, .. } => {
                assert_eq!(id, "s-1");
                assert_eq!(prompt, "продолжай");
            }
            _ => panic!("ожидали команду resume"),
        }
    }

    #[test]
    fn config_show_subcommand_parses_with_global_flags() {
        let cli = Cli::try_parse_from([
            "dsh",
            "--verbose",
            "--config",
            "/tmp/dsh.toml",
            "config",
            "show",
        ])
        .expect("аргументы валидны");

        assert!(cli.verbose);
        assert_eq!(
            cli.config.as_deref(),
            Some(std::path::Path::new("/tmp/dsh.toml"))
        );
        assert!(matches!(
            cli.command,
            Command::Config {
                action: ConfigCommand::Show { json: false }
            }
        ));
    }

    #[test]
    fn config_show_accepts_json_flag() {
        let cli =
            Cli::try_parse_from(["dsh", "config", "show", "--json"]).expect("аргументы валидны");
        assert!(matches!(
            cli.command,
            Command::Config {
                action: ConfigCommand::Show { json: true }
            }
        ));
    }

    #[test]
    fn global_flags_are_accepted_after_subcommand() {
        let cli = Cli::try_parse_from(["dsh", "config", "show", "--verbose"])
            .expect("глобальные флаги работают и после подкоманды");
        assert!(cli.verbose);
    }

    #[test]
    fn missing_subcommand_exits_with_code_2() {
        let err = Cli::try_parse_from(["dsh"]).expect_err("без подкоманды — help и ошибка");
        assert_eq!(
            err.kind(),
            ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
        );
    }

    #[test]
    fn session_id_is_unique_enough() {
        let first = new_session_id();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let second = new_session_id();
        assert_ne!(first, second);
        assert!(first.starts_with("s-"));
    }
}
