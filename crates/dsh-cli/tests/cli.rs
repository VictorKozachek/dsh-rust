//! Интеграционные тесты бинаря `dsh`: реальный процесс, реальные коды выхода.
//!
//! Контракт кодов выхода (шапка `src/main.rs`): `0` — успех, `1` — ошибка выполнения,
//! `2` — ошибки разбора аргументов (печатает `clap`).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Запустить собранный бинарь `dsh` с аргументами.
fn run_dsh(args: &[&str]) -> Output {
    run_dsh_with_env(args, &[])
}

/// Запустить бинарь с дополнительными переменными окружения: `(ключ, значение)`.
fn run_dsh_with_env(args: &[&str], env: &[(&str, &str)]) -> Output {
    let exe = env!("CARGO_BIN_EXE_dsh");
    assert!(
        Path::new(exe).exists(),
        "cargo должен был собрать бинарь: {exe}"
    );
    let mut command = Command::new(exe);
    command.args(args);
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().expect("не удалось запустить бинарь dsh")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Временный файл конфигурации с заданным содержимым.
fn temp_config(body: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    std::fs::write(&path, body).expect("файл записывается");
    (dir, path)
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
fn config_show_prints_effective_config_and_exits_zero() {
    let (_dir, path) = temp_config("[model]\nname = \"deepseek-reasoner\"\n");
    let output = run_dsh(&["--config", path.to_str().expect("utf-8"), "config", "show"]);
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("model.name"), "{text}");
    assert!(text.contains("deepseek-reasoner"), "{text}");
    assert!(text.contains("paths.data_dir"), "{text}");
}

#[test]
fn config_show_json_is_machine_readable_and_masks_key() {
    let (_dir, path) = temp_config("[tools]\nmax_output_bytes = 4096\n");
    let output = run_dsh_with_env(
        &[
            "--config",
            path.to_str().expect("utf-8"),
            "config",
            "show",
            "--json",
        ],
        &[("DSH_RUST_API_KEY", "sk-0123456789abcdef")],
    );
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));

    let text = stdout(&output);
    let parsed: serde_json::Value =
        serde_json::from_str(&text).expect("вывод --json — валидный JSON");
    assert_eq!(parsed["tools"]["max_output_bytes"], 4096);
    assert_eq!(parsed["llm"]["api_key"], "sk-…cdef");
    assert!(
        !text.contains("0123456789"),
        "ключ не должен попадать в JSON: {text}"
    );
}

#[test]
fn config_show_with_missing_explicit_file_exits_1() {
    let dir = tempfile::tempdir().expect("tempdir");
    let missing = dir.path().join("absent.toml");
    let output = run_dsh(&[
        "--config",
        missing.to_str().expect("utf-8"),
        "config",
        "show",
    ]);
    assert_eq!(output.status.code(), Some(1), "stderr: {}", stderr(&output));
    let err = stderr(&output);
    assert!(
        err.contains("не найден"),
        "сообщение должно объяснять отсутствие файла: {err}"
    );
}

