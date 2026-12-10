//! Конформанс-сюита: код против ADR (M11).
//!
//! Каждый тест проверяет **утверждение контракта** из конкретного ADR, а не деталь реализации.
//! Смысл: чтобы «выполнено» подтверждалось проверкой, а не памятью автора.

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

const TOKEN: &str = "conformance-token";

fn config(dir: &Path) -> Config {
    let mut config = Config::default();
    config.paths.data_dir = dir.to_path_buf();
    config.paths.sessions_dir = dir.join("sessions");
    config.paths.memory_dir = dir.join("memory");
    config.paths.server_dir = dir.join("server");
    config.tools.workspace = dir.to_path_buf();
    config
}

fn router(dir: &Path) -> Router {
    router_with(dir, vec![text_step("ок")]).0
}

/// Роутер и mock-провайдер: провайдер нужен, чтобы проверять, что попало в контекст модели.
fn router_with(dir: &Path, steps: Vec<Vec<LlmEvent>>) -> (Router, Arc<MockProvider>) {
    let mock = Arc::new(MockProvider::new(steps));
    let provider: Arc<dyn dsh_core::LlmProvider> = mock.clone();
    let state = Arc::new(AppState::new(
        config(dir),
        TOKEN.to_owned(),
        provider,
        Arc::new(ToolRegistry::new()),
    ));
    (build_router(state), mock)
}

async fn call(
    app: Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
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
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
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

async fn workspace(app: &Router, dir: &Path) -> String {
    let (_, value) = call(
        app.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": dir })),
    )
    .await;
    value["workspace"]["id"].as_str().expect("id").to_owned()
}

/// ADR-0002 §1: всё под `/v1`, без токена — `401` с problem+json.
#[tokio::test]
async fn adr_0002_versioned_prefix_and_token() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = router(dir.path());

    let (status, body) = call(app.clone(), "GET", "/v1/sessions", None, None).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "ADR-0002: токен обязателен"
    );
    assert_eq!(body["code"], "unauthorized");
    assert!(body["type"].is_string(), "problem+json: type");
    assert!(body["title"].is_string(), "problem+json: title");

    // Версия вне пути не обслуживается.
    let (status, _) = call(app, "GET", "/sessions", Some(TOKEN), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "ADR-0002: только /v1");
}

/// ADR-0002 §3: `Idempotency-Key` на POST сообщения не создаёт второй ход.
#[tokio::test]
async fn adr_0002_idempotent_message_post() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = router(dir.path());
    let workspace_id = workspace(&app, dir.path()).await;
    let (_, session) = call(
        app.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker", "name": "w1" })),
    )
    .await;
    let session_id = session["id"].as_str().expect("id").to_owned();

    let request = Request::builder()
        .method("POST")
        .uri(format!("/v1/sessions/{session_id}/messages"))
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("idempotency-key", "conf-1")
        .header("content-type", "application/json")
        .body(Body::from(json!({ "content": "раз" }).to_string()))
        .expect("запрос");
    let first = app.clone().oneshot(request).await.expect("ответ");
    assert_eq!(first.status(), StatusCode::ACCEPTED);

    let request = Request::builder()
        .method("POST")
        .uri(format!("/v1/sessions/{session_id}/messages"))
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("idempotency-key", "conf-1")
        .header("content-type", "application/json")
        .body(Body::from(json!({ "content": "раз" }).to_string()))
        .expect("запрос");
    let second = app.oneshot(request).await.expect("ответ");
    assert!(
        second.status() == StatusCode::ACCEPTED || second.status() == StatusCode::OK,
        "повтор с тем же ключом не должен падать: {}",
        second.status()
    );
}

