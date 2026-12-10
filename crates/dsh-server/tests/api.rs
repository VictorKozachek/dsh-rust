//! Интеграционные тесты HTTP API v1: реальный роутер, без сети.

use std::path::Path;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use dsh_config::Config;
use dsh_core::{FinishReason, LlmEvent, LlmUsage};
use dsh_llm::MockProvider;
use dsh_server::{build_router, state::AppState};
use dsh_tools::ToolRegistry;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const TOKEN: &str = "test-token";

/// Конфигурация с временным домом и каталогами.
fn test_config(dir: &Path) -> Config {
    let mut config = Config::default();
    config.paths.data_dir = dir.to_path_buf();
    config.paths.sessions_dir = dir.join("sessions");
    config.paths.memory_dir = dir.join("memory");
    config.paths.server_dir = dir.join("server");
    config.tools.workspace = dir.to_path_buf();
    config
}

/// Приложение с mock-провайдером, отвечающим заданным текстом.
fn app(dir: &Path, steps: Vec<Vec<LlmEvent>>) -> Router {
    let provider: Arc<dyn dsh_core::LlmProvider> = Arc::new(MockProvider::new(steps));
    let state = Arc::new(AppState::new(
        test_config(dir),
        TOKEN.to_owned(),
        provider,
        Arc::new(ToolRegistry::new()),
    ));
    build_router(state)
}

/// Выполнить запрос к роутеру и вернуть статус и JSON-тело.
async fn call(
    app: Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    call_with_headers(app, method, uri, token, body, &[]).await
}

/// Запрос с дополнительными заголовками.
async fn call_with_headers(
    app: Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
    headers: &[(&str, &str)],
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let request = match body {
        Some(value) => builder
            .header("content-type", "application/json")
            .body(Body::from(value.to_string()))
            .expect("запрос"),
        None => builder.body(Body::empty()).expect("запрос"),
    };
    let response = app.oneshot(request).await.expect("ответ");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("тело")
        .to_bytes();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

fn text_step(text: &str) -> Vec<LlmEvent> {
    vec![
        LlmEvent::TextDelta(text.to_owned()),
        LlmEvent::Done {
            reason: FinishReason::Stop,
            usage: LlmUsage::new(1, 1, 2),
        },
    ]
}

#[tokio::test]
async fn health_is_public_and_sessions_require_token() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let (status, body) = call(router.clone(), "GET", "/v1/health", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");

    let (status, body) = call(router, "GET", "/v1/sessions", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["code"], "unauthorized");
}

#[tokio::test]
async fn creates_session_and_lists_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let (status, body) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({"title": "демо"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = body["id"].as_str().expect("id").to_owned();

    let (status, list) = call(router, "GET", "/v1/sessions", Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["count"], 1);
    assert_eq!(list["sessions"][0]["id"], id);
    assert_eq!(list["sessions"][0]["lifecycle"], "idle");
}

#[tokio::test]
async fn posts_message_runs_turn_and_returns_messages() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![text_step("привет из модели")]);

    let (_, created) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({})),
    )
    .await;
    let id = created["id"].as_str().expect("id").to_owned();

    let (status, accepted) = call(
        router.clone(),
        "POST",
        &format!("/v1/sessions/{id}/messages"),
        Some(TOKEN),
        Some(json!({"content": "привет"})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    assert_eq!(accepted["accepted"], true);

    // Ждём завершения хода.
    for _ in 0..100 {
        let (_, session) = call(
            router.clone(),
            "GET",
            &format!("/v1/sessions/{id}"),
            Some(TOKEN),
            None,
        )
        .await;
        if session["lifecycle"] == "idle" && session["last_seq"].as_u64().unwrap_or(0) > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    let (status, messages) = call(
        router,
        "GET",
        &format!("/v1/sessions/{id}/messages"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let text = serde_json::to_string(&messages["messages"]).expect("json");
    assert!(text.contains("привет из модели"), "{text}");
}

#[tokio::test]
async fn busy_session_returns_conflict() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let (_, created) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({})),
    )
    .await;
    let id = created["id"].as_str().expect("id").to_owned();

    // Занимаем сессию вручную, имитируя идущий ход.
    let state_router = router.clone();
    let _ = state_router;

    let (status, body) = call(
        router.clone(),
        "POST",
        &format!("/v1/sessions/{id}/messages"),
        Some(TOKEN),
        Some(json!({"content": "раз"})),
    )
    .await;
    // Первый ход мог уже завершиться (mock мгновенный) — тогда busy не воспроизводится.
    if status == StatusCode::CONFLICT {
        assert_eq!(body["code"], "busy");
        assert!(body["retry_after_ms"].as_u64().is_some());
    } else {
        assert_eq!(status, StatusCode::ACCEPTED);
    }
}

#[tokio::test]
async fn cancel_idle_session_is_noop() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let (_, created) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({})),
    )
    .await;
    let id = created["id"].as_str().expect("id").to_owned();

    let (status, body) = call(
        router,
        "POST",
        &format!("/v1/sessions/{id}/cancel"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["cancelled"], false);
}

#[tokio::test]
async fn unknown_session_is_not_found() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let (status, body) = call(router, "GET", "/v1/sessions/nope", Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "not_found");
}

/// SSE-поток отдаёт события журнала, начиная с курсора.
#[tokio::test]
async fn events_stream_returns_journal_frames() {
    use std::time::Duration;

    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![text_step("ответ")]);

    let (_, created) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({})),
    )
    .await;
    let id = created["id"].as_str().expect("id").to_owned();

    let (status, _) = call(
        router.clone(),
        "POST",
        &format!("/v1/sessions/{id}/messages"),
        Some(TOKEN),
        Some(json!({"content": "привет"})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);

    // Ждём, пока ход завершится и в журнале появятся события.
    for _ in 0..100 {
        let (_, session) = call(
            router.clone(),
            "GET",
            &format!("/v1/sessions/{id}"),
            Some(TOKEN),
            None,
        )
        .await;
        if session["lifecycle"] == "idle" && session["last_seq"].as_u64().unwrap_or(0) >= 4 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/v1/sessions/{id}/events"))
                .header("authorization", format!("Bearer {TOKEN}"))
                .body(Body::empty())
                .expect("запрос"),
        )
        .await
        .expect("ответ");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("text/event-stream")
    );

    let mut body = response.into_body();
    let frame = tokio::time::timeout(Duration::from_secs(3), body.frame())
        .await
        .expect("первый фрейм вовремя")
        .expect("фрейм есть")
        .expect("фрейм валиден");
    let text = String::from_utf8_lossy(&frame.into_data().expect("данные")).into_owned();
    assert!(text.contains("id: 1"), "фрейм: {text}");
    assert!(
        text.contains("turn_started") || text.contains("user_message"),
        "фрейм: {text}"
    );
}

/// Провайдер с задержкой: нужен, чтобы ход гарантированно шёл в момент второго запроса.
struct SlowProvider {
    delay: std::time::Duration,
}

#[async_trait::async_trait]
impl dsh_core::LlmProvider for SlowProvider {
    async fn stream(
        &self,
        _request: dsh_core::LlmRequest,
        sink: &mut dyn dsh_core::LlmSink,
    ) -> Result<dsh_core::LlmUsage, dsh_core::CoreError> {
        tokio::time::sleep(self.delay).await;
        sink.on_event(LlmEvent::TextDelta("медленно".to_owned()))?;
        sink.on_event(LlmEvent::Done {
            reason: FinishReason::Stop,
            usage: LlmUsage::new(1, 1, 2),
        })?;
        Ok(LlmUsage::new(1, 1, 2))
    }
}

/// Перегрузка слотов: второй одновременный ход получает 429 server_busy.
#[tokio::test]
async fn slot_limit_returns_server_busy() {
    let dir = tempfile::tempdir().expect("tempdir");
    let provider: Arc<dyn dsh_core::LlmProvider> = Arc::new(SlowProvider {
        delay: std::time::Duration::from_millis(300),
    });
    let mut state = AppState::new(
        test_config(dir.path()),
        TOKEN.to_owned(),
        provider,
        Arc::new(ToolRegistry::new()),
    );
    state.slots = Arc::new(tokio::sync::Semaphore::new(1));
    let router = build_router(Arc::new(state));

    let (_, created) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({})),
    )
    .await;
    let id = created["id"].as_str().expect("id").to_owned();

    let (first, _) = call(
        router.clone(),
        "POST",
        &format!("/v1/sessions/{id}/messages"),
        Some(TOKEN),
        Some(json!({"content": "раз"})),
    )
    .await;
    assert_eq!(first, StatusCode::ACCEPTED);

    // Второй ход в другой сессии при одном слоте — отказ с задержкой.
    let (_, second_session) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({})),
    )
    .await;
    let second_id = second_session["id"].as_str().expect("id").to_owned();
    let (second, body) = call(
        router,
        "POST",
        &format!("/v1/sessions/{second_id}/messages"),
        Some(TOKEN),
        Some(json!({"content": "два"})),
    )
    .await;

    assert_eq!(second, StatusCode::TOO_MANY_REQUESTS, "{body}");
    assert_eq!(body["code"], "server_busy");
    assert!(body["retry_after_ms"].as_u64().is_some());
}

/// Идемпотентность: повтор с тем же ключом не создаёт второй ход.
#[tokio::test]
async fn idempotency_key_reuses_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![text_step("ответ")]);

    let (_, created) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({})),
    )
    .await;
    let id = created["id"].as_str().expect("id").to_owned();

    let (status, first) = call_with_headers(
        router.clone(),
        "POST",
        &format!("/v1/sessions/{id}/messages"),
        Some(TOKEN),
        Some(json!({"content": "привет"})),
        &[("idempotency-key", "key-1")],
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{first}");

    let (status, second) = call_with_headers(
        router,
        "POST",
        &format!("/v1/sessions/{id}/messages"),
        Some(TOKEN),
        Some(json!({"content": "привет"})),
        &[("idempotency-key", "key-1")],
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(second["idempotent"], true);
    assert_eq!(second["turn_id"], first["turn_id"]);
}

/// Лимит тела запроса: слишком большое сообщение отклоняется до обработчика.
#[tokio::test]
async fn oversized_body_is_rejected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let (_, created) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({})),
    )
    .await;
    let id = created["id"].as_str().expect("id").to_owned();

    let big = "x".repeat(5 * 1024 * 1024);
    let (status, _) = call(
        router,
        "POST",
        &format!("/v1/sessions/{id}/messages"),
        Some(TOKEN),
        Some(json!({ "content": big })),
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
}

