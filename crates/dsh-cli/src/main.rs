//! # dsh — CLI dsh-rust
//!
//! Точка входа пользователя: разбор аргументов (`clap` derive), глобальные флаги
//! (`--config`, `--verbose`) и подкоманды. Ошибки собираются через `anyhow`, коды выхода
//! различают обычную ошибку выполнения (1) и ошибку разбора аргументов (2, печатает `clap`).

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Result;
use clap::{Parser, Subcommand};
use dsh_config::{Config, LoadOptions, LoadedConfig, load};

/// Код выхода для ошибки выполнения.
const EXIT_FAILURE: u8 = 1;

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

    /// Подробный вывод: источник конфигурации и предупреждения.
    #[arg(long, short = 'v', global = true)]
    verbose: bool,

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

/// Выполнить разобранную команду.
///
/// # Errors
///
/// Возвращает ошибку, если конфигурация не читается или не проходит валидацию.
fn run(cli: Cli) -> Result<()> {
    let Cli {
        config,
        verbose,
        command,
    } = cli;

    match command {
        Command::Config {
            action: ConfigCommand::Show { json },
        } => {
            let loaded = load(&LoadOptions::from_process(config))?;
            print_warnings(&loaded);
            if verbose {
                match loaded.source.as_deref() {
                    Some(path) => eprintln!("dsh: конфигурация из {}", path.display()),
                    None => eprintln!("dsh: файл конфигурации не найден, используются дефолты"),
                }
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&loaded.config)?);
            } else {
                print_human(&loaded.config);
            }
            Ok(())
        }
    }
}

/// Напечатать предупреждения загрузки в stderr, не прерывая работу.
fn print_warnings(loaded: &LoadedConfig) {
    for warning in &loaded.warnings {
        eprintln!("dsh: предупреждение: {warning}");
    }
}

/// Человекочитаемый вывод конфигурации: секрет уже замаскирован типом [`Secret`].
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

    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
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
    fn help_lists_config_command() {
        let err = Cli::try_parse_from(["dsh", "--help"]).expect_err("--help завершает разбор");
        assert_eq!(err.kind(), ErrorKind::DisplayHelp);
        let help = err.to_string();
        assert!(help.contains("--config"), "в help нет --config: {help}");
        assert!(help.contains("--verbose"), "в help нет --verbose: {help}");
        assert!(
            help.contains("config"),
            "в help нет подкоманды config: {help}"
        );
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
    fn human_output_masks_secret() {
        let mut config = Config::default();
        config.llm.api_key = dsh_config::Secret::new("sk-0123456789abcdef");
        // Проверяем маску через тот же путь, что и печать: тип не даёт получить исходное значение.
        assert_eq!(config.llm.api_key.masked(), "sk-…cdef");
        assert!(!format!("{:?}", config).contains("0123456789"));
    }
}