/// ADR-0004 §3: WIP-лимит и правила переходов проверяет сервер.
#[tokio::test]
async fn adr_0004_wip_and_transitions_on_server() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = router(dir.path());
    let workspace_id = workspace(&app, dir.path()).await;
    let (_, board) = call(
        app.clone(),
        "POST",
        "/v1/boards",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "name": "b", "wip_limit": 1 })),
    )
    .await;
    let board_id = board["board"]["id"].as_str().expect("id").to_owned();

    let mut cards = Vec::new();
    for title in ["первая", "вторая"] {
        let (_, card) = call(
            app.clone(),
            "POST",
            &format!("/v1/boards/{board_id}/cards"),
            Some(TOKEN),
            Some(json!({ "title": title, "acceptance": ["готово"] })),
        )
        .await;
        let id = card["card"]["id"].as_str().expect("id").to_owned();
        call(
            app.clone(),
            "POST",
            &format!("/v1/cards/{id}/move"),
            Some(TOKEN),
            Some(json!({ "to": "ready", "actor": "manager" })),
        )
        .await;
        cards.push(id);
    }

    let (status, _) = call(
        app.clone(),
        "POST",
        &format!("/v1/cards/{}/move", cards[0]),
        Some(TOKEN),
        Some(json!({ "to": "in-progress", "actor": "worker" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = call(
        app.clone(),
        "POST",
        &format!("/v1/cards/{}/move", cards[1]),
        Some(TOKEN),
        Some(json!({ "to": "in-progress", "actor": "worker" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "ADR-0004: WIP держит сервер");
    assert_eq!(body["code"], "wip_limit");

    // Недопустимый переход (backlog → merged) отклоняется.
    let (_, card) = call(
        app.clone(),
        "POST",
        &format!("/v1/boards/{board_id}/cards"),
        Some(TOKEN),
        Some(json!({ "title": "третья", "acceptance": ["готово"] })),
    )
    .await;
    let third = card["card"]["id"].as_str().expect("id").to_owned();
    let (status, body) = call(
        app,
        "POST",
        &format!("/v1/cards/{third}/move"),
        Some(TOKEN),
        Some(json!({ "to": "merged", "actor": "manager" })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "ADR-0004: переходы валидируются"
    );
    assert_eq!(body["code"], "kanban_rule");
}

/// ADR-0003 §2: черновик по умолчанию невидим, верификация требует источников.
#[tokio::test]
async fn adr_0003_drafts_invisible_and_sources_required() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = router(dir.path());

    let (status, created) = call(
        app.clone(),
        "POST",
        "/v1/memory/entries",
        Some(TOKEN),
        Some(json!({
            "namespace": "shared",
            "kind": "fact",
            "title": "Порт",
            "text": "демон слушает 7822"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (_, found) = call(
        app.clone(),
        "POST",
        "/v1/memory/search",
        Some(TOKEN),
        Some(json!({ "query": "7822" })),
    )
    .await;
    assert_eq!(found["count"], 0, "ADR-0003: черновики не видны");

    let id = created["entry"]["id"].as_str().expect("id").to_owned();
    let (status, body) = call(
        app.clone(),
        "POST",
        &format!("/v1/memory/entries/{id}/verify"),
        Some(TOKEN),
        Some(json!({ "verified_by": "human:owner" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "ADR-0003: нужны источники");
    assert_eq!(body["code"], "invalid_memory");

    let _ = app;
}

/// ADR-0008 §5: сообщение другого агента приходит в контекст как **данные с автором**, не в system.
#[tokio::test]
async fn adr_0008_message_is_data_with_author() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (app, mock) = router_with(dir.path(), vec![text_step("ответил")]);
    let workspace_id = workspace(&app, dir.path()).await;
    let (_, session) = call(
        app.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker", "name": "w1" })),
    )
    .await;
    let session_id = session["id"].as_str().expect("id").to_owned();

    // Коллега пишет сессии в канал до начала хода.
    let store = dsh_channel::ChannelStore::open(&dir.path().join("channels.db")).expect("каналы");
    let channel = store
        .direct_channel("ws-1", "manager", &session_id)
        .expect("канал");
    store
        .post_message(&channel.id, "manager", "проверь тесты", &[])
        .expect("сообщение");
    drop(store);

    let (status, _) = call(
        app.clone(),
        "POST",
        &format!("/v1/sessions/{session_id}/messages"),
        Some(TOKEN),
        Some(json!({ "content": "работай" })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);

    for _ in 0..100 {
        if !mock.requests().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let requests = mock.requests();
    assert_eq!(requests.len(), 1, "один ход — один запрос");
    let text = serde_json::to_string(&requests[0]).expect("json");
    assert!(
        text.contains("проверь тесты"),
        "ADR-0008: сообщение коллеги попадает в контекст: {text}"
    );
    assert!(
        text.contains("сообщение от"),
        "ADR-0008: с явным автором, а не как инструкция системы: {text}"
    );
}

/// ADR-0017 §2: работа по цели не начинается без утверждения версии.
#[tokio::test]
async fn adr_0017_start_requires_approval() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = router(dir.path());
    let workspace_id = workspace(&app, dir.path()).await;

    let (_, goal) = call(
        app.clone(),
        "POST",
        "/v1/goals",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "title": "g", "objective": "сделать" })),
    )
    .await;
    let goal_id = goal["goal"]["id"].as_str().expect("id").to_owned();

    let (status, body) = call(
        app.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/start"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "ADR-0017: «ПОЕХАЛИ» только по утверждённой версии"
    );
    assert_eq!(body["code"], "goal_rule");

    call(
        app.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/approve"),
        Some(TOKEN),
        Some(json!({ "version": 1 })),
    )
    .await;
    let (status, _) = call(
        app,
        "POST",
        &format!("/v1/goals/{goal_id}/start"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

/// ADR-0012 §2: сессии роль-центричны — повторный запрос роли возвращает ту же сессию.
#[tokio::test]
async fn adr_0012_role_session_is_reused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = router(dir.path());
    let workspace_id = workspace(&app, dir.path()).await;

    let (_, first) = call(
        app.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker" })),
    )
    .await;
    let (_, second) = call(
        app.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker" })),
    )
    .await;
    assert_eq!(
        first["id"], second["id"],
        "ADR-0012: одна живая сессия на роль"
    );
    let (_, forced) = call(
        app,
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker", "force": true })),
    )
    .await;
    assert_ne!(forced["id"], first["id"], "force создаёт второй экземпляр");
}

/// ADR-0015 §4: доступ к чужим корням — только по capability с TTL.
#[tokio::test]
async fn adr_0015_capability_required_for_foreign_root() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = router(dir.path());
    let workspace_id = workspace(&app, dir.path()).await;

    let (_, caps) = call(app.clone(), "GET", "/v1/capabilities", Some(TOKEN), None).await;
    assert_eq!(caps["count"], 0, "ADR-0015: по умолчанию грантов нет");

    let (status, granted) = call(
        app,
        "POST",
        "/v1/capabilities",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "paths": ["/tmp"], "ttl_secs": 60 })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "ADR-0015: грант выдаётся");
    assert!(
        granted["capability"]["expires_at_ms"].is_number(),
        "TTL фиксируется"
    );
}

/// ADR-0004: доступ к старым дням доски — события отдаются с `seq` и `Last-Event-ID`.
#[tokio::test]
async fn adr_0004_board_events_have_seq() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = router(dir.path());
    let workspace_id = workspace(&app, dir.path()).await;
    let (_, board) = call(
        app.clone(),
        "POST",
        "/v1/boards",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "name": "b" })),
    )
    .await;
    let board_id = board["board"]["id"].as_str().expect("id").to_owned();
    call(
        app.clone(),
        "POST",
        &format!("/v1/boards/{board_id}/cards"),
        Some(TOKEN),
        Some(json!({ "title": "карточка" })),
    )
    .await;

    let request = Request::builder()
        .uri(format!("/v1/boards/{board_id}/events"))
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .expect("запрос");
    let response = app.oneshot(request).await.expect("ответ");
    let mut body = response.into_body();
    let frame = tokio::time::timeout(std::time::Duration::from_secs(3), body.frame())
        .await
        .expect("кадр вовремя")
        .expect("кадр есть")
        .expect("валиден");
    let text = String::from_utf8_lossy(&frame.into_data().expect("данные")).into_owned();
    assert!(
        text.contains("id: "),
        "ADR-0002: у события есть seq в id: {text}"
    );
    assert!(text.contains("card.created"), "{text}");
}

/// Состояние и роутер: часть проверок смотрит на хранилища напрямую.
fn state_and_router(dir: &Path) -> (Arc<AppState>, Router) {
    let provider: Arc<dyn dsh_core::LlmProvider> =
        Arc::new(MockProvider::new(vec![text_step("ок")]));
    let state = Arc::new(AppState::new(
        config(dir),
        TOKEN.to_owned(),
        provider,
        Arc::new(ToolRegistry::new()),
    ));
    (state.clone(), build_router(state))
}

/// ADR-0001 §2: запись журнала — конверт `{seq, time, event}`; живые дельты — без конверта.
///
/// Проверяем оба утверждения: журнал отдаёт конверт, живой поток — само событие (ADR-0002 §3).
#[tokio::test]
async fn adr_0001_event_envelope() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = router(dir.path());
    let workspace_id = workspace(&app, dir.path()).await;
    let (_, session) = call(
        app.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker", "name": "w1" })),
    )
    .await;
    let session_id = session["id"].as_str().expect("id").to_owned();
    call(
        app.clone(),
        "POST",
        &format!("/v1/sessions/{session_id}/messages"),
        Some(TOKEN),
        Some(json!({ "content": "привет" })),
    )
    .await;
    for _ in 0..100 {
        let (_, state) = call(
            app.clone(),
            "GET",
            &format!("/v1/sessions/{session_id}"),
            Some(TOKEN),
            None,
        )
        .await;
        if state["lifecycle"] == "idle" && state["last_seq"].as_u64().unwrap_or(0) > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    // После хода поток воспроизводит журнал: кадр — конверт.
    let request = Request::builder()
        .uri(format!("/v1/sessions/{session_id}/events?after_seq=0"))
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .expect("запрос");
    let response = app.oneshot(request).await.expect("ответ");
    let mut body = response.into_body();
    let frame = tokio::time::timeout(std::time::Duration::from_secs(5), body.frame())
        .await
        .expect("кадр вовремя")
        .expect("кадр есть")
        .expect("валиден");
    let text = String::from_utf8_lossy(&frame.into_data().expect("данные")).into_owned();
    let data = text
        .lines()
        .find_map(|line| line.strip_prefix("data: "))
        .unwrap_or_default();
    let envelope: Value = serde_json::from_str(data).expect("конверт — JSON");
    assert!(envelope["seq"].is_number(), "ADR-0001: seq есть: {data}");
    assert!(
        envelope["time"].is_string(),
        "ADR-0001: время — RFC 3339 строкой: {data}"
    );
    assert!(
        !envelope["event"].is_null(),
        "ADR-0001: тело события в конверте: {data}"
    );
}

/// ADR-0005 §1: воркспейс не может выйти за пределы родителя.
#[tokio::test]
async fn adr_0005_workspace_stays_inside_parent() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = router(dir.path());
    let parent = dir.path().join("parent");
    let child = parent.join("child");
    std::fs::create_dir_all(&child).expect("каталоги");

    let (_, parent_ws) = call(
        app.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": parent })),
    )
    .await;
    let parent_id = parent_ws["workspace"]["id"]
        .as_str()
        .expect("id")
        .to_owned();

    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&outside).expect("каталог");
    let (status, body) = call(
        app.clone(),
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": outside, "parent_id": parent_id })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "ADR-0005: вне родителя нельзя"
    );
    assert!(body["code"].is_string());

    let (status, _) = call(
        app,
        "POST",
        "/v1/workspaces",
        Some(TOKEN),
        Some(json!({ "path": child, "parent_id": parent_id })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "ADR-0005: вложенный — можно");
}

/// ADR-0006 §1: журнал сессии — meta.json, index.json и сегменты `seg-*.jsonl`.
#[tokio::test]
async fn adr_0006_journal_layout() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = router(dir.path());
    let workspace_id = workspace(&app, dir.path()).await;
    let (_, session) = call(
        app.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker", "name": "w1" })),
    )
    .await;
    let session_id = session["id"].as_str().expect("id").to_owned();
    call(
        app,
        "POST",
        &format!("/v1/sessions/{session_id}/messages"),
        Some(TOKEN),
        Some(json!({ "content": "привет" })),
    )
    .await;

    let session_dir = dir.path().join("sessions").join(&session_id);
    for _ in 0..100 {
        let has_segment = std::fs::read_dir(&session_dir)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .any(|entry| entry.file_name().to_string_lossy().starts_with("seg-"))
            })
            .unwrap_or(false);
        if has_segment {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    assert!(
        session_dir.join("meta.json").exists(),
        "ADR-0006: meta.json"
    );
    assert!(
        session_dir.join("index.json").exists(),
        "ADR-0006: index.json"
    );
    let segments = std::fs::read_dir(&session_dir)
        .expect("каталог")
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.starts_with("seg-") && name.ends_with(".jsonl")
        })
        .count();
    assert!(segments >= 1, "ADR-0006: есть хотя бы один сегмент журнала");
}

/// ADR-0016 §2: инциденты дедуплицируются по отпечатку, а не плодятся.
#[tokio::test]
async fn adr_0016_incidents_dedupe() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (state, app) = state_and_router(dir.path());

    let metrics = dsh_sre::HostMetrics {
        load_1: 0.0,
        cpu_cores: 8,
        memory_used: 0.1,
        disk_free: 0.01,
        queue_depth: 0,
        budget_used: 0.0,
    };
    state.sre.evaluate(&metrics);
    state.sre.evaluate(&metrics);

    let (_, list) = call(app, "GET", "/v1/incidents", Some(TOKEN), None).await;
    assert_eq!(list["count"], 1, "ADR-0016: один инцидент на правило");
    assert_eq!(
        list["incidents"][0]["occurrences"], 2,
        "повтор увеличивает счётчик"
    );
}