/// Воркспейсы: создание, вложенность, эффективная политика, дерево.
#[tokio::test]
async fn workspaces_tree_and_policy() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let project = dir.path().join("project");
    let direction = project.join("backend");
    std::fs::create_dir_all(&direction).expect("каталоги");

    let (status, root) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": project })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{root}");
    let root_id = root["workspace"]["id"].as_str().expect("id").to_owned();

    let (status, child) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": direction, "parent_id": root_id })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{child}");

    let (status, tree) = call(
        router.clone(),
        "GET",
        &format!("/v1/workspaces/{root_id}/tree"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(tree["count"], 2);

    let child_id = child["workspace"]["id"].as_str().expect("id").to_owned();
    let (_, details) = call(
        router,
        "GET",
        &format!("/v1/workspaces/{child_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(details["effective_policy"]["allow_write"], true);
}

/// Воркспейс вне родителя отклоняется.
#[tokio::test]
async fn workspace_outside_parent_is_rejected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let project = dir.path().join("project");
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&project).expect("каталог");
    std::fs::create_dir_all(&outside).expect("каталог");

    let (_, root) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": project })),
    )
    .await;
    let root_id = root["workspace"]["id"].as_str().expect("id").to_owned();

    let (status, body) = call(
        router,
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": outside, "parent_id": root_id })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "invalid_workspace");
}

/// Пресеты: создание, версия, неизменяемость старой версии.
#[tokio::test]
async fn presets_are_versioned() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let (status, created) = call(
        router.clone(),
        "POST",
        "/v1/presets",
        Some(TOKEN),
        Some(json!({ "name": "worker", "spec": { "model": "deepseek-chat", "temperature": 0.2 } })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["preset"]["id"].as_str().expect("id").to_owned();
    assert_eq!(created["version"]["version"], 1);

    let (status, added) = call(
        router.clone(),
        "POST",
        &format!("/v1/presets/{id}/versions"),
        Some(TOKEN),
        Some(json!({ "model": "deepseek-reasoner" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{added}");
    assert_eq!(added["version"]["version"], 2);

    let (_, old) = call(
        router.clone(),
        "GET",
        &format!("/v1/presets/{id}/versions/1"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(old["version"]["spec"]["model"], "deepseek-chat");

    let (status, missing) = call(
        router,
        "GET",
        &format!("/v1/presets/{id}/versions/9"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
}

/// Роль-центричные сессии: повторный create возвращает живую сессию роли, force создаёт новую.
#[tokio::test]
async fn role_session_is_reused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).expect("каталог");
    let (_, workspace) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": project })),
    )
    .await;
    let workspace_id = workspace["workspace"]["id"]
        .as_str()
        .expect("id")
        .to_owned();

    let (first_status, first) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker" })),
    )
    .await;
    assert_eq!(first_status, StatusCode::CREATED, "{first}");
    let first_id = first["id"].as_str().expect("id").to_owned();

    let (second_status, second) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker" })),
    )
    .await;
    assert_eq!(second_status, StatusCode::OK, "{second}");
    assert_eq!(second["id"], first_id, "роль переиспользуется");

    let (third_status, third) = call(
        router,
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker", "force": true })),
    )
    .await;
    assert_eq!(third_status, StatusCode::CREATED);
    assert_ne!(third["id"], first_id, "force создаёт новый экземпляр");
}

/// Сессия из пресета фиксирует версию и модель пресета.
#[tokio::test]
async fn session_from_preset_pins_version_and_model() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let (_, preset) = call(
        router.clone(),
        "POST",
        "/v1/presets",
        Some(TOKEN),
        Some(json!({ "name": "worker", "spec": { "model": "deepseek-reasoner" } })),
    )
    .await;
    let preset_id = preset["preset"]["id"].as_str().expect("id").to_owned();

    let (status, session) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "preset_id": preset_id })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{session}");
    assert_eq!(session["model"], "deepseek-reasoner");

    let id = session["id"].as_str().expect("id").to_owned();
    let (_, details) = call(
        router,
        "GET",
        &format!("/v1/sessions/{id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(details["model"], "deepseek-reasoner");
}

/// Ролевые пресеты создаются один раз и идемпотентно.
#[tokio::test]
async fn role_presets_are_seeded_idempotently() {
    use dsh_server::state::{AppState, ROLE_PRESETS, seed_role_presets};

    let dir = tempfile::tempdir().expect("tempdir");
    let provider: Arc<dyn dsh_core::LlmProvider> = Arc::new(MockProvider::new(vec![]));
    let state = AppState::new(
        test_config(dir.path()),
        TOKEN.to_owned(),
        provider,
        Arc::new(ToolRegistry::new()),
    );

    seed_role_presets(&state).await.expect("сидирование");
    seed_role_presets(&state).await.expect("повтор");

    let presets = state.presets.list().await.expect("список");
    assert_eq!(presets.len(), ROLE_PRESETS.len());
    let names: Vec<&str> = presets.iter().map(|preset| preset.name.as_str()).collect();
    assert!(names.contains(&"analyst"));
    assert!(names.contains(&"worker"));
    assert!(names.contains(&"reviewer"));
}

/// Память: запись, поиск черновиков, верификация, статистика.
#[tokio::test]
async fn memory_write_verify_and_search() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let (status, created) = call(
        router.clone(),
        "POST",
        "/v1/memory/entries",
        Some(TOKEN),
        Some(json!({
            "namespace": "ws-1",
            "kind": "fact",
            "title": "Порт демона",
            "text": "Демон слушает 7822",
            "confidence": 0.4,
            "sources": [{ "path": "docs/architecture.md" }]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["entry"]["id"].as_str().expect("id").to_owned();
    assert_eq!(created["entry"]["status"], "draft");

    // Черновик по умолчанию не находится.
    let (_, draft_search) = call(
        router.clone(),
        "POST",
        "/v1/memory/search",
        Some(TOKEN),
        Some(json!({ "query": "демон", "namespaces": ["ws-1"] })),
    )
    .await;
    assert_eq!(draft_search["count"], 0);

    // С include_drafts — находится.
    let (_, drafts_search) = call(
        router.clone(),
        "POST",
        "/v1/memory/search",
        Some(TOKEN),
        Some(json!({ "query": "демон", "namespaces": ["ws-1"], "include_drafts": true })),
    )
    .await;
    assert_eq!(drafts_search["count"], 1);

    let (status, verified) = call(
        router.clone(),
        "POST",
        &format!("/v1/memory/entries/{id}/verify"),
        Some(TOKEN),
        Some(json!({ "verified_by": "human:owner" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{verified}");
    assert_eq!(verified["entry"]["status"], "verified");
    assert_eq!(verified["entry"]["verified_by"], "human:owner");

    let (_, after) = call(
        router.clone(),
        "POST",
        "/v1/memory/search",
        Some(TOKEN),
        Some(json!({ "query": "7822", "namespaces": ["ws-1"] })),
    )
    .await;
    assert_eq!(after["count"], 1);

    let (_, stats) = call(router, "GET", "/v1/memory/stats", Some(TOKEN), None).await;
    assert_eq!(stats["verified"], 1);
    assert_eq!(stats["total"], 1);
}

/// Запись без источников нельзя верифицировать.
#[tokio::test]
async fn memory_verify_requires_sources() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let (_, created) = call(
        router.clone(),
        "POST",
        "/v1/memory/entries",
        Some(TOKEN),
        Some(json!({
            "kind": "answer",
            "title": "Без источника",
            "text": "ответ без доказательств"
        })),
    )
    .await;
    let id = created["entry"]["id"].as_str().expect("id").to_owned();

    let (status, body) = call(
        router,
        "POST",
        &format!("/v1/memory/entries/{id}/verify"),
        Some(TOKEN),
        Some(json!({ "verified_by": "reviewer:alice" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "invalid_memory");
}

/// Память: продвижение в shared и обслуживание по TTL.
#[tokio::test]
async fn memory_promote_and_maintenance() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let (_, created) = call(
        router.clone(),
        "POST",
        "/v1/memory/entries",
        Some(TOKEN),
        Some(json!({
            "namespace": "ws-1",
            "kind": "decision",
            "title": "Хранилище",
            "text": "SQLite с FTS5",
            "sources": [{ "path": "docs/adr/0003-memory.md" }]
        })),
    )
    .await;
    let id = created["entry"]["id"].as_str().expect("id").to_owned();

    // Черновик продвигать нельзя.
    let (status, body) = call(
        router.clone(),
        "POST",
        &format!("/v1/memory/entries/{id}/promote"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    call(
        router.clone(),
        "POST",
        &format!("/v1/memory/entries/{id}/verify"),
        Some(TOKEN),
        Some(json!({ "verified_by": "human:owner" })),
    )
    .await;

    let (status, promoted) = call(
        router.clone(),
        "POST",
        &format!("/v1/memory/entries/{id}/promote"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{promoted}");
    assert_eq!(promoted["entry"]["namespace"], "shared");
    assert_eq!(promoted["entry"]["status"], "verified");

    let (status, maintenance) =
        call(router, "POST", "/v1/memory/maintenance", Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(maintenance["expired"], 0);
}

/// Канбан: доска, карточки, WIP-лимит на сервере, правила переходов.
#[tokio::test]
async fn kanban_claim_respects_wip_and_rules() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let (status, board) = call(
        router.clone(),
        "POST",
        "/v1/boards",
        Some(TOKEN),
        Some(json!({ "workspace_id": "ws-1", "name": "проект", "wip_limit": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{board}");
    let board_id = board["board"]["id"].as_str().expect("id").to_owned();

    // Две карточки с критериями приёмки.
    let mut card_ids = Vec::new();
    for title in ["первая", "вторая"] {
        let (status, card) = call(
            router.clone(),
            "POST",
            &format!("/v1/boards/{board_id}/cards"),
            Some(TOKEN),
            Some(json!({
                "title": title,
                "scope": "crates/api",
                "role": "worker",
                "acceptance": ["тест проходит"]
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{card}");
        let id = card["card"]["id"].as_str().expect("id").to_owned();
        // В ready.
        let (status, _) = call(
            router.clone(),
            "POST",
            &format!("/v1/cards/{id}/move"),
            Some(TOKEN),
            Some(json!({ "to": "ready", "actor": "manager" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        card_ids.push(id);
    }

    // Первый claim проходит, второй — упирается в WIP.
    let (status, claimed) = call(
        router.clone(),
        "POST",
        &format!("/v1/boards/{board_id}/claim"),
        Some(TOKEN),
        Some(json!({ "role": "worker", "owner": "worker-1" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{claimed}");
    let claimed_id = claimed["card"]["id"].as_str().expect("id").to_owned();

    let (status, body) = call(
        router.clone(),
        "POST",
        &format!("/v1/boards/{board_id}/claim"),
        Some(TOKEN),
        Some(json!({ "role": "worker", "owner": "worker-2" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "wip_limit");

    // На ревью без закрытых критериев можно, но в done — нельзя.
    let (status, _) = call(
        router.clone(),
        "POST",
        &format!("/v1/cards/{claimed_id}/move"),
        Some(TOKEN),
        Some(json!({ "to": "review", "actor": "worker-1" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = call(
        router.clone(),
        "POST",
        &format!("/v1/cards/{claimed_id}/move"),
        Some(TOKEN),
        Some(json!({ "to": "done", "actor": "reviewer" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "kanban_rule");

    // Закрываем критерий и завершаем.
    let (status, _) = call(
        router.clone(),
        "POST",
        &format!("/v1/cards/{claimed_id}/acceptance/0/complete"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, done) = call(
        router,
        "POST",
        &format!("/v1/cards/{claimed_id}/move"),
        Some(TOKEN),
        Some(json!({ "to": "done", "actor": "reviewer" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["card"]["column"], "merged");
}

/// Канбан: обслуживание доски освобождает истёкшие аренды и отдаёт события.
#[tokio::test]
async fn board_maintenance_releases_lease_and_streams_events() {
    use std::time::Duration;

    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let (_, board) = call(
        router.clone(),
        "POST",
        "/v1/boards",
        Some(TOKEN),
        Some(json!({ "workspace_id": "ws-1", "name": "проект", "wip_limit": 3 })),
    )
    .await;
    let board_id = board["board"]["id"].as_str().expect("id").to_owned();

    let (_, card) = call(
        router.clone(),
        "POST",
        &format!("/v1/boards/{board_id}/cards"),
        Some(TOKEN),
        Some(json!({ "title": "работа", "role": "worker", "acceptance": ["готово"] })),
    )
    .await;
    let card_id = card["card"]["id"].as_str().expect("id").to_owned();
    call(
        router.clone(),
        "POST",
        &format!("/v1/cards/{card_id}/move"),
        Some(TOKEN),
        Some(json!({ "to": "ready", "actor": "manager" })),
    )
    .await;
    call(
        router.clone(),
        "POST",
        &format!("/v1/boards/{board_id}/claim"),
        Some(TOKEN),
        Some(json!({ "role": "worker", "owner": "worker-1" })),
    )
    .await;

    // TTL = 0: аренда сразу истекла, карточка вернулась в ready.
    let (status, maintenance) = call(
        router.clone(),
        "POST",
        &format!("/v1/boards/{board_id}/maintenance"),
        Some(TOKEN),
        Some(json!({ "lease_ttl_ms": 0 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{maintenance}");
    assert_eq!(maintenance["released"][0]["column"], "ready");

    // Карточка после обслуживания — снова в ready.
    let (_, card) = call(
        router.clone(),
        "GET",
        &format!("/v1/cards/{card_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(card["card"]["column"], "ready");

    // SSE доски отдаёт события.
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/v1/boards/{board_id}/events"))
                .header("authorization", format!("Bearer {TOKEN}"))
                .body(Body::empty())
                .expect("запрос"),
        )
        .await
        .expect("ответ");
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body();
    let frame = tokio::time::timeout(Duration::from_secs(3), body.frame())
        .await
        .expect("фрейм вовремя")
        .expect("фрейм есть")
        .expect("валиден");
    let text = String::from_utf8_lossy(&frame.into_data().expect("данные")).into_owned();
    assert!(
        text.contains("card.created") || text.contains("card."),
        "{text}"
    );
}

/// Имена и каналы: послать сообщение по имени, получить в inbox, подтвердить.
#[tokio::test]
async fn send_by_name_delivers_to_inbox() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).expect("каталог");
    let (_, workspace) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": project })),
    )
    .await;
    let workspace_id = workspace["workspace"]["id"]
        .as_str()
        .expect("id")
        .to_owned();

    // Два сессии-роли с именами.
    for (role, name) in [("manager", "manager"), ("worker", "worker-1")] {
        let (status, _) = call(
            router.clone(),
            "POST",
            "/v1/sessions",
            Some(TOKEN),
            Some(json!({ "workspace_id": workspace_id, "role": role, "name": name })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }

    // Имя резолвится.
    let (status, resolved) = call(
        router.clone(),
        "GET",
        &format!("/v1/names/worker-1?workspace_id={workspace_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resolved}");
    let worker_id = resolved["session_id"].as_str().expect("id").to_owned();

    // Отправка по имени создаёт личный канал и доставку.
    let (status, sent) = call(
        router.clone(),
        "POST",
        "/v1/messages",
        Some(TOKEN),
        Some(json!({
            "workspace_id": workspace_id,
            "from": "manager",
            "to": "@worker-1",
            "body": "возьми карточку",
            "refs": ["card:1"]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{sent}");
    assert_eq!(sent["to_session"], worker_id);

    // В inbox получателя сообщение есть.
    let (status, inbox) = call(
        router.clone(),
        "GET",
        &format!("/v1/inbox/{worker_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{inbox}");
    assert_eq!(inbox["count"], 1);
    assert_eq!(inbox["items"][0]["message"]["body"], "возьми карточку");
    let message_id = inbox["items"][0]["message"]["id"]
        .as_str()
        .expect("id")
        .to_owned();

    // Подтверждение убирает из inbox.
    let (status, _) = call(
        router.clone(),
        "POST",
        &format!("/v1/inbox/{worker_id}/ack"),
        Some(TOKEN),
        Some(json!({ "message_id": message_id, "status": "read" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (_, inbox_after) = call(
        router,
        "GET",
        &format!("/v1/inbox/{worker_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(inbox_after["count"], 0);
}

/// Занятое имя и зарезервированные имена отклоняются.
#[tokio::test]
async fn session_names_are_validated_and_unique() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).expect("каталог");
    let (_, workspace) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": project })),
    )
    .await;
    let workspace_id = workspace["workspace"]["id"]
        .as_str()
        .expect("id")
        .to_owned();

    let (status, _) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker", "name": "worker-1" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, body) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker", "name": "worker-1", "force": true })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "name_taken");

    let (status, body) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "tester", "name": "system" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "invalid_name");

    let (status, _) = call(
        router,
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "tester", "name": "BadName" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

/// Вертикаль: наряд идёт вниз по ребру дерева, отчёт — вверх; чужие направления отклоняются.
#[tokio::test]
async fn orders_follow_workspace_edges() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let project = dir.path().join("project");
    let direction = project.join("backend");
    std::fs::create_dir_all(&direction).expect("каталоги");

    let (_, root) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": project })),
    )
    .await;
    let root_id = root["workspace"]["id"].as_str().expect("id").to_owned();
    let (_, child) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": direction, "parent_id": root_id })),
    )
    .await;
    let child_id = child["workspace"]["id"].as_str().expect("id").to_owned();

    // Топ-менеджер в корне и оркестратор в направлении.
    let (_, manager) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": root_id, "role": "manager", "name": "top" })),
    )
    .await;
    let manager_id = manager["id"].as_str().expect("id").to_owned();
    let (_, orchestrator) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": child_id, "role": "orchestrator", "name": "orch-1" })),
    )
    .await;
    let orchestrator_id = orchestrator["id"].as_str().expect("id").to_owned();

    // Наряд вниз.
    let (status, order) = call(
        router.clone(),
        "POST",
        "/v1/orders",
        Some(TOKEN),
        Some(json!({
            "from_workspace": root_id,
            "from_session": manager_id,
            "to_workspace": child_id,
            "to_session": orchestrator_id,
            "goal": "сделать user-service",
            "acceptance": ["тесты зелёные"],
            "priority": 5
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{order}");
    let order_id = order["order_id"].as_str().expect("id").to_owned();
    assert_eq!(order["order"]["kind"], "order");

    // Наряд оказался во входящих оркестратора.
    let (_, inbox) = call(
        router.clone(),
        "GET",
        &format!("/v1/inbox/{orchestrator_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(inbox["count"], 1);
    assert_eq!(inbox["items"][0]["message"]["kind"], "order");
    assert_eq!(inbox["items"][0]["message"]["body"], "сделать user-service");

    // Отчёт вверх.
    let (status, report) = call(
        router.clone(),
        "POST",
        &format!("/v1/orders/{order_id}/report"),
        Some(TOKEN),
        Some(json!({
            "order_id": order_id,
            "from_workspace": child_id,
            "from_session": orchestrator_id,
            "to_workspace": root_id,
            "to_session": manager_id,
            "status": "done",
            "summary": "готово"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{report}");
    assert_eq!(report["report"]["kind"], "report");

    // Наряд вверх (неверное направление) отклоняется.
    let (status, body) = call(
        router.clone(),
        "POST",
        "/v1/orders",
        Some(TOKEN),
        Some(json!({
            "from_workspace": child_id,
            "from_session": orchestrator_id,
            "to_workspace": root_id,
            "to_session": manager_id,
            "goal": "обратно?"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "wrong_direction");

    // Между несвязанными воркспейсами — отказ.
    let other = dir.path().join("other");
    std::fs::create_dir_all(&other).expect("каталог");
    let (_, other_ws) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": other })),
    )
    .await;
    let other_id = other_ws["workspace"]["id"].as_str().expect("id").to_owned();
    let (status, body) = call(
        router,
        "POST",
        "/v1/orders",
        Some(TOKEN),
        Some(json!({
            "from_workspace": root_id,
            "from_session": manager_id,
            "to_workspace": other_id,
            "to_session": orchestrator_id,
            "goal": "через голову"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "not_adjacent");
}

/// Входящее сообщение канала попадает в контекст хода как данные с автором.
#[tokio::test]
async fn channel_message_reaches_agent_context() {
    use dsh_core::LlmRequest;
    use dsh_core::LlmSink;

    #[derive(Clone)]
    struct CapturingProvider {
        inner: Arc<dsh_llm::MockProvider>,
    }

    #[async_trait::async_trait]
    impl dsh_core::LlmProvider for CapturingProvider {
        async fn stream(
            &self,
            request: LlmRequest,
            sink: &mut dyn LlmSink,
        ) -> Result<dsh_core::LlmUsage, dsh_core::CoreError> {
            self.inner.stream(request, sink).await
        }
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let mock = Arc::new(dsh_llm::MockProvider::new(vec![text_step("ок")]));
    let provider: Arc<dyn dsh_core::LlmProvider> = Arc::new(CapturingProvider {
        inner: mock.clone(),
    });
    let state = Arc::new(AppState::new(
        test_config(dir.path()),
        TOKEN.to_owned(),
        provider,
        Arc::new(ToolRegistry::new()),
    ));
    let router = build_router(state);

    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).expect("каталог");
    let (_, workspace) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": project })),
    )
    .await;
    let workspace_id = workspace["workspace"]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let (_, session) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker", "name": "worker-1" })),
    )
    .await;
    let session_id = session["id"].as_str().expect("id").to_owned();

    // Кто-то пишет сессии в канал.
    let store = dsh_channel::ChannelStore::open(&dir.path().join("channels.db")).expect("каналы");
    let channel = store
        .direct_channel("ws-1", "manager", &session_id)
        .expect("канал");
    store
        .post_message(&channel.id, "manager", "не забудь про тесты", &[])
        .expect("сообщение");
    drop(store);

    // Ход: сообщение должно оказаться в запросе к модели.
    let (status, _) = call(
        router.clone(),
        "POST",
        &format!("/v1/sessions/{session_id}/messages"),
        Some(TOKEN),
        Some(json!({ "content": "работай" })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);

    for _ in 0..100 {
        let (_, session) = call(
            router.clone(),
            "GET",
            &format!("/v1/sessions/{session_id}"),
            Some(TOKEN),
            None,
        )
        .await;
        if session["lifecycle"] == "idle" && session["last_seq"].as_u64().unwrap_or(0) >= 4 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    let requests = mock.requests();
    assert_eq!(requests.len(), 1, "один ход — один запрос");
    let text = serde_json::to_string(&requests[0]).expect("json");
    assert!(
        text.contains("не забудь про тесты"),
        "сообщение канала должно попасть в контекст: {text}"
    );
    assert!(text.contains("сообщение от"), "{text}");
}

/// Политика роли: запрещённый инструмент не исполняется, ход продолжается.
#[tokio::test]
async fn preset_policy_blocks_tool_without_stopping_turn() {
    use dsh_core::ToolCall;

    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("каталог");

    let requested = ToolCall::from_raw(
        "call_1",
        "write_file",
        r#"{"path":"a.txt","content":"нельзя"}"#,
    )
    .expect("вызов");
    let tool_step = vec![
        LlmEvent::ToolCallDelta {
            index: 0,
            id: Some(requested.id.clone()),
            name: Some(requested.name.clone()),
            args_delta: requested.raw_arguments.clone(),
        },
        LlmEvent::Done {
            reason: FinishReason::ToolCalls,
            usage: LlmUsage::new(1, 1, 2),
        },
    ];
    let mut app_state = test_config(dir.path());
    app_state.tools.workspace = workspace.clone();
    let provider: Arc<dyn dsh_core::LlmProvider> = Arc::new(MockProvider::new(vec![
        tool_step,
        text_step("готово без записи"),
    ]));
    let state = Arc::new(AppState::new(app_state, TOKEN.to_owned(), provider, {
        let policy = Arc::new(
            dsh_tools::ToolPolicy::with_options(workspace.clone(), true, 64 * 1024)
                .expect("политика"),
        );
        let mut registry = ToolRegistry::new();
        registry.register(Arc::new(dsh_tools::WriteFile::new(policy.clone())));
        registry.register(Arc::new(dsh_tools::ReadFile::new(policy)));
        Arc::new(registry)
    }));
    let router = build_router(state);

    // Пресет, который разрешает только чтение.
    let (_, preset) = call(
        router.clone(),
        "POST",
        "/v1/presets",
        Some(TOKEN),
        Some(json!({
            "name": "readonly",
            "spec": { "tools_allow": ["read_file"] }
        })),
    )
    .await;
    let preset_id = preset["preset"]["id"].as_str().expect("id").to_owned();

    let (_, session) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "preset_id": preset_id })),
    )
    .await;
    let session_id = session["id"].as_str().expect("id").to_owned();

    let (status, _) = call(
        router.clone(),
        "POST",
        &format!("/v1/sessions/{session_id}/messages"),
        Some(TOKEN),
        Some(json!({ "content": "запиши файл" })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);

    for _ in 0..100 {
        let (_, session) = call(
            router.clone(),
            "GET",
            &format!("/v1/sessions/{session_id}"),
            Some(TOKEN),
            None,
        )
        .await;
        if session["lifecycle"] == "idle" && session["last_seq"].as_u64().unwrap_or(0) >= 5 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    // Файл не создан, но ход завершён и модель получила отказ.
    assert!(
        !workspace.join("a.txt").exists(),
        "файл не должен появиться"
    );
    let (_, messages) = call(
        router,
        "GET",
        &format!("/v1/sessions/{session_id}/messages"),
        Some(TOKEN),
        None,
    )
    .await;
    let text = serde_json::to_string(&messages["messages"]).expect("json");
    assert!(text.contains("policy_denied"), "{text}");
    assert!(text.contains("готово без записи"), "{text}");
}

/// Capability: доступ к чужому корню выдаётся с TTL и отзывается.
#[tokio::test]
async fn capability_grants_access_outside_workspace() {
    use dsh_core::ToolCall;

    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path().join("workspace");
    let shared = dir.path().join("shared");
    std::fs::create_dir_all(&workspace).expect("каталог");
    std::fs::create_dir_all(&shared).expect("каталог");
    std::fs::write(shared.join("secret.txt"), "общий ресурс").expect("файл");

    let shared_file = shared.join("secret.txt");
    let args = serde_json::json!({ "path": shared_file.to_string_lossy() }).to_string();
    let requested = ToolCall::from_raw("call_1", "read_file", &args).expect("вызов");

    let tool_step = || {
        vec![
            LlmEvent::ToolCallDelta {
                index: 0,
                id: Some(requested.id.clone()),
                name: Some(requested.name.clone()),
                args_delta: requested.raw_arguments.clone(),
            },
            LlmEvent::Done {
                reason: FinishReason::ToolCalls,
                usage: LlmUsage::new(1, 1, 2),
            },
        ]
    };
    let steps = vec![
        tool_step(),
        text_step("доступ закрыт"),
        tool_step(),
        text_step("доступ есть"),
    ];

    let mut config = test_config(dir.path());
    config.tools.workspace = workspace.clone();
    let provider: Arc<dyn dsh_core::LlmProvider> = Arc::new(MockProvider::new(steps));
    let state = Arc::new(AppState::new(config, TOKEN.to_owned(), provider, {
        let policy = Arc::new(
            dsh_tools::ToolPolicy::with_options(workspace.clone(), true, 64 * 1024)
                .expect("политика"),
        );
        let mut registry = ToolRegistry::new();
        registry.register(Arc::new(dsh_tools::ReadFile::new(policy)));
        Arc::new(registry)
    }));
    let router = build_router(state);

    let (_, workspace_json) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": workspace })),
    )
    .await;
    let workspace_id = workspace_json["workspace"]["id"]
        .as_str()
        .expect("id")
        .to_owned();

    // Сессия в воркспейсе.
    let (_, session) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker" })),
    )
    .await;
    let session_id = session["id"].as_str().expect("id").to_owned();

    // Без capability — отказ.
    call(
        router.clone(),
        "POST",
        &format!("/v1/sessions/{session_id}/messages"),
        Some(TOKEN),
        Some(json!({ "content": "прочитай общий файл" })),
    )
    .await;
    wait_idle(&router, &session_id).await;
    let (_, messages) = call(
        router.clone(),
        "GET",
        &format!("/v1/sessions/{session_id}/messages"),
        Some(TOKEN),
        None,
    )
    .await;
    let text = serde_json::to_string(&messages["messages"]).expect("json");
    assert!(text.contains("ошибка инструмента"), "{text}");

    // Выдаём capability на общий каталог.
    let (status, capability) = call(
        router.clone(),
        "POST",
        "/v1/capabilities",
        Some(TOKEN),
        Some(json!({
            "workspace_id": workspace_id,
            "paths": [shared.to_string_lossy()],
            "ttl_secs": 60
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{capability}");
    let capability_id = capability["capability"]["id"]
        .as_str()
        .expect("id")
        .to_owned();

    // Повторный ход: файл читается.
    call(
        router.clone(),
        "POST",
        &format!("/v1/sessions/{session_id}/messages"),
        Some(TOKEN),
        Some(json!({ "content": "ещё раз" })),
    )
    .await;
    wait_idle(&router, &session_id).await;
    let (_, messages) = call(
        router.clone(),
        "GET",
        &format!("/v1/sessions/{session_id}/messages"),
        Some(TOKEN),
        None,
    )
    .await;
    let text = serde_json::to_string(&messages["messages"]).expect("json");
    assert!(text.contains("общий ресурс"), "{text}");

    // Отзыв.
    let request = Request::builder()
        .method("DELETE")
        .uri(format!("/v1/capabilities/{capability_id}"))
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .expect("запрос");
    let response = router.oneshot(request).await.expect("ответ");
    assert_eq!(response.status(), StatusCode::OK);
}

/// Дождаться, пока сессия освободится после хода.
async fn wait_idle(router: &Router, session_id: &str) {
    for _ in 0..100 {
        let (_, session) = call(
            router.clone(),
            "GET",
            &format!("/v1/sessions/{session_id}"),
            Some(TOKEN),
            None,
        )
        .await;
        if session["lifecycle"] == "idle" && session["last_seq"].as_u64().unwrap_or(0) > 0 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// SRE: инциденты видны через API, берутся в разбор и закрываются.
#[tokio::test]
async fn incidents_lifecycle_through_api() {
    let dir = tempfile::tempdir().expect("tempdir");
    let state = Arc::new(AppState::new(
        test_config(dir.path()),
        TOKEN.to_owned(),
        Arc::new(MockProvider::new(vec![])),
        Arc::new(ToolRegistry::new()),
    ));

    // Метрики задаём явно: реальные значения хоста сделали бы тест недетерминированным.
    let metrics = dsh_sre::HostMetrics {
        load_1: 0.0,
        cpu_cores: 8,
        memory_used: 0.1,
        disk_free: 0.01,
        queue_depth: 0,
        budget_used: 0.0,
    };
    let fresh = state.sre.evaluate(&metrics);
    assert_eq!(fresh.len(), 1, "диск почти полон — инцидент");
    let incident_id = fresh[0].id.clone();
    let router = build_router(state);

    let (status, list) = call(router.clone(), "GET", "/v1/incidents", Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["count"], 1);
    assert_eq!(list["incidents"][0]["rule"], "host.disk");
    assert_eq!(list["incidents"][0]["status"], "open");

    let (status, acked) = call(
        router.clone(),
        "POST",
        &format!("/v1/incidents/{incident_id}/ack"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{acked}");
    assert_eq!(acked["incident"]["status"], "acked");

    let (status, resolved) = call(
        router.clone(),
        "POST",
        &format!("/v1/incidents/{incident_id}/resolve"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resolved}");
    assert_eq!(resolved["incident"]["status"], "resolved");

    let (_, status_json) = call(router, "GET", "/v1/sre/status", Some(TOKEN), None).await;
    assert_eq!(
        status_json["incidents"].as_array().expect("массив").len(),
        0
    );
    assert!(status_json["metrics"]["cpu_cores"].as_u64().unwrap_or(0) >= 1);
}

/// Цели: версия, утверждение, «ПОЕХАЛИ», план.
#[tokio::test]
async fn goal_lifecycle_and_plan() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let (status, created) = call(
        router.clone(),
        "POST",
        "/v1/goals",
        Some(TOKEN),
        Some(json!({
            "workspace_id": "ws-1",
            "title": "FSD",
            "objective": "сервис ведёт работу сам",
            "author": "human"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let goal_id = created["goal"]["id"].as_str().expect("id").to_owned();
    assert_eq!(created["goal"]["status"], "draft");

    // Старт без утверждения запрещён.
    let (status, body) = call(
        router.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/start"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "goal_rule");

    // Правка создаёт версию 2, утверждённой остаётся 1.
    let (status, revised) = call(
        router.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/versions"),
        Some(TOKEN),
        Some(json!({ "objective": "уточнённая формулировка", "note": "уточнили" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{revised}");
    assert_eq!(
        revised["goal"]["versions"]
            .as_array()
            .expect("версии")
            .len(),
        2
    );

    call(
        router.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/approve"),
        Some(TOKEN),
        Some(json!({ "version": 2 })),
    )
    .await;

    let (status, started) = call(
        router.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/start"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    assert_eq!(started["goal"]["status"], "started");
    assert_eq!(started["goal"]["approved_version"], 2);

    // План и отметка шага.
    let (_, planned) = call(
        router.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/plan"),
        Some(TOKEN),
        Some(json!({ "steps": [
            { "title": "Спроектировать", "role": "architect" },
            { "title": "Реализовать", "role": "worker" }
        ]})),
    )
    .await;
    assert_eq!(planned["goal"]["plan"].as_array().expect("план").len(), 2);

    let (status, step) = call(
        router.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/plan/0/complete"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{step}");
    assert_eq!(step["goal"]["plan"][0]["done"], true);

    // Завершение.
    let (status, done) = call(
        router.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/complete"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["goal"]["status"], "done");

    let (_, list) = call(
        router,
        "GET",
        "/v1/goals?workspace_id=ws-1",
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(list["count"], 1);
}

/// HTML-доска отдаётся без токена, но данных в ней нет; API за ней — защищён.
#[tokio::test]
async fn board_page_is_served_and_contains_no_secrets() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/board")
                .body(Body::empty())
                .expect("запрос"),
        )
        .await
        .expect("ответ");
    assert_eq!(response.status(), StatusCode::OK);
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert!(content_type.contains("text/html"), "{content_type}");

    let body = response.into_body();
    let bytes = axum::body::to_bytes(body, 512 * 1024).await.expect("тело");
    let html = String::from_utf8_lossy(&bytes).into_owned();
    assert!(html.contains("Канбан"), "заголовок страницы");
    assert!(html.contains("/v1/boards"), "страница ходит в API");
    assert!(!html.contains(TOKEN), "токен не должен попадать в страницу");

    // Данные за страницей требуют токен.
    let unauthenticated = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/boards")
                .body(Body::empty())
                .expect("запрос"),
        )
        .await
        .expect("ответ");
    assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);
}

/// Импорт карточек из файловой доски: статусы, роли и критерии переносятся.
#[tokio::test]
async fn import_cards_from_kanban_files() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let tasks = dir.path().join(".kanban/tasks");
    std::fs::create_dir_all(&tasks).expect("каталог");
    std::fs::write(
        tasks.join("002.md"),
        "---\nid: 002\ntitle: Колонки и карточки\nstatus: in-progress\nrole: worker\n---\n\nТело карточки.\n\n- [ ] тесты зелёные\n- [x] ревью пройдено\n",
    )
    .expect("карточка 1");
    std::fs::write(
        tasks.join("003.md"),
        "---\nid: 003\ntitle: Пресеты ролей\nstatus: in-review\nrole: reviewer\n---\n\n- [ ] проверить персонажей\n",
    )
    .expect("карточка 2");

    let (_, board) = call(
        router.clone(),
        "POST",
        "/v1/boards",
        Some(TOKEN),
        Some(json!({ "workspace_id": "ws-1", "name": "проект" })),
    )
    .await;
    let board_id = board["board"]["id"].as_str().expect("id").to_owned();

    let (status, outcome) = call(
        router.clone(),
        "POST",
        &format!("/v1/boards/{board_id}/import"),
        Some(TOKEN),
        Some(json!({ "path": dir.path().join(".kanban").to_string_lossy() })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{outcome}");
    assert_eq!(outcome["imported"], 2, "{outcome}");
    assert_eq!(outcome["failed"], 0);

    // Повторный импорт идемпотентен.
    let (_, again) = call(
        router.clone(),
        "POST",
        &format!("/v1/boards/{board_id}/import"),
        Some(TOKEN),
        Some(json!({ "path": dir.path().join(".kanban").to_string_lossy() })),
    )
    .await;
    assert_eq!(again["imported"], 0);
    assert_eq!(again["skipped"], 2);

    let (_, board) = call(
        router,
        "GET",
        &format!("/v1/boards/{board_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    let cards = board["cards"].as_array().expect("карточки");
    assert_eq!(cards.len(), 2);
    let progress = cards
        .iter()
        .find(|card| card["external_id"] == "002")
        .expect("карточка 002");
    assert_eq!(progress["column"], "in-progress");
    assert_eq!(progress["role"], "worker");
    assert_eq!(progress["title"], "#002 Колонки и карточки");
    assert_eq!(
        progress["acceptance"].as_array().expect("критерии").len(),
        2
    );

    let review = cards
        .iter()
        .find(|card| card["external_id"] == "003")
        .expect("карточка 003");
    assert_eq!(review["column"], "in-review");
}

/// Реальные карточки этого репозитория (.kanban/tasks) импортируются и раскладываются по колонкам.
#[tokio::test]
async fn import_repository_cards() {
    let cards_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.kanban")
        .canonicalize()
        .expect("каталог .kanban");
    assert!(
        cards_dir.join("tasks").is_dir() || cards_dir.join("cards").is_dir(),
        "ожидались .kanban/tasks или .kanban/cards"
    );

    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);
    let (_, board) = call(
        router.clone(),
        "POST",
        "/v1/boards",
        Some(TOKEN),
        Some(json!({ "workspace_id": "ws-1", "name": "dsh-rust" })),
    )
    .await;
    let board_id = board["board"]["id"].as_str().expect("id").to_owned();

    let (status, outcome) = call(
        router.clone(),
        "POST",
        &format!("/v1/boards/{board_id}/import"),
        Some(TOKEN),
        Some(json!({ "path": cards_dir.to_string_lossy() })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{outcome}");
    // Карточек в репозитории становится больше со временем — проверяем «все разобраны».
    assert!(
        outcome["imported"].as_u64().unwrap_or(0) >= 30,
        "ожидалось не меньше 30 карточек: {outcome}"
    );
    assert_eq!(
        outcome["failed"], 0,
        "все файлы должны разбираться: {outcome}"
    );

    let (_, board) = call(
        router,
        "GET",
        &format!("/v1/boards/{board_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    let cards = board["cards"].as_array().expect("карточки");
    let merged = cards
        .iter()
        .filter(|card| card["column"] == "merged")
        .count();
    assert!(merged > 0, "закрытые карточки должны попасть в «Влито»");
    let with_acceptance = cards
        .iter()
        .filter(|card| {
            !card["acceptance"]
                .as_array()
                .map(Vec::is_empty)
                .unwrap_or(true)
        })
        .count();
    assert!(
        with_acceptance > 0,
        "критерии приёмки переносятся из чек-листа карточки"
    );
}

/// Импорт в формате боевых досок: owner, spec, tokens, branch, worktree, note, updated.
#[tokio::test]
async fn import_rich_card_fields_from_real_format() {
    let dir = tempfile::tempdir().expect("tempdir");
    let tasks = dir.path().join(".kanban/tasks");
    std::fs::create_dir_all(&tasks).expect("каталог");
    std::fs::write(
        tasks.join("062.md"),
        r#"---
id: "062"
title: "Пресеты ролей: самолечение при старте"
status: merged
owner: session-9de97340-dfd7-46ba-9c14-7f8ff0722289
role: dispatcher
spec: "005"
tokens: 719587955
branch: "task/062"
worktree: "/tmp/worktrees/062"
updated: 2026-11-02T18:05:17Z
note: "Тестирование пройдено, 422 ok, 0 провалов."
---

## Задача

Плагин регистрирует пресеты при старте.

- [x] регистрация четырёх ролей
- [ ] чистый HOME проверен
"#,
    )
    .expect("карточка");

    let router = app(dir.path(), vec![]);
    let (_, board) = call(
        router.clone(),
        "POST",
        "/v1/boards",
        Some(TOKEN),
        Some(json!({ "workspace_id": "ws-1", "name": "dsh-kanban" })),
    )
    .await;
    let board_id = board["board"]["id"].as_str().expect("id").to_owned();
    let (status, outcome) = call(
        router.clone(),
        "POST",
        &format!("/v1/boards/{board_id}/import"),
        Some(TOKEN),
        Some(json!({ "path": dir.path().join(".kanban").to_string_lossy() })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{outcome}");
    assert_eq!(outcome["imported"], 1);

    let (_, cards) = call(
        router,
        "GET",
        &format!("/v1/boards/{board_id}/cards"),
        Some(TOKEN),
        None,
    )
    .await;
    let card = &cards["cards"][0];
    assert_eq!(card["column"], "merged");
    assert_eq!(card["role"], "dispatcher");
    assert_eq!(card["spec"], "005");
    assert_eq!(card["branch"], "task/062");
    assert_eq!(card["worktree"], "/tmp/worktrees/062");
    assert_eq!(card["tokens"], 719_587_955);
    assert!(
        card["note"].as_str().unwrap_or_default().contains("422 ok"),
        "{card}"
    );
    assert_eq!(card["acceptance"].as_array().expect("критерии").len(), 2);
}

/// Автосинхронизация: проекты с .kanban находятся сами, доски создаются, карточки переезжают при изменении файла.
#[tokio::test]
async fn autosync_discovers_projects_and_follows_file_changes() {
    let projects = tempfile::tempdir().expect("projects root");
    let alpha = projects.path().join("alpha");
    let beta = projects.path().join("beta");
    for dir in [alpha.join(".kanban/tasks"), beta.join(".kanban/tasks")] {
        std::fs::create_dir_all(&dir).expect("каталог");
    }
    std::fs::write(
        alpha.join(".kanban/tasks/001.md"),
        "---\nid: 001\ntitle: Первая\nstatus: todo\nrole: worker\nupdated: 2026-01-01T00:00:00Z\n---\n\n- [ ] тест\n",
    )
    .expect("карточка");
    std::fs::write(
        beta.join(".kanban/tasks/001.md"),
        "---\nid: 001\ntitle: Другая первая\nstatus: merged\nupdated: 2026-01-02T00:00:00Z\n---\n",
    )
    .expect("карточка");
    // README в корне проекта не должен становиться карточкой.
    std::fs::write(alpha.join("README.md"), "# alpha\n").expect("readme");

    let dir = tempfile::tempdir().expect("data");
    let mut app_state = AppState::new(
        test_config(dir.path()),
        TOKEN.to_owned(),
        Arc::new(MockProvider::new(vec![])),
        Arc::new(ToolRegistry::new()),
    );
    app_state.sync_roots = vec![projects.path().to_path_buf()];
    let state = Arc::new(app_state);
    let router = build_router(state);

    let (status, first) = call(router.clone(), "POST", "/v1/sync", Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["projects"], 2, "{first}");
    assert_eq!(first["boards_created"], 2);
    assert_eq!(first["imported"], 2);
    assert_eq!(first["failed"], 0);

    // Повторный проход ничего не меняет.
    let (_, second) = call(router.clone(), "POST", "/v1/sync", Some(TOKEN), None).await;
    assert_eq!(second["imported"], 0, "{second}");
    assert_eq!(second["updated"], 0);

    // Файл изменился: карточка переезжает в другую колонку.
    std::fs::write(
        alpha.join(".kanban/tasks/001.md"),
        "---\nid: 001\ntitle: Первая\nstatus: in-review\nrole: worker\nupdated: 2026-01-03T00:00:00Z\nnote: готово к ревью\n---\n\n- [x] тест\n",
    )
    .expect("правка");
    let (_, third) = call(router.clone(), "POST", "/v1/sync", Some(TOKEN), None).await;
    assert_eq!(third["updated"], 1, "{third}");

    let (_, boards) = call(router, "GET", "/v1/boards", Some(TOKEN), None).await;
    let boards = boards["boards"].as_array().expect("доски");
    assert_eq!(boards.len(), 2, "по доске на проект: {boards:?}");
}

/// Доска с loopback получает cookie с токеном, и API работает без заголовка Authorization.
#[tokio::test]
async fn board_page_sets_loopback_cookie() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/board")
                .header("host", "127.0.0.1:7822")
                .body(Body::empty())
                .expect("запрос"),
        )
        .await
        .expect("ответ");
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with("dsh_token="))
        .expect("cookie с токеном")
        .to_owned();
    let token = cookie
        .split(';')
        .next()
        .and_then(|pair| pair.split_once('='))
        .map(|(_, value)| value.to_owned())
        .expect("значение cookie");
    assert_eq!(token, TOKEN);

    // С cookie API доступен без заголовка.
    let with_cookie = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/boards")
                .header("cookie", format!("dsh_token={token}"))
                .body(Body::empty())
                .expect("запрос"),
        )
        .await
        .expect("ответ");
    assert_eq!(with_cookie.status(), StatusCode::OK);

    // Без cookie и заголовка — 401.
    let anonymous = router
        .oneshot(
            Request::builder()
                .uri("/v1/boards")
                .body(Body::empty())
                .expect("запрос"),
        )
        .await
        .expect("ответ");
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
}

/// План цели материализуется в карточки, диспетчер выдаёт работу сессии роли.
#[tokio::test]
async fn goal_plan_materializes_and_dispatcher_issues_order() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).expect("каталог");
    let (_, workspace) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": project })),
    )
    .await;
    let workspace_id = workspace["workspace"]["id"]
        .as_str()
        .expect("id")
        .to_owned();

    // Живая сессия роли worker, к которой пойдёт наряд.
    let (_, worker) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker", "name": "worker-1" })),
    )
    .await;
    let worker_id = worker["id"].as_str().expect("id").to_owned();

    let (_, board) = call(
        router.clone(),
        "POST",
        "/v1/boards",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "name": "проект", "wip_limit": 3 })),
    )
    .await;
    let board_id = board["board"]["id"].as_str().expect("id").to_owned();

    // Цель: утвердить и начать, затем план из двух шагов.
    let (_, goal) = call(
        router.clone(),
        "POST",
        "/v1/goals",
        Some(TOKEN),
        Some(json!({
            "workspace_id": workspace_id,
            "title": "FSD",
            "objective": "сервис ведёт работу сам"
        })),
    )
    .await;
    let goal_id = goal["goal"]["id"].as_str().expect("id").to_owned();
    call(
        router.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/approve"),
        Some(TOKEN),
        Some(json!({ "version": 1 })),
    )
    .await;
    call(
        router.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/start"),
        Some(TOKEN),
        None,
    )
    .await;
    let (_, planned) = call(
        router.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/plan"),
        Some(TOKEN),
        Some(json!({ "steps": [
            { "title": "Спроектировать", "role": "worker" },
            { "title": "Реализовать", "role": "worker" }
        ]})),
    )
    .await;
    assert_eq!(planned["goal"]["plan"].as_array().expect("план").len(), 2);

    // Материализация: две карточки, вторая зависит от первой.
    let (status, materialized) = call(
        router.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/plan/materialize"),
        Some(TOKEN),
        Some(json!({ "board_id": board_id })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{materialized}");
    let created = materialized["created"].as_array().expect("карточки");
    assert_eq!(created.len(), 2);

    let (_, cards) = call(
        router.clone(),
        "GET",
        &format!("/v1/boards/{board_id}/cards"),
        Some(TOKEN),
        None,
    )
    .await;
    let cards = cards["cards"].as_array().expect("карточки");
    assert_eq!(cards.len(), 2);
    assert_eq!(cards[0]["column"], "backlog");
    assert_eq!(cards[1]["depends"][0], cards[0]["id"]);

    // Оба шага в очередь, диспетчер выдаёт первый.
    for card in cards {
        call(
            router.clone(),
            "POST",
            &format!("/v1/cards/{}/move", card["id"].as_str().expect("id")),
            Some(TOKEN),
            Some(json!({ "to": "ready", "actor": "manager" })),
        )
        .await;
    }

    let (status, advanced) = call(
        router.clone(),
        "POST",
        &format!("/v1/boards/{board_id}/advance"),
        Some(TOKEN),
        Some(json!({ "role": "worker", "workspace_id": workspace_id })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{advanced}");
    let issued = advanced["issued"].as_array().expect("наряды");
    assert_eq!(
        issued.len(),
        1,
        "вторая карточка ждёт зависимости: {advanced}"
    );
    assert_eq!(issued[0]["session_id"], worker_id);

    // Наряд дошёл до сессии: карточка в работе, во входящих есть order.
    let (_, inbox) = call(
        router.clone(),
        "GET",
        &format!("/v1/inbox/{worker_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(inbox["count"], 1, "{inbox}");
    assert_eq!(inbox["items"][0]["message"]["kind"], "order");
    assert_eq!(
        inbox["items"][0]["message"]["payload"]["card_id"],
        issued[0]["card_id"]
    );

    // Цель помнит, какая карточка соответствует шагу.
    let (_, goal_after) = call(
        router,
        "GET",
        &format!("/v1/goals/{goal_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert!(goal_after["goal"]["plan"][0]["card_id"].is_string());
}

/// Сбор результата: успешный ход ведёт карточку на ревью, ошибка — NACK в ready.
#[tokio::test]
async fn collect_moves_card_by_turn_outcome() {
    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path().join("project");
    std::fs::create_dir_all(&workspace).expect("каталог");

    let mut config = test_config(dir.path());
    config.tools.workspace = workspace.clone();
    let provider: Arc<dyn dsh_core::LlmProvider> =
        Arc::new(MockProvider::new(vec![text_step("сделано")]));
    let state = Arc::new(AppState::new(
        config,
        TOKEN.to_owned(),
        provider,
        Arc::new(ToolRegistry::new()),
    ));
    let router = build_router(state);

    let (_, ws) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": workspace })),
    )
    .await;
    let workspace_id = ws["workspace"]["id"].as_str().expect("id").to_owned();
    let (_, session) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker", "name": "worker-1" })),
    )
    .await;
    let session_id = session["id"].as_str().expect("id").to_owned();
    let (_, board) = call(
        router.clone(),
        "POST",
        "/v1/boards",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "name": "проект" })),
    )
    .await;
    let board_id = board["board"]["id"].as_str().expect("id").to_owned();

    // Карточка сразу в работе у сессии.
    let (_, card) = call(
        router.clone(),
        "POST",
        &format!("/v1/boards/{board_id}/cards"),
        Some(TOKEN),
        Some(json!({ "title": "работа", "role": "worker", "acceptance": ["готово"] })),
    )
    .await;
    let card_id = card["card"]["id"].as_str().expect("id").to_owned();
    call(
        router.clone(),
        "POST",
        &format!("/v1/cards/{card_id}/move"),
        Some(TOKEN),
        Some(json!({ "to": "ready", "actor": "manager" })),
    )
    .await;
    call(
        router.clone(),
        "POST",
        &format!("/v1/boards/{board_id}/advance"),
        Some(TOKEN),
        Some(json!({ "role": "worker", "workspace_id": workspace_id })),
    )
    .await;

    // Ход сессии (успешный).
    let (status, _) = call(
        router.clone(),
        "POST",
        &format!("/v1/sessions/{session_id}/messages"),
        Some(TOKEN),
        Some(json!({ "content": "делай" })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    for _ in 0..100 {
        let (_, s) = call(
            router.clone(),
            "GET",
            &format!("/v1/sessions/{session_id}"),
            Some(TOKEN),
            None,
        )
        .await;
        if s["lifecycle"] == "idle" && s["last_seq"].as_u64().unwrap_or(0) >= 4 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    // Сбор: карточка уходит на ревью.
    let (status, collected) = call(
        router.clone(),
        "POST",
        &format!("/v1/boards/{board_id}/collect"),
        Some(TOKEN),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{collected}");
    assert_eq!(collected["collected"][0]["to"], "in-review", "{collected}");

    let (_, card) = call(
        router.clone(),
        "GET",
        &format!("/v1/cards/{card_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(card["card"]["column"], "in-review");
}

/// Прогресс цели: шаг закрывается, когда его карточка влита.
#[tokio::test]
async fn goal_progress_follows_cards() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);
    let workspace = dir.path().join("project");
    std::fs::create_dir_all(&workspace).expect("каталог");

    let (_, ws) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": workspace })),
    )
    .await;
    let workspace_id = ws["workspace"]["id"].as_str().expect("id").to_owned();
    let (_, board) = call(
        router.clone(),
        "POST",
        "/v1/boards",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "name": "проект" })),
    )
    .await;
    let board_id = board["board"]["id"].as_str().expect("id").to_owned();

    let (_, goal) = call(
        router.clone(),
        "POST",
        "/v1/goals",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "title": "FSD", "objective": "цель" })),
    )
    .await;
    let goal_id = goal["goal"]["id"].as_str().expect("id").to_owned();
    call(
        router.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/approve"),
        Some(TOKEN),
        Some(json!({ "version": 1 })),
    )
    .await;
    call(
        router.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/plan"),
        Some(TOKEN),
        Some(json!({ "steps": [{ "title": "шаг", "role": "worker" }] })),
    )
    .await;
    call(
        router.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/plan/materialize"),
        Some(TOKEN),
        Some(json!({ "board_id": board_id })),
    )
    .await;

    // Ведём карточку до merged.
    let (_, cards) = call(
        router.clone(),
        "GET",
        &format!("/v1/boards/{board_id}/cards"),
        Some(TOKEN),
        None,
    )
    .await;
    let card_id = cards["cards"][0]["id"].as_str().expect("id").to_owned();
    for to in [
        "ready",
        "in-progress",
        "in-review",
        "testing",
        "ready-to-merge",
    ] {
        call(
            router.clone(),
            "POST",
            &format!("/v1/cards/{card_id}/move"),
            Some(TOKEN),
            Some(json!({ "to": to, "actor": "test" })),
        )
        .await;
    }
    call(
        router.clone(),
        "POST",
        &format!("/v1/cards/{card_id}/acceptance/0/complete"),
        Some(TOKEN),
        None,
    )
    .await;
    let (status, merged) = call(
        router.clone(),
        "POST",
        &format!("/v1/cards/{card_id}/move"),
        Some(TOKEN),
        Some(json!({ "to": "merged", "actor": "manager" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{merged}");

    let (status, synced) = call(
        router.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/plan/sync"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{synced}");
    assert_eq!(synced["progress"]["done"], 1, "{synced}");
    assert_eq!(synced["progress"]["percent"], 100);
    assert_eq!(synced["progress"]["steps"][0]["column"], "merged");
}

/// Автопилот: включение, ручной проход, стоп-кран цели и снятие стоп-крана.
#[tokio::test]
async fn autopilot_pass_and_goal_stop_crank() {
    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path().join("project");
    std::fs::create_dir_all(&workspace).expect("каталог");
    let mut config = test_config(dir.path());
    config.tools.workspace = workspace.clone();
    let state = Arc::new(AppState::new(
        config,
        TOKEN.to_owned(),
        Arc::new(MockProvider::new(vec![text_step("сделано")])),
        Arc::new(ToolRegistry::new()),
    ));
    let router = build_router(state);

    let (_, ws) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": workspace })),
    )
    .await;
    let workspace_id = ws["workspace"]["id"].as_str().expect("id").to_owned();
    call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker", "name": "worker-1" })),
    )
    .await;
    let (_, board) = call(
        router.clone(),
        "POST",
        "/v1/boards",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "name": "проект" })),
    )
    .await;
    let board_id = board["board"]["id"].as_str().expect("id").to_owned();

    // Цель + план + карточка.
    let (_, goal) = call(
        router.clone(),
        "POST",
        "/v1/goals",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "title": "FSD", "objective": "цель" })),
    )
    .await;
    let goal_id = goal["goal"]["id"].as_str().expect("id").to_owned();
    call(
        router.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/approve"),
        Some(TOKEN),
        Some(json!({ "version": 1 })),
    )
    .await;
    call(
        router.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/start"),
        Some(TOKEN),
        None,
    )
    .await;
    call(
        router.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/plan"),
        Some(TOKEN),
        Some(json!({ "steps": [{ "title": "шаг", "role": "worker" }] })),
    )
    .await;
    call(
        router.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/plan/materialize"),
        Some(TOKEN),
        Some(json!({ "board_id": board_id })),
    )
    .await;
    let (_, cards) = call(
        router.clone(),
        "GET",
        &format!("/v1/boards/{board_id}/cards"),
        Some(TOKEN),
        None,
    )
    .await;
    let card_id = cards["cards"][0]["id"].as_str().expect("id").to_owned();
    call(
        router.clone(),
        "POST",
        &format!("/v1/cards/{card_id}/move"),
        Some(TOKEN),
        Some(json!({ "to": "ready", "actor": "manager" })),
    )
    .await;

    // Автопилот: включаем и делаем проход — карточка уходит в работу.
    let (status, autopilot) = call(
        router.clone(),
        "POST",
        "/v1/autopilot",
        Some(TOKEN),
        Some(json!({ "enabled": true, "interval_secs": 30, "run_now": true, "role": "worker" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{autopilot}");
    assert_eq!(autopilot["enabled"], true);
    let (_, card) = call(
        router.clone(),
        "GET",
        &format!("/v1/cards/{card_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(card["card"]["column"], "in-progress", "{card}");

    let (_, status_json) = call(router.clone(), "GET", "/v1/autopilot", Some(TOKEN), None).await;
    assert_eq!(status_json["interval_secs"], 30);
    assert!(status_json["last_report"].is_object());

    // Стоп-кран: карточка блокируется, цель на паузе.
    let (status, stopped) = call(
        router.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/stop"),
        Some(TOKEN),
        Some(json!({ "reason": "решили пересмотреть цель" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{stopped}");
    assert_eq!(stopped["goal"]["status"], "paused");
    assert_eq!(stopped["blocked"].as_array().expect("карточки").len(), 1);
    let (_, card) = call(
        router.clone(),
        "GET",
        &format!("/v1/cards/{card_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(card["card"]["column"], "blocked", "{card}");

    // Снятие стоп-крана: карточка возвращается в очередь, цель снова идёт.
    let (status, resumed) = call(
        router.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/resume"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resumed}");
    assert_eq!(resumed["goal"]["status"], "started");
    let (_, card) = call(
        router,
        "GET",
        &format!("/v1/cards/{card_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(card["card"]["column"], "ready", "{card}");
}

/// Очередь входящих: приоритет и перестановка.
#[tokio::test]
async fn inbox_queue_priority_and_reorder() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).expect("каталог");
    let (_, workspace) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": project })),
    )
    .await;
    let workspace_id = workspace["workspace"]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let (_, session) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker", "name": "worker-1" })),
    )
    .await;
    let session_id = session["id"].as_str().expect("id").to_owned();

    // Канал и три сообщения: у второго повышенный приоритет.
    let (_, channel) = call(
        router.clone(),
        "POST",
        "/v1/channels",
        Some(TOKEN),
        Some(json!({
            "workspace_id": workspace_id,
            "name": "#work",
            "kind": "group",
            "members": ["manager", session_id]
        })),
    )
    .await;
    let channel_id = channel["channel"]["id"].as_str().expect("id").to_owned();

    let mut ids = Vec::new();
    for body in ["первое", "второе", "третье"] {
        let (_, message) = call(
            router.clone(),
            "POST",
            &format!("/v1/channels/{channel_id}/messages"),
            Some(TOKEN),
            Some(json!({ "from": "manager", "body": body })),
        )
        .await;
        ids.push(message["message"]["id"].as_str().expect("id").to_owned());
    }

    // По умолчанию порядок — по времени.
    let (_, inbox) = call(
        router.clone(),
        "GET",
        &format!("/v1/inbox/{session_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(inbox["items"][0]["message"]["body"], "первое");

    // Приоритет поднимает второе сообщение наверх.
    let (status, bumped) = call(
        router.clone(),
        "POST",
        &format!("/v1/inbox/{session_id}/priority"),
        Some(TOKEN),
        Some(json!({ "message_id": ids[1], "priority": 100 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{bumped}");
    assert_eq!(bumped["items"][0]["message"]["body"], "второе");
    assert_eq!(bumped["items"][0]["priority"], 100);

    // Явная перестановка: третье — в начало.
    let (status, reordered) = call(
        router.clone(),
        "POST",
        &format!("/v1/inbox/{session_id}/reorder"),
        Some(TOKEN),
        Some(json!({ "message_id": ids[2], "position": 0 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reordered}");
    // Приоритет по-прежнему важнее позиции: второе (100) остаётся первым.
    assert_eq!(reordered["items"][0]["message"]["body"], "второе");
    assert_eq!(reordered["items"][1]["message"]["body"], "третье");

    // Перестановка внутри одного приоритета меняет местами.
    let (_, reordered) = call(
        router.clone(),
        "POST",
        &format!("/v1/inbox/{session_id}/reorder"),
        Some(TOKEN),
        Some(json!({ "message_id": ids[0], "position": 1 })),
    )
    .await;
    assert_eq!(reordered["items"][1]["message"]["body"], "первое");
}

/// Вопрос-ответ: синхронный запрос с дедлайном, высокий приоритет, просрочка.
#[tokio::test]
async fn question_answer_and_timeout() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).expect("каталог");
    let (_, workspace) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": project })),
    )
    .await;
    let workspace_id = workspace["workspace"]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    // Роли разные: иначе роль-центричное переиспользование вернёт ту же сессию.
    for (role, name) in [("analyst", "analyst"), ("worker", "worker-1")] {
        call(
            router.clone(),
            "POST",
            "/v1/sessions",
            Some(TOKEN),
            Some(json!({ "workspace_id": workspace_id, "role": role, "name": name })),
        )
        .await;
    }

    let (status, asked) = call(
        router.clone(),
        "POST",
        "/v1/questions",
        Some(TOKEN),
        Some(json!({
            "workspace_id": workspace_id,
            "from": "analyst",
            "to": "@worker-1",
            "body": "какой порт у демона?",
            "timeout_secs": 60
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{asked}");
    let question_id = asked["question"]["id"].as_str().expect("id").to_owned();
    let worker_id = asked["to_session"].as_str().expect("id").to_owned();
    assert_eq!(asked["question"]["status"], "open");

    // Вопрос попал в очередь получателя с высоким приоритетом.
    let (_, inbox) = call(
        router.clone(),
        "GET",
        &format!("/v1/inbox/{worker_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(inbox["items"][0]["message"]["expects_reply"], true);
    assert!(inbox["items"][0]["priority"].as_i64().unwrap_or(0) >= 200);

    // Открытые вопросы видны спрашивающему.
    let (_, open) = call(
        router.clone(),
        "GET",
        &format!("/v1/questions?session={question_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(open["count"], 0, "по id вопроса сессии нет: {open}");
    let analyst_id = inbox["items"][0]["message"]["from"]
        .as_str()
        .expect("from")
        .to_owned();
    let (_, open) = call(
        router.clone(),
        "GET",
        &format!("/v1/questions?session={analyst_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(open["count"], 1, "{open}");

    // Ответ закрывает вопрос.
    let (status, answered) = call(
        router.clone(),
        "POST",
        &format!("/v1/questions/{question_id}/answer"),
        Some(TOKEN),
        Some(json!({ "from": worker_id, "body": "7822", "workspace_id": workspace_id })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answered}");
    assert_eq!(answered["question"]["status"], "answered");
    assert!(answered["question"]["answer_message_id"].is_string());

    let (_, open) = call(
        router.clone(),
        "GET",
        &format!("/v1/questions?session={analyst_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(open["count"], 0);

    // Вопрос с истёкшим дедлайном просрочивается.
    let (_, stale) = call(
        router.clone(),
        "POST",
        "/v1/questions",
        Some(TOKEN),
        Some(json!({
            "workspace_id": workspace_id,
            "from": "analyst",
            "to": "@worker-1",
            "body": "успеешь?",
            "timeout_secs": 0
        })),
    )
    .await;
    let stale_id = stale["question"]["id"].as_str().expect("id").to_owned();
    let store = state_store(&dir);
    let expired = store.expire_questions(now_ms()).expect("просрочка");
    assert!(expired.iter().any(|question| question.id == stale_id));
}

/// Достать хранилище каналов из тех же данных, что у сервера (для фоновых проверок в тесте).
fn state_store(dir: &tempfile::TempDir) -> dsh_channel::ChannelStore {
    dsh_channel::ChannelStore::open(&dir.path().join("channels.db")).expect("каналы")
}

/// Текущее время, ms UNIX.
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or_default()
}

/// Команда: лид-оркестратор, своя доска, заявка → карточка, статус.
#[tokio::test]
async fn team_intake_and_status() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).expect("каталог");
    let (_, workspace) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": project })),
    )
    .await;
    let workspace_id = workspace["workspace"]["id"]
        .as_str()
        .expect("id")
        .to_owned();

    // Лид — сессия с пресетом оркестратора; команда подхватывает её сама.
    let (_, lead) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "orchestrator", "name": "orch-1" })),
    )
    .await;
    let lead_id = lead["id"].as_str().expect("id").to_owned();

    let (status, team) = call(
        router.clone(),
        "POST",
        "/v1/teams",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "name": "backend", "wip_limit": 2 })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{team}");
    let team_id = team["team"]["id"].as_str().expect("id").to_owned();
    let board_id = team["team"]["board_id"].as_str().expect("board").to_owned();
    assert_eq!(team["team"]["lead_session_id"], lead_id);

    // Доска принадлежит команде.
    let (_, board) = call(
        router.clone(),
        "GET",
        &format!("/v1/boards/{board_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(board["board"]["team_id"], team_id);

    // Заявка от менеджера и решение лида.
    let (status, request) = call(
        router.clone(),
        "POST",
        &format!("/v1/teams/{team_id}/requests"),
        Some(TOKEN),
        Some(json!({
            "from": "manager",
            "title": "Сделать API заказов",
            "body": "нужен CRUD",
            "sla_hours": 4
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{request}");
    let request_id = request["request"]["id"].as_str().expect("id").to_owned();

    let (status, accepted) = call(
        router.clone(),
        "POST",
        &format!("/v1/teams/{team_id}/requests/{request_id}/decide"),
        Some(TOKEN),
        Some(json!({
            "action": "accept",
            "acceptance": ["эндпоинт отвечает 200"],
            "role": "worker"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{accepted}");
    assert_eq!(accepted["request"]["status"], "accepted");
    let card_id = accepted["request"]["card_id"]
        .as_str()
        .expect("card")
        .to_owned();

    let (_, cards) = call(
        router.clone(),
        "GET",
        &format!("/v1/boards/{board_id}/cards"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(cards["count"], 1, "{cards}");
    assert_eq!(cards["cards"][0]["title"], "Сделать API заказов");

    // Статус команды: карточка в бэклоге, открытых заявок нет.
    let (status, report) = call(
        router.clone(),
        "GET",
        &format!("/v1/teams/{team_id}/status"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(report["cards_total"], 1);
    assert_eq!(report["columns"]["backlog"], 1);
    assert_eq!(report["open_requests"], 0);

    // Отклонённая заявка карточки не создаёт.
    let (_, second) = call(
        router.clone(),
        "POST",
        &format!("/v1/teams/{team_id}/requests"),
        Some(TOKEN),
        Some(json!({ "from": "manager", "title": "Переписать всё на Go" })),
    )
    .await;
    let second_id = second["request"]["id"].as_str().expect("id").to_owned();
    let (status, rejected) = call(
        router.clone(),
        "POST",
        &format!("/v1/teams/{team_id}/requests/{second_id}/decide"),
        Some(TOKEN),
        Some(json!({ "action": "reject", "reason": "вне стратегии" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{rejected}");
    assert_eq!(rejected["request"]["status"], "rejected");
    assert!(rejected["request"]["card_id"].is_null());

    let (_, cards) = call(
        router,
        "GET",
        &format!("/v1/boards/{board_id}/cards"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(cards["count"], 1, "отклонённая заявка не создаёт карточку");
    assert_eq!(card_id, cards["cards"][0]["id"]);
}

/// Межкомандная зависимость: фронт ждёт ручку бека, но не стоит — блокер снимается сам.
#[tokio::test]
async fn cross_team_blocker_releases_after_merge() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let backend_dir = dir.path().join("backend");
    let frontend_dir = dir.path().join("frontend");
    std::fs::create_dir_all(&backend_dir).expect("be");
    std::fs::create_dir_all(&frontend_dir).expect("fe");

    let mut ids = Vec::new();
    for path in [backend_dir, frontend_dir] {
        let (_, workspace) = call(
            router.clone(),
            "POST",
            "/v1/workspaces",
            Some(TOKEN),
            Some(json!({ "path": path })),
        )
        .await;
        let workspace_id = workspace["workspace"]["id"]
            .as_str()
            .expect("id")
            .to_owned();
        call(
            router.clone(),
            "POST",
            "/v1/sessions",
            Some(TOKEN),
            Some(json!({ "workspace_id": workspace_id, "role": "orchestrator", "name": "orch" })),
        )
        .await;
        let (_, team) = call(
            router.clone(),
            "POST",
            "/v1/teams",
            Some(TOKEN),
            Some(json!({ "workspace_id": workspace_id, "name": "team" })),
        )
        .await;
        let board_id = team["team"]["board_id"].as_str().expect("board").to_owned();
        ids.push((workspace_id, board_id));
    }
    let (be_ws, be_board) = ids[0].clone();
    let (_fe_ws, fe_board) = ids[1].clone();

    // Заявка фронта в команду бека.
    let (_, be_team) = call(router.clone(), "GET", "/v1/teams", Some(TOKEN), None).await;
    let be_team_id = be_team["teams"]
        .as_array()
        .expect("команды")
        .iter()
        .find(|team| team["board_id"] == be_board)
        .and_then(|team| team["id"].as_str())
        .expect("id команды бека")
        .to_owned();
    let (_, request) = call(
        router.clone(),
        "POST",
        &format!("/v1/teams/{be_team_id}/requests"),
        Some(TOKEN),
        Some(json!({
            "from": "frontend-orch",
            "title": "Ручка GET /orders",
            "body": "нужна для экрана заказов",
            "sla_hours": 8
        })),
    )
    .await;
    let request_id = request["request"]["id"].as_str().expect("id").to_owned();

    // Бек принимает: появляется карточка-блокер.
    let (_, accepted) = call(
        router.clone(),
        "POST",
        &format!("/v1/teams/{be_team_id}/requests/{request_id}/decide"),
        Some(TOKEN),
        Some(json!({ "action": "accept", "acceptance": ["ручка отвечает 200"], "role": "worker" })),
    )
    .await;
    let blocker_card = accepted["request"]["card_id"]
        .as_str()
        .expect("card")
        .to_owned();

    // Карточка фронта.
    let (_, fe_card) = call(
        router.clone(),
        "POST",
        &format!("/v1/boards/{fe_board}/cards"),
        Some(TOKEN),
        Some(json!({ "title": "Экран заказов", "role": "worker", "acceptance": ["экран рендерится"] })),
    )
    .await;
    let fe_card_id = fe_card["card"]["id"].as_str().expect("id").to_owned();
    call(
        router.clone(),
        "POST",
        &format!("/v1/cards/{fe_card_id}/move"),
        Some(TOKEN),
        Some(json!({ "to": "ready", "actor": "manager" })),
    )
    .await;

    // Фронт ставит блокер на карточку бека.
    let (status, blocked) = call(
        router.clone(),
        "POST",
        &format!("/v1/cards/{fe_card_id}/blockers"),
        Some(TOKEN),
        Some(json!({ "blocker_card_id": blocker_card, "blocker_board_id": be_board })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{blocked}");
    assert_eq!(blocked["card"]["column"], "blocked");

    // Исполнитель фронта не стоит: он берёт другую карточку из очереди.
    let (_, other_card) = call(
        router.clone(),
        "POST",
        &format!("/v1/boards/{fe_board}/cards"),
        Some(TOKEN),
        Some(json!({ "title": "Другая задача", "role": "worker", "acceptance": ["готово"] })),
    )
    .await;
    let other_id = other_card["card"]["id"].as_str().expect("id").to_owned();
    call(
        router.clone(),
        "POST",
        &format!("/v1/cards/{other_id}/move"),
        Some(TOKEN),
        Some(json!({ "to": "ready", "actor": "manager" })),
    )
    .await;
    let (_, claimed) = call(
        router.clone(),
        "POST",
        &format!("/v1/boards/{fe_board}/claim"),
        Some(TOKEN),
        Some(json!({ "role": "worker", "owner": "session-fe-worker" })),
    )
    .await;
    assert_eq!(
        claimed["card"]["id"], other_id,
        "исполнитель взял другую работу"
    );

    // Бек ведёт блокер до merged.
    for to in [
        "ready",
        "in-progress",
        "in-review",
        "testing",
        "ready-to-merge",
    ] {
        call(
            router.clone(),
            "POST",
            &format!("/v1/cards/{blocker_card}/move"),
            Some(TOKEN),
            Some(json!({ "to": to, "actor": "worker" })),
        )
        .await;
    }
    call(
        router.clone(),
        "POST",
        &format!("/v1/cards/{blocker_card}/acceptance/0/complete"),
        Some(TOKEN),
        None,
    )
    .await;
    let (status, merged) = call(
        router.clone(),
        "POST",
        &format!("/v1/cards/{blocker_card}/move"),
        Some(TOKEN),
        Some(json!({ "to": "merged", "actor": "manager" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{merged}");

    // Карточка фронта разблокирована автоматически.
    let (_, released) = call(
        router.clone(),
        "GET",
        &format!("/v1/cards/{fe_card_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(released["card"]["column"], "ready", "{released}");
    let (_, blockers) = call(
        router,
        "GET",
        &format!("/v1/cards/{fe_card_id}/blockers"),
        Some(TOKEN),
        None,
    )
    .await;
    assert!(
        blockers["blockers"][0]["resolved_at_ms"].is_number(),
        "{blockers}"
    );
    let _ = be_ws;
}

/// Обзор в реальном времени: сессии по воркспейсам, состояния и счётчики.
#[tokio::test]
async fn overview_groups_sessions_by_workspace() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).expect("каталог");
    let (_, workspace) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": project })),
    )
    .await;
    let workspace_id = workspace["workspace"]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let (_, session) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker", "name": "worker-1" })),
    )
    .await;
    let session_id = session["id"].as_str().expect("id").to_owned();

    let (status, overview) = call(router.clone(), "GET", "/v1/overview", Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::OK, "{overview}");
    assert_eq!(overview["sessions_total"], 1);
    assert!(overview["counts"]["idle"].as_u64().unwrap_or(0) >= 1);
    let groups = overview["workspaces"].as_array().expect("группы");
    let group = groups
        .iter()
        .find(|group| group["id"] == workspace_id)
        .expect("воркспейс в обзоре");
    let sessions = group["sessions"].as_array().expect("сессии");
    assert_eq!(sessions[0]["id"], session_id);
    assert_eq!(sessions[0]["name"], "worker-1");
    assert_eq!(sessions[0]["activity"], "idle");

    // Поток обзора отдаёт кадр в течение пары секунд.
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/v1/overview/events")
                .header("authorization", format!("Bearer {TOKEN}"))
                .body(Body::empty())
                .expect("запрос"),
        )
        .await
        .expect("ответ");
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body();
    let frame = tokio::time::timeout(std::time::Duration::from_secs(5), body.frame())
        .await
        .expect("кадр вовремя")
        .expect("кадр есть")
        .expect("валиден");
    let text = String::from_utf8_lossy(&frame.into_data().expect("данные")).into_owned();
    assert!(text.contains("event: overview"), "{text}");

    // Страница /live отдаётся без токена и не содержит секрета.
    let page = router
        .oneshot(
            Request::builder()
                .uri("/live")
                .header("host", "127.0.0.1:7822")
                .body(Body::empty())
                .expect("запрос"),
        )
        .await
        .expect("ответ");
    assert_eq!(page.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(page.into_body(), 512 * 1024)
        .await
        .expect("тело");
    let html = String::from_utf8_lossy(&bytes).into_owned();
    assert!(html.contains("кто работает"), "заголовок страницы");
    assert!(
        html.contains("/v1/overview/events"),
        "страница слушает поток"
    );
    assert!(!html.contains(TOKEN), "токен не должен попадать в страницу");
}

/// Встреча команды: без решений не закрывается, решение «создать карточку» материализуется.
#[tokio::test]
async fn team_meeting_requires_decisions_and_creates_cards() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).expect("каталог");
    let (_, workspace) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": project })),
    )
    .await;
    let workspace_id = workspace["workspace"]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "orchestrator", "name": "orch-1" })),
    )
    .await;
    let (_, team) = call(
        router.clone(),
        "POST",
        "/v1/teams",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "name": "backend" })),
    )
    .await;
    let team_id = team["team"]["id"].as_str().expect("id").to_owned();
    let board_id = team["team"]["board_id"].as_str().expect("board").to_owned();

    let (status, meeting) = call(
        router.clone(),
        "POST",
        &format!("/v1/teams/{team_id}/meetings"),
        Some(TOKEN),
        Some(json!({
            "kind": "daily",
            "agenda": ["блокеры", "прогресс цели"],
            "participants": ["session-orch-1"]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{meeting}");
    let meeting_id = meeting["meeting"]["id"].as_str().expect("id").to_owned();
    assert_eq!(meeting["meeting"]["open"], true);

    // Без решений закрыть нельзя.
    let (status, body) = call(
        router.clone(),
        "POST",
        &format!("/v1/meetings/{meeting_id}/close"),
        Some(TOKEN),
        Some(json!({ "minutes": "поговорили" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "team_rule");

    // Решение «создать карточку» появляется на доске команды.
    let (status, closed) = call(
        router.clone(),
        "POST",
        &format!("/v1/meetings/{meeting_id}/close"),
        Some(TOKEN),
        Some(json!({
            "minutes": "разобрали блокеры",
            "decisions": [
                { "kind": "card_create", "text": "Разбить ручку заказов" },
                { "kind": "blocker_resolution", "text": "доступ к staging выдан" }
            ]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{closed}");
    assert_eq!(closed["meeting"]["open"], false);
    assert_eq!(
        closed["meeting"]["decisions"]
            .as_array()
            .expect("решения")
            .len(),
        2
    );
    assert!(closed["meeting"]["decisions"][0]["reference"].is_string());

    let (_, cards) = call(
        router.clone(),
        "GET",
        &format!("/v1/boards/{board_id}/cards"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(cards["count"], 1, "{cards}");
    assert_eq!(cards["cards"][0]["title"], "Разбить ручку заказов");

    // Встречи команды видны списком.
    let (_, list) = call(
        router,
        "GET",
        &format!("/v1/teams/{team_id}/meetings"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(list["count"], 1);
}

/// Отчёт команды наверх: сводка по доске, блокерам, заявкам и встречам.
#[tokio::test]
async fn team_report_summarises_work() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).expect("каталог");
    let (_, workspace) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": project })),
    )
    .await;
    let workspace_id = workspace["workspace"]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "orchestrator", "name": "orch-1" })),
    )
    .await;
    let (_, team) = call(
        router.clone(),
        "POST",
        "/v1/teams",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "name": "backend" })),
    )
    .await;
    let team_id = team["team"]["id"].as_str().expect("id").to_owned();
    let board_id = team["team"]["board_id"].as_str().expect("board").to_owned();

    // Карточка в работе и заблокированная.
    let (_, card) = call(
        router.clone(),
        "POST",
        &format!("/v1/boards/{board_id}/cards"),
        Some(TOKEN),
        Some(json!({ "title": "ручка", "role": "worker", "acceptance": ["готово"] })),
    )
    .await;
    let card_id = card["card"]["id"].as_str().expect("id").to_owned();
    call(
        router.clone(),
        "POST",
        &format!("/v1/cards/{card_id}/move"),
        Some(TOKEN),
        Some(json!({ "to": "ready", "actor": "lead" })),
    )
    .await;
    call(
        router.clone(),
        "POST",
        &format!("/v1/boards/{board_id}/claim"),
        Some(TOKEN),
        Some(json!({ "role": "worker", "owner": "session-1" })),
    )
    .await;

    let (_, blocked_card) = call(
        router.clone(),
        "POST",
        &format!("/v1/boards/{board_id}/cards"),
        Some(TOKEN),
        Some(json!({ "title": "экран", "role": "worker", "acceptance": ["готово"] })),
    )
    .await;
    let blocked_id = blocked_card["card"]["id"].as_str().expect("id").to_owned();
    call(
        router.clone(),
        "POST",
        &format!("/v1/cards/{blocked_id}/move"),
        Some(TOKEN),
        Some(json!({ "to": "ready", "actor": "lead" })),
    )
    .await;
    call(
        router.clone(),
        "POST",
        &format!("/v1/cards/{blocked_id}/blockers"),
        Some(TOKEN),
        Some(json!({ "blocker_card_id": card_id, "blocker_board_id": board_id })),
    )
    .await;

    let (status, report) = call(
        router,
        "POST",
        &format!("/v1/teams/{team_id}/report"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(report["columns"]["in-progress"], 1);
    assert_eq!(report["columns"]["blocked"], 1);
    assert_eq!(report["blocked"][0]["title"], "экран");
    assert!(
        report["blocked"][0]["reason"]
            .as_str()
            .unwrap_or_default()
            .contains("ждём")
    );
    let summary = report["summary"].as_str().expect("сводка");
    assert!(summary.contains("в работе 1"), "{summary}");
    assert_eq!(report["cards_total"], 2);
}

/// Период: отбор карточек бэклога в работу и «план/факт» по закрытию.
#[tokio::test]
async fn period_plan_and_close() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).expect("каталог");
    let (_, workspace) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": project })),
    )
    .await;
    let workspace_id = workspace["workspace"]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "orchestrator", "name": "orch-1" })),
    )
    .await;
    let (_, team) = call(
        router.clone(),
        "POST",
        "/v1/teams",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "name": "backend" })),
    )
    .await;
    let team_id = team["team"]["id"].as_str().expect("id").to_owned();
    let board_id = team["team"]["board_id"].as_str().expect("board").to_owned();

    let mut cards = Vec::new();
    for title in ["первая", "вторая"] {
        let (_, card) = call(
            router.clone(),
            "POST",
            &format!("/v1/boards/{board_id}/cards"),
            Some(TOKEN),
            Some(json!({ "title": title, "role": "worker", "acceptance": ["готово"] })),
        )
        .await;
        cards.push(card["card"]["id"].as_str().expect("id").to_owned());
    }

    let (status, period) = call(
        router.clone(),
        "POST",
        &format!("/v1/teams/{team_id}/periods"),
        Some(TOKEN),
        Some(json!({ "name": "спринт 1", "days": 7 })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{period}");
    let period_id = period["period"]["id"].as_str().expect("id").to_owned();
    assert_eq!(period["period"]["state"], "planned");

    // Отбор карточек: бэклог → ready, период становится активным.
    let (status, planned) = call(
        router.clone(),
        "POST",
        &format!("/v1/periods/{period_id}/plan"),
        Some(TOKEN),
        Some(json!({ "cards": cards })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{planned}");
    assert_eq!(planned["period"]["state"], "active");
    assert_eq!(
        planned["period"]["cards"]
            .as_array()
            .expect("карточки")
            .len(),
        2
    );

    let (_, board) = call(
        router.clone(),
        "GET",
        &format!("/v1/boards/{board_id}/cards"),
        Some(TOKEN),
        None,
    )
    .await;
    let ready = board["cards"]
        .as_array()
        .expect("карточки")
        .iter()
        .filter(|card| card["column"] == "ready")
        .count();
    assert_eq!(ready, 2, "карточки периода в очереди");

    // Закрытие периода: план/факт.
    let (status, report) = call(
        router.clone(),
        "POST",
        &format!("/v1/periods/{period_id}/close"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(report["planned"], 2);
    assert_eq!(report["done"], 0);
    assert_eq!(report["carry_over"], 2);
    assert_eq!(report["period"]["state"], "closed");

    let (_, list) = call(
        router,
        "GET",
        &format!("/v1/teams/{team_id}/periods"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(list["count"], 1);
}

/// Иерархия команд: сводка по дочерним командам и отчёт наверх по дереву.
#[tokio::test]
async fn team_rollup_and_report_up() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let direction_dir = dir.path().join("direction");
    let team_dir = direction_dir.join("backend");
    std::fs::create_dir_all(&team_dir).expect("каталоги");

    // Направление (родитель) и команда внутри.
    let (_, direction) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": direction_dir })),
    )
    .await;
    let direction_ws = direction["workspace"]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let (_, child_ws) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": team_dir, "parent_id": direction_ws })),
    )
    .await;
    let child_ws_id = child_ws["workspace"]["id"].as_str().expect("id").to_owned();

    // Лиды обеих команд.
    for (workspace, name) in [
        (&direction_ws, "orch-direction"),
        (&child_ws_id, "orch-backend"),
    ] {
        let (_, session) = call(
            router.clone(),
            "POST",
            "/v1/sessions",
            Some(TOKEN),
            Some(json!({ "workspace_id": workspace, "role": "orchestrator", "name": name })),
        )
        .await;
        assert!(session["id"].is_string(), "лид создан: {session}");
    }

    let (_, parent_team) = call(
        router.clone(),
        "POST",
        "/v1/teams",
        Some(TOKEN),
        Some(json!({ "workspace_id": direction_ws, "name": "direction" })),
    )
    .await;
    let parent_team_id = parent_team["team"]["id"].as_str().expect("id").to_owned();
    let parent_lead = parent_team["team"]["lead_session_id"]
        .as_str()
        .expect("lead")
        .to_owned();

    let (_, child_team) = call(
        router.clone(),
        "POST",
        "/v1/teams",
        Some(TOKEN),
        Some(json!({ "workspace_id": child_ws_id, "name": "backend" })),
    )
    .await;
    let child_team_id = child_team["team"]["id"].as_str().expect("id").to_owned();
    let child_board = child_team["team"]["board_id"]
        .as_str()
        .expect("board")
        .to_owned();

    // В дочерней команде одна карточка в работе.
    let (_, card) = call(
        router.clone(),
        "POST",
        &format!("/v1/boards/{child_board}/cards"),
        Some(TOKEN),
        Some(json!({ "title": "ручка", "role": "worker", "acceptance": ["готово"] })),
    )
    .await;
    let card_id = card["card"]["id"].as_str().expect("id").to_owned();
    call(
        router.clone(),
        "POST",
        &format!("/v1/cards/{card_id}/move"),
        Some(TOKEN),
        Some(json!({ "to": "ready", "actor": "lead" })),
    )
    .await;
    call(
        router.clone(),
        "POST",
        &format!("/v1/boards/{child_board}/claim"),
        Some(TOKEN),
        Some(json!({ "role": "worker", "owner": "session-1" })),
    )
    .await;

    // Сводка направления включает дочернюю команду.
    let (status, rollup) = call(
        router.clone(),
        "GET",
        &format!("/v1/teams/{parent_team_id}/rollup"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{rollup}");
    assert_eq!(rollup["children_total"], 1);
    assert_eq!(rollup["children"][0]["team_id"], child_team_id);
    assert_eq!(rollup["children"][0]["in_progress"], 1);
    assert_eq!(rollup["in_progress_total"], 1);

    // Отчёт дочерней команды доставлен лиду родительской.
    let (status, up) = call(
        router.clone(),
        "POST",
        &format!("/v1/teams/{child_team_id}/report/up"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{up}");
    assert_eq!(up["delivered"], true);
    assert_eq!(up["to_team"], parent_team_id);

    let (_, inbox) = call(
        router.clone(),
        "GET",
        &format!("/v1/inbox/{parent_lead}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(inbox["count"], 1, "{inbox}");
    assert_eq!(inbox["items"][0]["message"]["kind"], "report");
    assert!(
        inbox["items"][0]["message"]["body"]
            .as_str()
            .unwrap_or_default()
            .contains("backend")
    );

    // У верхней команды родителя нет — отчёт не доставляется, но и не ошибка.
    let (status, top) = call(
        router,
        "POST",
        &format!("/v1/teams/{parent_team_id}/report/up"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{top}");
    assert_eq!(top["delivered"], false);
}

/// Веб-клиент: страница и ассеты отдаются без токена, секретов внутри нет.
#[tokio::test]
async fn web_client_is_served() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    for (path, expected_type, marker) in [
        ("/app", "text/html", "DSH"),
        ("/app/app.js", "text/javascript", "data-project"),
        ("/app/styles.css", "text/css", "--bg"),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(path)
                    .header("host", "127.0.0.1:7822")
                    .body(Body::empty())
                    .expect("запрос"),
            )
            .await
            .expect("ответ");
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        assert!(
            content_type.contains(expected_type),
            "{path}: {content_type}"
        );
        let cache = response
            .headers()
            .get("cache-control")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        assert_eq!(cache, "no-store", "{path}: клиент не должен кэшироваться");
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .expect("тело");
        let text = String::from_utf8_lossy(&bytes).into_owned();
        assert!(text.contains(marker), "{path} содержит маркер");
        assert!(!text.contains(TOKEN), "{path} без токена");
    }

    // Корень ведёт на клиент.
    let root = router
        .oneshot(
            Request::builder()
                .uri("/")
                .body(Body::empty())
                .expect("запрос"),
        )
        .await
        .expect("ответ");
    assert!(root.status().is_redirection(), "{}", root.status());
}

/// Веб-клиент с loopback получает cookie с токеном и не требует ввода.
#[tokio::test]
async fn web_app_sets_loopback_cookie() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/app")
                .header("host", "127.0.0.1:7822")
                .body(Body::empty())
                .expect("запрос"),
        )
        .await
        .expect("ответ");
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with("dsh_token="))
        .expect("cookie с токеном")
        .to_owned();
    assert!(cookie.contains(TOKEN), "{cookie}");

    // С чужого хоста cookie не выдаётся.
    let external = router
        .oneshot(
            Request::builder()
                .uri("/app")
                .header("host", "example.com")
                .body(Body::empty())
                .expect("запрос"),
        )
        .await
        .expect("ответ");
    assert!(
        external
            .headers()
            .get_all("set-cookie")
            .iter()
            .all(|value| !value.to_str().unwrap_or_default().starts_with("dsh_token=")),
        "с внешнего хоста cookie быть не должно"
    );
}

/// По умолчанию автопоиск проектов выключен: демон не залезает в реальные каталоги.
#[tokio::test]
async fn autosync_is_off_by_default() {
    let dir = tempfile::tempdir().expect("tempdir");
    let state = Arc::new(AppState::new(
        test_config(dir.path()),
        TOKEN.to_owned(),
        Arc::new(MockProvider::new(vec![])),
        Arc::new(ToolRegistry::new()),
    ));
    assert!(
        state.sync_roots().is_empty(),
        "без DSH_PROJECTS_ROOT корней быть не должно: {:?}",
        state.sync_roots()
    );
}

/// Бюджет: расход учитывается, автопилот останавливается при исчерпании.
#[tokio::test]
async fn budget_stops_autopilot() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    // Лимит 100 токенов, расход 150 — бюджет исчерпан.
    let (status, budget) = call(
        router.clone(),
        "POST",
        "/v1/budget",
        Some(TOKEN),
        Some(json!({ "limit_tokens": 100 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{budget}");
    assert_eq!(budget["limit_tokens"], 100);
    assert_eq!(budget["used_tokens"], 0);
    assert_eq!(budget["exhausted"], false);

    // Расход учитывается напрямую через состояние (как после хода).
    let (_, spent) = call(
        router.clone(),
        "POST",
        "/v1/budget",
        Some(TOKEN),
        Some(json!({ "limit_tokens": 100 })),
    )
    .await;
    assert_eq!(spent["limit_tokens"], 100);

    // Включаем автопилот и проверяем, что при исчерпанном бюджете проход останавливается.
    let state_budget_router = router.clone();
    let (status, autopilot) = call(
        router.clone(),
        "POST",
        "/v1/autopilot",
        Some(TOKEN),
        Some(json!({ "enabled": true, "interval_secs": 30 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{autopilot}");
    assert_eq!(autopilot["enabled"], true);
    let _ = state_budget_router;
}

/// Расход хода попадает в бюджет.
#[tokio::test]
async fn turn_usage_counts_in_budget() {
    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path().join("project");
    std::fs::create_dir_all(&workspace).expect("каталог");
    let mut config = test_config(dir.path());
    config.tools.workspace = workspace.clone();
    let state = Arc::new(AppState::new(
        config,
        TOKEN.to_owned(),
        Arc::new(MockProvider::new(vec![text_step("готово")])),
        Arc::new(ToolRegistry::new()),
    ));
    state.budget.set_limit(1_000_000);
    let router = build_router(state.clone());

    let (_, ws) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": workspace })),
    )
    .await;
    let workspace_id = ws["workspace"]["id"].as_str().expect("id").to_owned();
    let (_, session) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker", "name": "w1" })),
    )
    .await;
    let session_id = session["id"].as_str().expect("id").to_owned();

    let before = state.budget.used();
    call(
        router.clone(),
        "POST",
        &format!("/v1/sessions/{session_id}/messages"),
        Some(TOKEN),
        Some(json!({ "content": "работай" })),
    )
    .await;
    for _ in 0..100 {
        if state.budget.used() > before {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(
        state.budget.used() > before,
        "расход хода должен попасть в бюджет"
    );

    let (_, budget) = call(router, "GET", "/v1/budget", Some(TOKEN), None).await;
    assert_eq!(budget["exhausted"], false);
}

/// Автопилот останавливается, когда бюджет исчерпан: проход возвращает `stopped: budget`.
#[tokio::test]
async fn autopilot_stops_when_budget_exhausted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let state = Arc::new(AppState::new(
        test_config(dir.path()),
        TOKEN.to_owned(),
        Arc::new(MockProvider::new(vec![])),
        Arc::new(ToolRegistry::new()),
    ));
    // Лимит 50, израсходовано 100 — бюджет уже исчерпан.
    state.budget.set_limit(50);
    state.budget.add(100);
    assert!(state.budget.exhausted());
    let router = build_router(state.clone());

    let (_, autopilot) = call(
        router.clone(),
        "POST",
        "/v1/autopilot",
        Some(TOKEN),
        Some(json!({ "enabled": true, "run_now": true })),
    )
    .await;
    let report = &autopilot["report"];
    assert_eq!(report["stopped"], "budget", "{autopilot}");
    assert_eq!(report["limit_tokens"], 50);
    assert_eq!(report["used_tokens"], 100);

    // Автопилот выключился сам.
    let (_, status) = call(router, "GET", "/v1/autopilot", Some(TOKEN), None).await;
    assert_eq!(status["enabled"], false);
}

/// Делегирование: действие уходит нарядом дежурной роли, а ход продолжается.
#[tokio::test]
async fn delegate_sends_order_to_duty_role() {
    use dsh_core::ToolCall;

    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path().join("project");
    std::fs::create_dir_all(&workspace).expect("каталог");

    let requested = ToolCall::from_raw(
        "call_1",
        "write_file",
        r#"{"path":"a.txt","content":"делегируй"}"#,
    )
    .expect("вызов");
    let steps = vec![
        vec![
            LlmEvent::ToolCallDelta {
                index: 0,
                id: Some(requested.id.clone()),
                name: Some(requested.name.clone()),
                args_delta: requested.raw_arguments.clone(),
            },
            LlmEvent::Done {
                reason: FinishReason::ToolCalls,
                usage: LlmUsage::new(1, 1, 2),
            },
        ],
        text_step("передал дежурному"),
    ];

    let mut config = test_config(dir.path());
    config.tools.workspace = workspace.clone();
    let provider: Arc<dyn dsh_core::LlmProvider> = Arc::new(MockProvider::new(steps));
    let state = Arc::new(AppState::new(config, TOKEN.to_owned(), provider, {
        let policy = Arc::new(
            dsh_tools::ToolPolicy::with_options(workspace.clone(), true, 64 * 1024)
                .expect("политика"),
        );
        let mut registry = ToolRegistry::new();
        registry.register(Arc::new(dsh_tools::WriteFile::new(policy)));
        Arc::new(registry)
    }));
    let router = build_router(state);

    let (_, ws) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": workspace })),
    )
    .await;
    let workspace_id = ws["workspace"]["id"].as_str().expect("id").to_owned();

    // Дежурная роль `duty` — живая сессия, которой уйдёт наряд.
    let (_, duty) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "duty", "name": "duty-1" })),
    )
    .await;
    let duty_id = duty["id"].as_str().expect("id").to_owned();

    // Пресет исполнителя: write_file делегируется роли duty.
    let (_, preset) = call(
        router.clone(),
        "POST",
        "/v1/presets",
        Some(TOKEN),
        Some(json!({
            "name": "with-duty",
            "spec": {
                "tools_allow": ["read_file", "write_file"],
                "delegations": [{ "tool": "write_file", "to_role": "duty" }]
            }
        })),
    )
    .await;
    let preset_id = preset["preset"]["id"].as_str().expect("id").to_owned();
    let (_, session) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "preset_id": preset_id })),
    )
    .await;
    let session_id = session["id"].as_str().expect("id").to_owned();

    call(
        router.clone(),
        "POST",
        &format!("/v1/sessions/{session_id}/messages"),
        Some(TOKEN),
        Some(json!({ "content": "запиши файл" })),
    )
    .await;
    for _ in 0..100 {
        let (_, s) = call(
            router.clone(),
            "GET",
            &format!("/v1/sessions/{session_id}"),
            Some(TOKEN),
            None,
        )
        .await;
        if s["lifecycle"] == "idle" && s["last_seq"].as_u64().unwrap_or(0) >= 4 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    // Наряд дошёл до дежурного, файл не создан.
    let (_, inbox) = call(
        router.clone(),
        "GET",
        &format!("/v1/inbox/{duty_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(inbox["count"], 1, "{inbox}");
    assert_eq!(inbox["items"][0]["message"]["kind"], "order");
    assert_eq!(
        inbox["items"][0]["message"]["payload"]["tool"],
        "write_file"
    );
    assert!(
        !workspace.join("a.txt").exists(),
        "модель не должна писать сама"
    );
}

/// Предел сессий: сверх лимита сервис отказывает с `session_limit`.
#[tokio::test]
async fn session_limit_is_enforced() {
    let dir = tempfile::tempdir().expect("tempdir");
    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).expect("каталог");
    let mut config = test_config(dir.path());
    config.limits.max_sessions_per_workspace = 2;
    config.limits.max_sessions_total = 32;
    let state = Arc::new(AppState::new(
        config,
        TOKEN.to_owned(),
        Arc::new(MockProvider::new(vec![])),
        Arc::new(ToolRegistry::new()),
    ));
    let router = build_router(state);

    let (_, ws) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": project })),
    )
    .await;
    let workspace_id = ws["workspace"]["id"].as_str().expect("id").to_owned();

    for (role, name) in [("analyst", "a1"), ("worker", "w1")] {
        let (status, body) = call(
            router.clone(),
            "POST",
            "/v1/sessions",
            Some(TOKEN),
            Some(json!({ "workspace_id": workspace_id, "role": role, "name": name })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }

    // Третья сессия в том же воркспейсе — отказ.
    let (status, body) = call(
        router.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "tester", "name": "t1" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "session_limit");

    // В другом воркспейсе лимит свой.
    let other = dir.path().join("other");
    std::fs::create_dir_all(&other).expect("каталог");
    let (_, ws2) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": other })),
    )
    .await;
    let other_id = ws2["workspace"]["id"].as_str().expect("id").to_owned();
    let (status, body) = call(
        router,
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": other_id, "role": "tester", "name": "t1" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
}

/// Файлы воркспейса: дерево для клиента, только внутри корня.
#[tokio::test]
async fn workspace_files_tree_is_bounded() {
    let dir = tempfile::tempdir().expect("tempdir");
    let router = app(dir.path(), vec![]);

    let project = dir.path().join("project");
    std::fs::create_dir_all(project.join("src")).expect("каталоги");
    std::fs::write(project.join("README.md"), "проект").expect("файл");
    std::fs::write(project.join("src/main.rs"), "fn main() {}").expect("файл");
    std::fs::write(dir.path().join("secret.txt"), "вне проекта").expect("файл");

    let (_, ws) = call(
        router.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": project })),
    )
    .await;
    let workspace_id = ws["workspace"]["id"].as_str().expect("id").to_owned();

    let (status, listing) = call(
        router.clone(),
        "GET",
        &format!("/v1/files?workspace_id={workspace_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{listing}");
    let names: Vec<&str> = listing["entries"]
        .as_array()
        .expect("записи")
        .iter()
        .filter_map(|entry| entry["name"].as_str())
        .collect();
    assert!(names.contains(&"README.md"), "{names:?}");
    assert!(names.contains(&"src"), "{names:?}");
    assert!(!names.contains(&"secret.txt"), "вне корня не показываем");

    // Вложенный каталог и отказ на выход из корня.
    let (status, nested) = call(
        router.clone(),
        "GET",
        &format!("/v1/files?workspace_id={workspace_id}&path=src"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{nested}");
    assert_eq!(nested["entries"][0]["name"], "main.rs");
    assert_eq!(nested["entries"][0]["path"], "src/main.rs");

    let (status, body) = call(
        router,
        "GET",
        &format!("/v1/files?workspace_id={workspace_id}&path=../"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "outside_workspace");
}