#[test]
fn invalid_config_exits_1_with_line_number() {
    let (_dir, path) = temp_config("[model]\nname = \"x\"\nbroken =\n");
    let output = run_dsh(&["--config", path.to_str().expect("utf-8"), "config", "show"]);
    assert_eq!(output.status.code(), Some(1), "stderr: {}", stderr(&output));
    assert!(
        stderr(&output).contains("строка"),
        "ожидали номер строки в ошибке: {}",
        stderr(&output)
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
    let (_dir, path) = temp_config("");
    let path = path.to_str().expect("utf-8");

    let before = run_dsh(&["--verbose", "--config", path, "config", "show"]);
    assert_eq!(before.status.code(), Some(0), "stderr: {}", stderr(&before));

    let after = run_dsh(&["config", "show", "--verbose", "--config", path]);
    assert_eq!(after.status.code(), Some(0), "stderr: {}", stderr(&after));
}

#[test]
fn unknown_subcommand_exits_with_code_2() {
    let output = run_dsh(&["definitely-not-a-command"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(!stderr(&output).is_empty());
}

#[test]
fn run_without_api_key_exits_1_and_explains() {
    let dir = tempfile::tempdir().expect("tempdir");
    let empty = dir.path().join("empty.toml");
    std::fs::write(&empty, "").expect("файл");

    let output = Command::new(env!("CARGO_BIN_EXE_dsh"))
        .args(["--config", empty.to_str().expect("utf-8"), "run", "привет"])
        .env_remove("DSH_RUST_API_KEY")
        .env("DSH_RUST_HOME", dir.path().join("home"))
        .output()
        .expect("запуск бинаря");

    assert_eq!(output.status.code(), Some(1), "stderr: {}", stderr(&output));
    let err = stderr(&output);
    assert!(err.contains("ключ API"), "{err}");
    assert!(err.contains("DSH_RUST_API_KEY"), "{err}");
}

/// Сквозной сценарий: CLI → провайдер → SSE-поток → stdout.
#[tokio::test(flavor = "multi_thread")]
async fn run_streams_model_answer_to_stdout() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    let body = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Демо \"}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"работает\"},\"finish_reason\":\"stop\"}],",
        "\"usage\":{\"prompt_tokens\":4,\"completion_tokens\":2,\"total_tokens\":6}}\n\n",
        "data: [DONE]\n\n",
    );
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .mount(&server)
        .await;

    let dir = tempfile::tempdir().expect("tempdir");
    let config = format!(
        "[llm]\nbase_url = \"{}\"\napi_key = \"test-key\"\n\n[tools]\nworkspace = \"{}\"\n",
        server.uri(),
        dir.path().display()
    );
    let config_path = dir.path().join("config.toml");
    std::fs::write(&config_path, config).expect("конфиг");

    let output = Command::new(env!("CARGO_BIN_EXE_dsh"))
        .args([
            "--config",
            config_path.to_str().expect("utf-8"),
            "run",
            "покажи демо",
        ])
        .env("DSH_RUST_HOME", dir.path().join("home"))
        .output()
        .expect("запуск бинаря");

    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    assert!(
        stdout(&output).contains("Демо работает"),
        "stdout: {}",
        stdout(&output)
    );
}

/// Сквозной сценарий M1: модель просит инструмент, тот читает файл, затем финальный ответ.
#[tokio::test(flavor = "multi_thread")]
async fn run_executes_tool_call_from_stream_and_finishes() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    let tool_body = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",",
        "\"function\":{\"name\":\"read_file\",\"arguments\":\"{\\\"path\\\":\\\"a.txt\\\"}\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}],",
        "\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":5,\"total_tokens\":15}}\n\n",
        "data: [DONE]\n\n",
    );
    let text_body = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"готово\"},\"finish_reason\":\"stop\"}],",
        "\"usage\":{\"prompt_tokens\":20,\"completion_tokens\":3,\"total_tokens\":23}}\n\n",
        "data: [DONE]\n\n",
    );

    // Первый по приоритету матчер: запрос, в котором уже есть tool-результат.
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .and(wiremock::matchers::body_string_contains(
            "\"role\":\"tool\"",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_string(text_body))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_string(tool_body))
        .mount(&server)
        .await;

    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("a.txt"), "содержимое файла\n").expect("файл");
    let config = format!(
        "[llm]\nbase_url = \"{}\"\napi_key = \"test-key\"\n\n[tools]\nworkspace = \"{}\"\n",
        server.uri(),
        dir.path().display()
    );
    let config_path = dir.path().join("config.toml");
    std::fs::write(&config_path, config).expect("конфиг");

    let output = Command::new(env!("CARGO_BIN_EXE_dsh"))
        .args([
            "--config",
            config_path.to_str().expect("utf-8"),
            "run",
            "прочитай a.txt",
        ])
        .env("DSH_RUST_HOME", dir.path().join("home"))
        .output()
        .expect("запуск бинаря");

    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    assert!(
        stdout(&output).contains("готово"),
        "stdout: {}",
        stdout(&output)
    );
    let requests = server.received_requests().await.expect("запросы");
    assert_eq!(requests.len(), 2, "ожидали два шага модели");
    let second = String::from_utf8_lossy(&requests[1].body);
    assert!(
        second.contains("содержимое файла"),
        "во втором запросе должен быть результат инструмента: {second}"
    );
}

