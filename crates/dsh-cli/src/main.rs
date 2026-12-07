//! # dsh — CLI dsh-rust
//!
//! Точка входа пользователя: разбор аргументов (`clap` derive), глобальные флаги
//! (`--config`, `--verbose`) и подкоманды. Ошибки собираются через `anyhow`, коды выхода
//! различают «не реализовано» (2) и обычную ошибку (1).

use std::fmt;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Result;
use clap::{Parser, Subcommand};

/// Код выхода для ошибки выполнения.
const EXIT_FAILURE: u8 = 1;

/// Код выхода для ещё не реализованной возможности (совпадает с кодом ошибок разбора аргументов).
const EXIT_NOT_IMPLEMENTED: u8 = 2;

/// Возможность, запланированная в следующих карточках (K-002 и далее).
#[derive(Debug)]
struct NotImplemented(&'static str);

impl fmt::Display for NotImplemented {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "`{}` не реализовано в этой версии (запланировано в K-002)",
            self.0
        )
    }
}

impl std::error::Error for NotImplemented {}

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
    /// Путь к файлу конфигурации (по умолчанию — стандартные пути, см. K-002).
    #[arg(long, global = true, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Подробный вывод: подробнее логи и диагностика.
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
    Show,
}

/// Выполнить разобранную команду.
///
/// # Errors
///
/// Возвращает ошибку, если команда ещё не реализована или выполнение не удалось.
fn run(cli: Cli) -> Result<()> {
    let Cli {
        config,
        verbose,
        command,
    } = cli;

    if verbose {
        // Диагностика включается в K-002 вместе с `tracing`.
        eprintln!("dsh: verbose-режим включён");
    }
    if let Some(path) = config.as_deref() {
        eprintln!("dsh: конфигурация из {}", path.display());
    }

    match command {
        Command::Config {
            action: ConfigCommand::Show,
        } => Err(NotImplemented("dsh config show").into()),
    }
}

fn main() -> ExitCode {
    // `arg_required_else_help` печатает help и выходит с кодом 2, если подкоманда не указана.
    let cli = Cli::parse();

    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            let code = if err.downcast_ref::<NotImplemented>().is_some() {
                EXIT_NOT_IMPLEMENTED
            } else {
                EXIT_FAILURE
            };
            eprintln!("dsh: {err:#}");
            ExitCode::from(code)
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
                action: ConfigCommand::Show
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
    fn config_show_is_not_implemented_yet() {
        let cli = Cli::try_parse_from(["dsh", "config", "show"]).expect("аргументы валидны");
        let err = run(cli).expect_err("`config show` пока заглушка");
        assert!(
            err.downcast_ref::<NotImplemented>().is_some(),
            "ошибка должна помечаться как NotImplemented, чтобы дать код выхода 2: {err:#}"
        );
        assert!(err.to_string().contains("K-002"));
    }

    #[test]
    fn missing_subcommand_exits_with_code_2() {
        let err = Cli::try_parse_from(["dsh"]).expect_err("без подкоманды — help и ошибка");
        assert_eq!(
            err.kind(),
            ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
        );
    }
}
