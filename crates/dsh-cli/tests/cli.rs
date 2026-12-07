//! Интеграционные тесты бинаря `dsh`: реальный процесс, реальные коды выхода.
//!
//! Контракт кодов выхода (шапка `src/main.rs`): `0` — успех, `1` — ошибка выполнения,
//! `2` — не реализовано и ошибки разбора аргументов.

use std::path::Path;
use std::process::{Command, Output};

/// Запустить собранный бинарь `dsh` с аргументами.
fn run_dsh(args: &[&str]) -> Output {
    let exe = env!("CARGO_BIN_EXE_dsh");
    assert!(
        Path::new(exe).exists(),
        "cargo должен был собрать бинарь: {exe}"
    );
    Command::new(exe)
        .args(args)
        .output()
        .expect("не удалось запустить бинарь dsh")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn version_prints_crate_version_and_exits_zero() {
    let output = run_dsh(&["--version"]);
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    let text = stdout(&output);
    assert!(
        text.contains(env!("CARGO_PKG_VERSION")),
        "в выводе --version должна быть версия пакета: {text}"
    );
    assert!(text.starts_with("dsh "), "ожидали `dsh <version>`: {text}");
}

#[test]
fn help_exits_zero_and_lists_subcommands_and_flags() {
    let output = run_dsh(&["--help"]);
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    let text = stdout(&output);
    for expected in ["--config", "--verbose", "config"] {
        assert!(text.contains(expected), "в help нет `{expected}`: {text}");
    }
}

#[test]
fn config_show_is_not_implemented_with_exit_code_2() {
    let output = run_dsh(&["config", "show"]);
    assert_eq!(
        output.status.code(),
        Some(2),
        "не реализованная команда должна выходить с кодом 2, stderr: {}",
        stderr(&output)
    );
    let err = stderr(&output);
    assert!(
        err.contains("не реализовано") && err.contains("K-002"),
        "сообщение должно объяснять причину и карточку: {err}"
    );
}

#[test]
fn missing_subcommand_exits_with_code_2() {
    let output = run_dsh(&[]);
    assert_eq!(
        output.status.code(),
        Some(2),
        "без подкоманды ожидали help и код 2, stderr: {}",
        stderr(&output)
    );
}

#[test]
fn global_flags_are_accepted_before_and_after_subcommand() {
    // Глобальные флаги не должны ломать разбор и не должны менять код выхода команды.
    let before = run_dsh(&["--verbose", "--config", "/tmp/dsh.toml", "config", "show"]);
    assert_eq!(before.status.code(), Some(2));

    let after = run_dsh(&["config", "show", "--verbose"]);
    assert_eq!(after.status.code(), Some(2));
}

#[test]
fn unknown_subcommand_exits_with_code_2() {
    let output = run_dsh(&["definitely-not-a-command"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(!stderr(&output).is_empty());
}