/// Подготовить конфиг с мок-сервером и временным домом.
fn setup_workspace(server_uri: &str, dir: &Path) -> PathBuf {
    let config = format!(
        "[llm]\nbase_url = \"{}\"\napi_key = \"test-key\"\n\n[tools]\nworkspace = \"{}\"\n",
        server_uri,
        dir.display()
    );
    let path = dir.join("config.toml");
    std::fs::write(&path, config).expect("конфиг");
    path
}

#[tokio::test(flavor = "multi_thread")]
async fn run_creates_session_and_sessions_lists_it() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    let body = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ответ\"},\"finish_reason\":\"stop\"}],",
        "\"usage\":{\"prompt_tokens\":1,\"completion_tokens\":1,\"total_tokens\":2}}\n\n",
        "data: [DONE]\n\n",
    );
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .mount(&server)
        .await;

    let dir = tempfile::tempdir().expect("tempdir");
    let config = setup_workspace(&server.uri(), dir.path());
    let home = dir.path().join("home");

    let run = Command::new(env!("CARGO_BIN_EXE_dsh"))
        .args([
            "--config",
            config.to_str().expect("utf-8"),
            "run",
            "первый запрос",
        ])
        .env("DSH_RUST_HOME", &home)
        .output()
        .expect("запуск");
    assert_eq!(run.status.code(), Some(0), "stderr: {}", stderr(&run));

    let list = Command::new(env!("CARGO_BIN_EXE_dsh"))
        .args([
            "--config",
            config.to_str().expect("utf-8"),
            "sessions",
            "--json",
        ])
        .env("DSH_RUST_HOME", &home)
        .output()
        .expect("запуск");
    assert_eq!(list.status.code(), Some(0), "stderr: {}", stderr(&list));

    let parsed: serde_json::Value = serde_json::from_str(&stdout(&list)).expect("JSON");
    let sessions = parsed.as_array().expect("массив сессий");
    assert_eq!(sessions.len(), 1, "{parsed}");
    assert!(sessions[0]["last_seq"].as_u64().unwrap_or_default() >= 4);
}

#[tokio::test(flavor = "multi_thread")]
async fn resume_continues_existing_session() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    let body = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ответ\"},\"finish_reason\":\"stop\"}],",
        "\"usage\":{\"prompt_tokens\":1,\"completion_tokens\":1,\"total_tokens\":2}}\n\n",
        "data: [DONE]\n\n",
    );
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .mount(&server)
        .await;

    let dir = tempfile::tempdir().expect("tempdir");
    let config = setup_workspace(&server.uri(), dir.path());
    let home = dir.path().join("home");

    let first = Command::new(env!("CARGO_BIN_EXE_dsh"))
        .args([
            "--config",
            config.to_str().expect("utf-8"),
            "run",
            "первый запрос",
        ])
        .env("DSH_RUST_HOME", &home)
        .output()
        .expect("запуск");
    assert_eq!(first.status.code(), Some(0), "stderr: {}", stderr(&first));

    let list = Command::new(env!("CARGO_BIN_EXE_dsh"))
        .args([
            "--config",
            config.to_str().expect("utf-8"),
            "sessions",
            "--json",
        ])
        .env("DSH_RUST_HOME", &home)
        .output()
        .expect("запуск");
    let parsed: serde_json::Value = serde_json::from_str(&stdout(&list)).expect("JSON");
    let id = parsed[0]["id"].as_str().expect("id сессии").to_owned();

    let resumed = Command::new(env!("CARGO_BIN_EXE_dsh"))
        .args([
            "--config",
            config.to_str().expect("utf-8"),
            "resume",
            &id,
            "второй запрос",
        ])
        .env("DSH_RUST_HOME", &home)
        .output()
        .expect("запуск");
    assert_eq!(
        resumed.status.code(),
        Some(0),
        "stderr: {}",
        stderr(&resumed)
    );

    let list_after = Command::new(env!("CARGO_BIN_EXE_dsh"))
        .args([
            "--config",
            config.to_str().expect("utf-8"),
            "sessions",
            "--json",
        ])
        .env("DSH_RUST_HOME", &home)
        .output()
        .expect("запуск");
    let parsed_after: serde_json::Value = serde_json::from_str(&stdout(&list_after)).expect("JSON");
    assert_eq!(
        parsed_after.as_array().expect("массив").len(),
        1,
        "resume не должен создавать новую сессию"
    );
    assert!(
        parsed_after[0]["last_seq"].as_u64().unwrap_or_default()
            > parsed[0]["last_seq"].as_u64().unwrap_or_default(),
        "в сессии должны появиться новые события"
    );

    // Второй запрос к модели должен содержать историю предыдущего хода.
    let requests = server.received_requests().await.expect("запросы");
    let last_request = String::from_utf8_lossy(&requests.last().expect("запрос").body);
    assert!(
        last_request.contains("первый запрос"),
        "история должна попасть в запрос: {last_request}"
    );
}