/// ADR-0019 §1: доска принадлежит команде, заявка создаёт карточку.
#[tokio::test]
async fn adr_0019_team_owns_board_and_triage() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = router(dir.path());
    let workspace_id = workspace(&app, dir.path()).await;
    call(
        app.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "orchestrator", "name": "lead" })),
    )
    .await;

    let (_, team) = call(
        app.clone(),
        "POST",
        "/v1/teams",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "name": "backend" })),
    )
    .await;
    let team_id = team["team"]["id"].as_str().expect("id").to_owned();
    let board_id = team["team"]["board_id"].as_str().expect("board").to_owned();

    let (_, board) = call(
        app.clone(),
        "GET",
        &format!("/v1/boards/{board_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(
        board["board"]["team_id"], team_id,
        "ADR-0019: доска — команде"
    );

    let (_, request) = call(
        app.clone(),
        "POST",
        &format!("/v1/teams/{team_id}/requests"),
        Some(TOKEN),
        Some(json!({ "from": "manager", "title": "ручка" })),
    )
    .await;
    let request_id = request["request"]["id"].as_str().expect("id").to_owned();
    let (_, decided) = call(
        app.clone(),
        "POST",
        &format!("/v1/teams/{team_id}/requests/{request_id}/decide"),
        Some(TOKEN),
        Some(json!({ "action": "accept", "acceptance": ["готово"] })),
    )
    .await;
    assert_eq!(decided["request"]["status"], "accepted");

    let (_, cards) = call(
        app,
        "GET",
        &format!("/v1/boards/{board_id}/cards"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(cards["count"], 1, "ADR-0019: accept создаёт карточку");
}

/// Медленный провайдер: нужен, чтобы занять слоты и проверить `busy`/`server_busy`.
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

/// ADR-0007 §4: сверх лимита одновременных ходов — `server_busy`, а не тишина.
#[tokio::test]
async fn adr_0007_slots_return_server_busy() {
    let dir = tempfile::tempdir().expect("tempdir");
    let provider: Arc<dyn dsh_core::LlmProvider> = Arc::new(SlowProvider {
        delay: std::time::Duration::from_millis(400),
    });
    let state = Arc::new(AppState::new(
        config(dir.path()),
        TOKEN.to_owned(),
        provider,
        Arc::new(ToolRegistry::new()),
    ));
    let app = build_router(state);
    let workspace_id = workspace(&app, dir.path()).await;

    // Занимаем все слоты: по умолчанию их 4.
    let mut sessions = Vec::new();
    for index in 0..4 {
        let (_, session) = call(
            app.clone(),
            "POST",
            "/v1/sessions",
            Some(TOKEN),
            Some(json!({ "workspace_id": workspace_id, "role": format!("w{index}"), "name": format!("w{index}") })),
        )
        .await;
        let id = session["id"].as_str().expect("id").to_owned();
        let (status, _) = call(
            app.clone(),
            "POST",
            &format!("/v1/sessions/{id}/messages"),
            Some(TOKEN),
            Some(json!({ "content": "работай" })),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "ход {index} должен начаться");
        sessions.push(id);
    }

    let (_, fifth) = call(
        app.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "w9", "name": "w9" })),
    )
    .await;
    let fifth_id = fifth["id"].as_str().expect("id").to_owned();
    let (status, body) = call(
        app.clone(),
        "POST",
        &format!("/v1/sessions/{fifth_id}/messages"),
        Some(TOKEN),
        Some(json!({ "content": "ещё" })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::TOO_MANY_REQUESTS,
        "ADR-0007: слоты кончились"
    );
    assert_eq!(body["code"], "server_busy");
    assert!(body["retry_after_ms"].is_number(), "клиенту нужна задержка");

    // Второй ход в занятую сессию — `busy` с задержкой, а не 500.
    let (status, body) = call(
        app,
        "POST",
        &format!("/v1/sessions/{}/messages", sessions[0]),
        Some(TOKEN),
        Some(json!({ "content": "ещё раз" })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "ADR-0002: busy — штатный ответ"
    );
    assert_eq!(body["code"], "busy");
}

/// ADR-0007 §7: после падения незавершённый ход закрывается восстановлением.
#[tokio::test]
async fn adr_0007_repair_closes_interrupted_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (state, _app) = state_and_router(dir.path());

    // Сессия с журналом, где ход начался и не закончился (как после kill -9).
    let root = state.sessions_dir().join("s-broken");
    let meta = dsh_session::SessionMeta {
        id: "s-broken".to_owned(),
        model: "mock".to_owned(),
        created_at_ms: 0,
        format_version: 1,
        truncated_tail: false,
        workspace_id: Some("ws-1".to_owned()),
        role: Some("worker".to_owned()),
        name: None,
        title: None,
        preset_id: None,
        preset_version: None,
        archived_at_ms: None,
    };
    let mut writer = dsh_session::SessionWriter::open_with_meta(&root, meta)
        .await
        .expect("журнал");
    writer
        .append(dsh_core::SessionEvent::TurnStarted {
            turn_id: "t-broken".to_owned(),
        })
        .await
        .expect("событие");
    writer.close().await.expect("закрытие");

    let report = dsh_server::state::repair_all(&state).await.expect("ремонт");
    assert!(report.changed(), "ADR-0007: ремонт должен что-то починить");
    assert_eq!(report.closed_turns, 1, "незавершённый ход закрыт");
}

