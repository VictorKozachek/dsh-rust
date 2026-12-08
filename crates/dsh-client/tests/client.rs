//! Тесты клиента протокола против wiremock.

use dsh_client::{Client, ClientError, ListQuery};
use futures_util::StreamExt;
use serde_json::json;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn sends_bearer_and_parses_created_session() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/sessions"))
        .and(header("authorization", "Bearer secret"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "id": "s-1", "title": null, "model": "m", "lifecycle": "idle",
            "activity": "idle", "last_seq": 0
        })))
        .mount(&server)
        .await;

    let client = Client::new(server.uri(), "secret").expect("клиент");
    let session = client.create_session(Some("демо")).await.expect("создание");

    assert_eq!(session.id, "s-1");
    assert_eq!(session.lifecycle, "idle");
}

#[tokio::test]
async fn unauthorized_is_reported() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/sessions"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "code": "unauthorized", "detail": "нет токена"
        })))
        .mount(&server)
        .await;

    let client = Client::new(server.uri(), "bad").expect("клиент");
    let error = client
        .list_sessions(&ListQuery::default())
        .await
        .expect_err("401");
    assert!(matches!(error, ClientError::Unauthorized));
}

#[tokio::test]
async fn busy_is_reported_with_retry_hint() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/sessions/s-1/messages"))
        .respond_with(ResponseTemplate::new(409).set_body_json(json!({
            "code": "busy",
            "detail": "ход идёт",
            "extra": { "retry_after_ms": 250 }
        })))
        .mount(&server)
        .await;

    let client = Client::new(server.uri(), "secret").expect("клиент");
    let error = client
        .post_message("s-1", "привет")
        .await
        .expect_err("busy");
    match error {
        ClientError::Busy { retry_after_ms } => assert_eq!(retry_after_ms, 250),
        other => panic!("ожидали Busy, получили {other:?}"),
    }
}

#[tokio::test]
async fn events_stream_parses_frames() {
    let server = MockServer::start().await;
    let body = concat!(
        "id: 1\nevent: turn_started\ndata: {\"seq\":1,\"time\":\"2026-12-08T00:00:00Z\",",
        "\"event\":{\"type\":\"turn_started\",\"turn_id\":\"t1\"}}\n\n",
        "id: 2\nevent: turn_finished\ndata: {\"seq\":2,\"time\":\"2026-12-08T00:00:01Z\",",
        "\"event\":{\"type\":\"turn_finished\",\"turn_id\":\"t1\",\"reason\":\"completed\",",
        "\"usage\":{\"prompt_tokens\":1,\"completion_tokens\":1,\"total_tokens\":2}}}\n\n",
    );
    Mock::given(method("GET"))
        .and(path("/v1/sessions/s-1/events"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(body),
        )
        .mount(&server)
        .await;

    let client = Client::new(server.uri(), "secret").expect("клиент");
    let mut stream = Box::pin(client.events("s-1", 0));
    let first = stream.next().await.expect("событие").expect("разбор");
    assert_eq!(first.seq, 1);
    let second = stream.next().await.expect("событие").expect("разбор");
    assert_eq!(second.seq, 2);
    assert!(stream.next().await.is_none(), "поток должен закончиться");
}

#[tokio::test]
async fn list_sessions_builds_filters() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/sessions"))
        .and(wiremock::matchers::query_param("lifecycle", "idle"))
        .and(wiremock::matchers::query_param("limit", "5"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "sessions": [{"id": "s-1", "model": "m", "lifecycle": "idle", "activity": "done", "last_seq": 7}],
            "count": 1
        })))
        .mount(&server)
        .await;

    let client = Client::new(server.uri(), "secret").expect("клиент");
    let list = client
        .list_sessions(&ListQuery {
            lifecycle: Some("idle".to_owned()),
            activity: None,
            limit: Some(5),
        })
        .await
        .expect("список");

    assert_eq!(list.count, 1);
    assert_eq!(list.sessions[0].activity, "done");
}