/// CLI как клиент протокола: `--remote` работает через демон (здесь — wiremock).
#[tokio::test(flavor = "multi_thread")]
async fn remote_run_streams_events_from_daemon() {
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1/sessions"))
        .and(header("authorization", "Bearer secret"))
        .respond_with(ResponseTemplate::new(201).set_body_json(serde_json::json!({
            "id": "s-1", "model": "m", "lifecycle": "idle", "activity": "idle", "last_seq": 0
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/v1/sessions/s-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": "s-1", "model": "m", "lifecycle": "idle", "activity": "idle", "last_seq": 0
        })))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/v1/sessions/s-1/messages"))
        .respond_with(ResponseTemplate::new(202).set_body_json(serde_json::json!({
            "accepted": true, "session_id": "s-1", "turn_id": "t-1"
        })))
        .mount(&server)
        .await;

    let sse = concat!(
        "id: 1\nevent: turn_started\ndata: {\"seq\":1,\"time\":\"2026-12-08T00:00:00Z\",",
        "\"event\":{\"type\":\"turn_started\",\"turn_id\":\"t-1\"}}\n\n",
        "id: 2\nevent: assistant_message\ndata: {\"seq\":2,\"time\":\"2026-12-08T00:00:01Z\",",
        "\"event\":{\"type\":\"assistant_message\",\"turn_id\":\"t-1\",\"step\":0,",
        "\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"ответ демона\"}]}}}\n\n",
        "id: 3\nevent: turn_finished\ndata: {\"seq\":3,\"time\":\"2026-12-08T00:00:02Z\",",
        "\"event\":{\"type\":\"turn_finished\",\"turn_id\":\"t-1\",\"reason\":\"completed\",",
        "\"usage\":{\"prompt_tokens\":1,\"completion_tokens\":1,\"total_tokens\":2}}}\n\n",
    );
    Mock::given(method("GET"))
        .and(path("/v1/sessions/s-1/events"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(sse),
        )
        .mount(&server)
        .await;

    let dir = tempfile::tempdir().expect("tempdir");
    let output = Command::new(env!("CARGO_BIN_EXE_dsh"))
        .args([
            "run",
            "--remote",
            &server.uri(),
            "--token",
            "secret",
            "привет",
        ])
        .env("DSH_RUST_HOME", dir.path().join("home"))
        .output()
        .expect("запуск");

    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    assert!(
        stdout(&output).contains("ответ демона"),
        "stdout: {}",
        stdout(&output)
    );
    assert!(
        stderr(&output).contains("s-1"),
        "в stderr должен быть id сессии: {}",
        stderr(&output)
    );
}

/// `--remote` для списка сессий.
#[tokio::test(flavor = "multi_thread")]
async fn remote_sessions_lists_from_daemon() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/sessions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "sessions": [
                {"id": "s-1", "model": "m", "lifecycle": "idle", "activity": "done", "last_seq": 7}
            ],
            "count": 1
        })))
        .mount(&server)
        .await;

    let dir = tempfile::tempdir().expect("tempdir");
    let output = Command::new(env!("CARGO_BIN_EXE_dsh"))
        .args([
            "sessions",
            "--remote",
            &server.uri(),
            "--token",
            "secret",
            "--json",
        ])
        .env("DSH_RUST_HOME", dir.path().join("home"))
        .output()
        .expect("запуск");

    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    assert!(stdout(&output).contains("s-1"), "{}", stdout(&output));
}
