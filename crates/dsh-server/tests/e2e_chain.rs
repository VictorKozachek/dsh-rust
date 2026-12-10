//! Сквозной сценарий: цель → план → карточки → наряд → ход → сбор → влито → прогресс цели.
//!
//! Проверяется **цепочка**, а не отдельные ручки: каждая связка может быть верной,
//! а вместе они могут не работать — именно это и ловит такой тест.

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

const TOKEN: &str = "e2e-token";

fn config(dir: &std::path::Path) -> Config {
    let mut config = Config::default();
    config.paths.data_dir = dir.to_path_buf();
    config.paths.sessions_dir = dir.join("sessions");
    config.paths.memory_dir = dir.join("memory");
    config.paths.server_dir = dir.join("server");
    config.tools.workspace = dir.to_path_buf();
    config
}

fn router(dir: &std::path::Path) -> Router {
    let provider: Arc<dyn dsh_core::LlmProvider> = Arc::new(MockProvider::new(vec![vec![
        LlmEvent::TextDelta("сделано".to_owned()),
        LlmEvent::Done {
            reason: FinishReason::Stop,
            usage: LlmUsage::new(10, 5, 0),
        },
    ]]));
    let state = Arc::new(AppState::new(
        config(dir),
        TOKEN.to_owned(),
        provider,
        Arc::new(ToolRegistry::new()),
    ));
    build_router(state)
}