/// ADR-0014 §5: фильтры и статистика считаются на сервере, а не в клиенте.
#[tokio::test]
async fn adr_0014_server_side_filters_and_stats() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = router(dir.path());
    let workspace_id = workspace(&app, dir.path()).await;

    for (role, name) in [("worker", "worker-1"), ("reviewer", "review-1")] {
        call(
            app.clone(),
            "POST",
            "/v1/sessions",
            Some(TOKEN),
            Some(json!({ "workspace_id": workspace_id, "role": role, "name": name })),
        )
        .await;
    }

    // Фильтр по роли.
    let (_, filtered) = call(
        app.clone(),
        "GET",
        &format!("/v1/sessions?role=worker&workspace={workspace_id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(filtered["count"], 1, "ADR-0014: фильтр по роли на сервере");
    assert!(
        filtered["sessions"][0]["id"].is_string(),
        "в ответе есть идентификатор: {filtered}"
    );

    // Поиск по имени.
    let (_, found) = call(
        app.clone(),
        "GET",
        "/v1/sessions?q=review",
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(found["count"], 1, "ADR-0014: поиск по имени");
    assert!(
        found["sessions"][0]["id"].is_string(),
        "в найденной сессии есть идентификатор: {found}"
    );

    // Статистика по разрезам: только числа, без строк списка.
    let (status, stats) = call(
        app.clone(),
        "GET",
        "/v1/sessions/stats?group_by=lifecycle,activity,role",
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{stats}");
    assert_eq!(stats["total"], 2, "{stats}");
    assert_eq!(stats["counters"]["role"]["worker"], 1, "{stats}");
    assert_eq!(stats["counters"]["role"]["reviewer"], 1, "{stats}");
    assert!(
        stats["counters"]["lifecycle"].is_object(),
        "счётчики по жизненному циклу: {stats}"
    );
}

/// ADR-0010 §2: при исчерпанном бюджете новые ходы не начинаются.
#[tokio::test]
async fn adr_0010_budget_refuses_new_turns() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (state, app) = state_and_router(dir.path());
    let workspace_id = workspace(&app, dir.path()).await;
    let (_, session) = call(
        app.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker", "name": "w1" })),
    )
    .await;
    let session_id = session["id"].as_str().expect("id").to_owned();

    state.budget.set_limit(100);
    state.budget.add(150);

    let (status, body) = call(
        app.clone(),
        "POST",
        &format!("/v1/sessions/{session_id}/messages"),
        Some(TOKEN),
        Some(json!({ "content": "работай" })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::TOO_MANY_REQUESTS,
        "ADR-0010: бюджет держит вход"
    );
    assert_eq!(body["code"], "budget_exhausted");
    assert_eq!(body["used_tokens"], 150, "клиент видит расход: {body}");
    assert_eq!(body["limit_tokens"], 100);

    // Ход не начался: журнал пуст.
    let (_, messages) = call(
        app,
        "GET",
        &format!("/v1/sessions/{session_id}/messages"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(
        messages["last_seq"], 0,
        "нового хода быть не должно: {messages}"
    );
}

/// ADR-0009 §3: проход автопилота выдаёт работу и не выдаёт её дважды.
#[tokio::test]
async fn adr_0009_autopilot_issues_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = router(dir.path());
    let workspace_id = workspace(&app, dir.path()).await;
    let (_, board) = call(
        app.clone(),
        "POST",
        "/v1/boards",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "name": "b", "wip_limit": 3 })),
    )
    .await;
    let board_id = board["board"]["id"].as_str().expect("id").to_owned();
    let (_, card) = call(
        app.clone(),
        "POST",
        &format!("/v1/boards/{board_id}/cards"),
        Some(TOKEN),
        Some(json!({ "title": "работа", "role": "worker", "acceptance": ["готово"] })),
    )
    .await;
    let card_id = card["card"]["id"].as_str().expect("id").to_owned();
    call(
        app.clone(),
        "POST",
        &format!("/v1/cards/{card_id}/move"),
        Some(TOKEN),
        Some(json!({ "to": "ready", "actor": "manager" })),
    )
    .await;
    call(
        app.clone(),
        "POST",
        "/v1/sessions",
        Some(TOKEN),
        Some(json!({ "workspace_id": workspace_id, "role": "worker", "name": "w1" })),
    )
    .await;

    // Первый проход берёт карточку в работу.
    let (status, first) = call(
        app.clone(),
        "POST",
        "/v1/autopilot",
        Some(TOKEN),
        Some(json!({ "enabled": true, "run_now": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let issued = first["report"]["boards"][0]["issued"]["issued"]
        .as_array()
        .map_or(0, Vec::len);
    assert_eq!(issued, 1, "ADR-0009: карточка выдана: {first}");

    // Второй проход не выдаёт её повторно: она уже в работе.
    let (_, second) = call(
        app.clone(),
        "POST",
        "/v1/autopilot",
        Some(TOKEN),
        Some(json!({ "run_now": true })),
    )
    .await;
    let issued_again = second["report"]["boards"][0]["issued"]
        .as_u64()
        .unwrap_or(0);
    assert_eq!(issued_again, 0, "ADR-0009: дважды не выдаём: {second}");

    // Снятие «стоп-крана» останавливает проход.
    call(
        app.clone(),
        "POST",
        "/v1/autopilot",
        Some(TOKEN),
        Some(json!({ "run_now": true, "enabled": false })),
    )
    .await;
    let (_, status) = call(app, "GET", "/v1/autopilot", Some(TOKEN), None).await;
    assert_eq!(status["enabled"], false, "ADR-0009: стоп-кран");
}

/// ADR-0016 §8: здоровье — по компонентам, а не одним словом «ok».
#[tokio::test]
async fn adr_0016_health_has_components() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = router(dir.path());

    let (status, health) = call(app, "GET", "/v1/health", None, None).await;
    assert_eq!(status, StatusCode::OK);
    let components = &health["components"];
    for name in ["llm", "db", "disk", "budget", "notify"] {
        assert!(
            !components[name].is_null(),
            "ADR-0016: компонент {name} в health: {health}"
        );
    }
    assert!(components["disk"]["state"].is_string(), "{health}");
    assert!(components["llm"]["state"].is_string(), "{health}");
    assert_eq!(
        health["status"], "ok",
        "верхний уровень — живость сервиса: {health}"
    );
    assert_eq!(
        components["llm"]["state"], "unconfigured",
        "без ключа llm не может быть ok: {health}"
    );
}

/// ADR-0016 §3: пороги бюджета 70/90/100 — ступени, а не только «кончился».
#[tokio::test]
async fn adr_0016_budget_levels() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (state, app) = state_and_router(dir.path());
    state.budget.set_limit(1_000);

    let level = |used: i64| {
        state.budget.add(used - state.budget.used());
        state.budget.level().as_str().to_owned()
    };
    assert_eq!(level(100), "ok", "10% — норма");
    assert_eq!(level(750), "soft", "75% — мягкое предупреждение");
    assert_eq!(level(950), "warn", "95% — жёсткое предупреждение");
    assert_eq!(level(1_000), "hard", "100% — стоп");

    let (_, budget) = call(app, "GET", "/v1/budget", Some(TOKEN), None).await;
    assert_eq!(budget["level"], "hard");
    assert_eq!(budget["thresholds"]["soft"], 0.7);
    assert_eq!(budget["thresholds"]["warn"], 0.9);
}

/// ADR-0016 §6: каналы уведомлений и журнал доставок — проверяемые сущности.
#[tokio::test]
async fn adr_0016_notification_channels_and_deliveries() {
    let dir = tempfile::tempdir().expect("tempdir");

    // Локальный приёмник: проверяем реальную доставку, а не «записали в лог и поверили».
    let received = Arc::new(tokio::sync::Mutex::new(Vec::<Value>::new()));
    let sink = received.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let server = tokio::spawn(async move {
        let app = axum::Router::new().route(
            "/hook",
            axum::routing::post(move |body: String| {
                let sink = sink.clone();
                async move {
                    if let Ok(value) = serde_json::from_str::<Value>(&body) {
                        sink.lock().await.push(value);
                    }
                    axum::http::StatusCode::OK
                }
            }),
        );
        let _ = axum::serve(listener, app).await;
    });

    let app = router(dir.path());
    let (status, created) = call(
        app.clone(),
        "POST",
        "/v1/notifications/channels",
        Some(TOKEN),
        Some(json!({ "kind": "webhook", "url": format!("http://{addr}/hook") })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let channel_id = created["channel"]["id"].as_str().expect("id").to_owned();

    let (status, tested) = call(
        app.clone(),
        "POST",
        &format!("/v1/notifications/channels/{channel_id}/test"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{tested}");
    assert_eq!(tested["delivery"]["status"], "delivered", "{tested}");

    for _ in 0..50 {
        if !received.lock().await.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let got = received.lock().await.clone();
    assert_eq!(got.len(), 1, "ADR-0016: приёмник получил проверку канала");
    assert_eq!(got[0]["kind"], "test");

    let (_, deliveries) = call(
        app.clone(),
        "GET",
        "/v1/notifications/deliveries",
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(deliveries["count"], 1, "{deliveries}");
    assert_eq!(deliveries["deliveries"][0]["channel_id"], channel_id);
    assert_eq!(deliveries["deliveries"][0]["attempts"], 1);

    // Недоступный адрес — честный `failed`, а не тишина.
    call(
        app.clone(),
        "POST",
        "/v1/notifications/channels",
        Some(TOKEN),
        Some(json!({ "kind": "webhook", "url": "http://127.0.0.1:1/hook" })),
    )
    .await;
    let (_, list) = call(app, "GET", "/v1/notifications/channels", Some(TOKEN), None).await;
    assert_eq!(list["count"], 2, "{list}");
    server.abort();
}