async fn call(app: Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {TOKEN}"));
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

async fn wait_idle(app: Router, session_id: &str) {
    for _ in 0..200 {
        let (_, state) = call(
            app.clone(),
            "GET",
            &format!("/v1/sessions/{session_id}"),
            None,
        )
        .await;
        if state["lifecycle"] == "idle" {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("сессия не вернулась в idle");
}

/// Полная цепочка работы: от цели до влитой карточки и прогресса.
#[tokio::test]
async fn goal_to_merged_card() {
    let dir = tempfile::tempdir().expect("tempdir");
    let project = dir.path().join("project");
    std::fs::create_dir_all(&project).expect("каталог");
    let app = router(dir.path());

    // 1. Воркспейс и исполнитель.
    let (_, ws) = call(
        app.clone(),
        "POST",
        "/v1/workspaces",
        Some(json!({ "path": project })),
    )
    .await;
    let workspace_id = ws["workspace"]["id"].as_str().expect("id").to_owned();
    let (_, session) = call(
        app.clone(),
        "POST",
        "/v1/sessions",
        Some(json!({ "workspace_id": workspace_id, "role": "worker", "name": "worker-1" })),
    )
    .await;
    let session_id = session["id"].as_str().expect("id").to_owned();

    // 2. Цель: создать → утвердить → ПОЕХАЛИ.
    let (_, goal) = call(
        app.clone(),
        "POST",
        "/v1/goals",
        Some(json!({
            "workspace_id": workspace_id,
            "title": "Пагинация",
            "objective": "отдать заказы постранично"
        })),
    )
    .await;
    let goal_id = goal["goal"]["id"].as_str().expect("id").to_owned();
    call(
        app.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/approve"),
        Some(json!({ "version": 1 })),
    )
    .await;
    let (status, started) = call(
        app.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/start"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    assert_eq!(started["goal"]["status"], "started");

    // 3. План превращается в карточки на доске воркспейса.
    let (status, planned) = call(
        app.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/plan"),
        Some(json!({
            "steps": [
                { "title": "Ручка с limit/offset", "role": "worker" },
                { "title": "Тест на границы", "role": "worker" }
            ]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{planned}");
    // Доска воркспейса: сюда лягут карточки плана.
    let (status, board) = call(
        app.clone(),
        "POST",
        "/v1/boards",
        Some(json!({ "workspace_id": workspace_id, "name": "проект", "wip_limit": 3 })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "доска: {board}");
    let board_id = board["board"]["id"].as_str().expect("board").to_owned();

    // Материализация плана: шаги становятся карточками доски.
    let (status, materialized) = call(
        app.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/plan/materialize"),
        Some(json!({ "board_id": board_id })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "materialize: {status} {materialized}"
    );
    let created = materialized["created"].as_array().map_or(0, Vec::len);
    assert_eq!(created, 2, "карточки созданы: {materialized}");

    // 3b. Менеджер ставит шаги в очередь (бэклог → нужно сделать).
    let (_, cards) = call(
        app.clone(),
        "GET",
        &format!("/v1/boards/{board_id}/cards"),
        None,
    )
    .await;
    let card_ids: Vec<String> = cards["cards"]
        .as_array()
        .expect("карточки")
        .iter()
        .map(|card| card["id"].as_str().expect("id").to_owned())
        .collect();
    assert_eq!(card_ids.len(), 2, "две карточки из плана: {cards}");
    for card_id in &card_ids {
        let (status, moved) = call(
            app.clone(),
            "POST",
            &format!("/v1/cards/{card_id}/move"),
            Some(json!({ "to": "ready", "actor": "lead" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "в очередь: {moved}");
    }

    // 4. Проход: карточки уходят в работу с нарядом.
    let (status, report) = call(
        app.clone(),
        "POST",
        &format!("/v1/boards/{board_id}/advance"),
        Some(json!({ "role": "worker", "workspace_id": workspace_id })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    let issued = report["issued"].as_array().map_or(0, Vec::len);
    assert!(issued >= 1, "хотя бы одна карточка выдана: {report}");

    // 5. Исполнитель работает: сообщение в сессию запускает ход.
    let (status, accepted) = call(
        app.clone(),
        "POST",
        &format!("/v1/sessions/{session_id}/messages"),
        Some(json!({ "content": "приступай" })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    wait_idle(app.clone(), &session_id).await;

    // 6. Сбор результата: успешный ход переводит карточку на ревью.
    let (status, collected) = call(
        app.clone(),
        "POST",
        &format!("/v1/boards/{board_id}/collect"),
        Some(json!({ "role": "worker" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{collected}");
    let moved = collected["collected"].as_array().map_or(0, Vec::len);
    assert_eq!(moved, 1, "один результат собран: {collected}");
    assert_eq!(collected["collected"][0]["to"], "in-review");

    // 7. Ревью → тесты → к слиянию → влито.
    let (_, cards) = call(
        app.clone(),
        "GET",
        &format!("/v1/boards/{board_id}/cards"),
        None,
    )
    .await;
    let review_card = cards["cards"]
        .as_array()
        .expect("карточки")
        .iter()
        .find(|card| card["column"] == "in-review")
        .expect("карточка на ревью");
    let card_id = review_card["id"].as_str().expect("id").to_owned();

    // 7b. Ревью закрывает критерии приёмки — без этого вливать нельзя.
    let acceptance = review_card["acceptance"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        !acceptance.is_empty(),
        "у карточки есть критерии: {review_card}"
    );
    for (position, _) in acceptance.iter().enumerate() {
        let (status, done) = call(
            app.clone(),
            "POST",
            &format!("/v1/cards/{card_id}/acceptance/{position}/complete"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "критерий {position}: {done}");
    }
    for to in ["testing", "ready-to-merge", "merged"] {
        let (status, moved_card) = call(
            app.clone(),
            "POST",
            &format!("/v1/cards/{card_id}/move"),
            Some(json!({ "to": to, "actor": "lead" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "переход в {to}: {moved_card}");
    }

    // 8. Синхронизация плана: влитая карточка отмечает шаг выполненным.
    let (status, synced) = call(
        app.clone(),
        "POST",
        &format!("/v1/goals/{goal_id}/plan/sync"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{synced}");
    let progress = &synced["progress"];
    assert_eq!(progress["total"], 2, "в плане две карточки: {synced}");
    assert_eq!(progress["done"], 1, "одна влита: {synced}");
}
