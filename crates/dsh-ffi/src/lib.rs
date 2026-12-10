//! FFI-ядро для клиентов (uniffi): тонкая обёртка над `/v1` сервиса DSH.
//!
//! Зачем: мобильный (Swift/Kotlin) и десктопный клиенты не должны заново реализовывать протокол —
//! авторизацию, пути, обработку ошибок, SSE. Общее ядро одно, UI нативный.
//!
//! Решения:
//! * методы возвращают **JSON-строки**, а не десятки FFI-типов: контракт — это протокол `/v1`,
//!   и он остаётся единственным источником правды. UI парсит JSON своим штатным средством.
//! * ошибки типизированы (`FfiError`) и разделены на «нет сети» / «сервер ответил ошибкой» /
//!   «неверная конфигурация» — клиенту нужно разное поведение (retry, показать текст, показать настройки).
//! * асинхронность — `async`-методы uniffi; на Kotlin это `suspend`, на Swift — `async/await`.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

/// Ошибка FFI-клиента.
#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum FfiError {
    /// Сеть недоступна, таймаут, DNS — словом, «сервис не ответил».
    #[error("сеть: {message}")]
    Network {
        /// Текст ошибки транспорта.
        message: String,
    },
    /// Сервер ответил ошибкой протокола (problem+json или иначе).
    #[error("сервер {status}: {detail}")]
    Http {
        /// HTTP-статус.
        status: u16,
        /// Код из problem+json или текст.
        detail: String,
    },
    /// Неверная конфигурация клиента (пустой адрес, битый URL).
    #[error("конфигурация: {message}")]
    Config {
        /// Что именно не так.
        message: String,
    },
}

impl FfiError {
    /// Короткий машинный код для UI.
    #[must_use]
    pub fn code(&self) -> String {
        match self {
            Self::Network { .. } => "network".to_owned(),
            Self::Http { status, .. } => format!("http_{status}"),
            Self::Config { .. } => "config".to_owned(),
        }
    }
}

/// Подписчик на поток обзора (`/v1/overview/events`).
///
/// Реализуется на стороне платформы (Swift/Kotlin). Вызывается из фонового потока — UI должен
/// переключиться на свой main/UI-диспетчер сам.
#[uniffi::export(callback_interface)]
pub trait OverviewListener: Send + Sync {
    /// Кадр обзора: JSON того же вида, что отдаёт `GET /v1/overview`.
    fn on_overview(&self, snapshot_json: String);
    /// Поток прервался; `code` — `network` или `http_<status>`; клиенту стоит переподключиться.
    fn on_error(&self, code: String, detail: String);
}

/// Живая подписка на обзор. Остановить — `stop()`; при потере ссылки поток завершается.
#[derive(uniffi::Object)]
pub struct OverviewWatch {
    stop: Arc<std::sync::atomic::AtomicBool>,
    task: std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl std::fmt::Debug for OverviewWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OverviewWatch").finish_non_exhaustive()
    }
}

#[uniffi::export]
impl OverviewWatch {
    /// Остановить поток. Повторный вызов безопасен.
    pub fn stop(&self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Ok(mut guard) = self.task.lock()
            && let Some(handle) = guard.take()
        {
            handle.abort();
        }
    }
}

impl Drop for OverviewWatch {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Клиент сервиса DSH для нативных приложений.
#[derive(uniffi::Object, Debug)]
pub struct DshClient {
    base: String,
    token: String,
    http: reqwest::Client,
}

fn normalize_base(base: &str) -> Result<String, FfiError> {
    let trimmed = base.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(FfiError::Config {
            message: "пустой адрес сервиса".to_owned(),
        });
    }
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return Err(FfiError::Config {
            message: format!("адрес должен начинаться с http:// или https://: {trimmed}"),
        });
    }
    Ok(trimmed.to_owned())
}

impl DshClient {
    async fn request(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, FfiError> {
        let url = format!("{}{}", self.base, path);
        let mut request = self
            .http
            .request(method, &url)
            .header("authorization", format!("Bearer {}", self.token));
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.map_err(|error| FfiError::Network {
            message: error.to_string(),
        })?;
        let status = response.status();
        let text = response.text().await.map_err(|error| FfiError::Network {
            message: error.to_string(),
        })?;
        if !status.is_success() {
            let detail = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|value| {
                    value
                        .get("detail")
                        .or_else(|| value.get("title"))
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .unwrap_or_else(|| text.chars().take(300).collect());
            return Err(FfiError::Http {
                status: status.as_u16(),
                detail,
            });
        }
        if text.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text).map_err(|error| FfiError::Network {
            message: format!("некорректный JSON ответа: {error}"),
        })
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl DshClient {
    /// Создать клиент: адрес сервиса и токен.
    ///
    /// # Errors
    ///
    /// [`FfiError::Config`], если адрес пустой или не http(s); [`FfiError::Network`] при сборке HTTP-клиента.
    #[uniffi::constructor]
    pub fn new(base_url: String, token: String) -> Result<Arc<Self>, FfiError> {
        let base = normalize_base(&base_url)?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|error| FfiError::Network {
                message: error.to_string(),
            })?;
        Ok(Arc::new(Self { base, token, http }))
    }

    /// Здоровье сервиса (JSON).
    ///
    /// # Errors
    ///
    /// [`FfiError::Network`] или [`FfiError::Http`].
    pub async fn health(&self) -> Result<String, FfiError> {
        let value = self
            .request(reqwest::Method::GET, "/v1/health", None)
            .await?;
        Ok(value.to_string())
    }

    /// Снимок «кто работает сейчас» (JSON): сессии по воркспейсам и счётчики.
    ///
    /// # Errors
    ///
    /// [`FfiError::Network`] или [`FfiError::Http`].
    pub async fn overview(&self) -> Result<String, FfiError> {
        let value = self
            .request(reqwest::Method::GET, "/v1/overview", None)
            .await?;
        Ok(value.to_string())
    }

    /// Доски (JSON).
    ///
    /// # Errors
    ///
    /// [`FfiError::Network`] или [`FfiError::Http`].
    pub async fn boards(&self) -> Result<String, FfiError> {
        let value = self
            .request(reqwest::Method::GET, "/v1/boards", None)
            .await?;
        Ok(value.to_string())
    }

    /// Доска с карточками (JSON).
    ///
    /// # Errors
    ///
    /// [`FfiError::Network`] или [`FfiError::Http`].
    pub async fn board(&self, board_id: String) -> Result<String, FfiError> {
        let path = format!("/v1/boards/{board_id}");
        let value = self.request(reqwest::Method::GET, &path, None).await?;
        Ok(value.to_string())
    }

    /// Переместить карточку (JSON с обновлённой карточкой).
    ///
    /// # Errors
    ///
    /// [`FfiError::Network`] или [`FfiError::Http`] (например `kanban_rule` при нарушении правил).
    pub async fn move_card(
        &self,
        card_id: String,
        to: String,
        actor: String,
    ) -> Result<String, FfiError> {
        let path = format!("/v1/cards/{card_id}/move");
        let body = serde_json::json!({ "to": to, "actor": actor });
        let value = self
            .request(reqwest::Method::POST, &path, Some(body))
            .await?;
        Ok(value.to_string())
    }

    /// Взять следующую работу роли (JSON; `null`, если свободной нет).
    ///
    /// # Errors
    ///
    /// [`FfiError::Network`] или [`FfiError::Http`].
    pub async fn claim(
        &self,
        board_id: String,
        role: String,
        owner: String,
    ) -> Result<String, FfiError> {
        let path = format!("/v1/boards/{board_id}/claim");
        let body = serde_json::json!({ "role": role, "owner": owner });
        let value = self
            .request(reqwest::Method::POST, &path, Some(body))
            .await?;
        Ok(value.to_string())
    }

    /// Сессии (JSON).
    ///
    /// # Errors
    ///
    /// [`FfiError::Network`] или [`FfiError::Http`].
    pub async fn sessions(&self) -> Result<String, FfiError> {
        let value = self
            .request(reqwest::Method::GET, "/v1/sessions", None)
            .await?;
        Ok(value.to_string())
    }

    /// Команды (JSON).
    ///
    /// # Errors
    ///
    /// [`FfiError::Network`] или [`FfiError::Http`].
    pub async fn teams(&self) -> Result<String, FfiError> {
        let value = self
            .request(reqwest::Method::GET, "/v1/teams", None)
            .await?;
        Ok(value.to_string())
    }

    /// Статус команды (JSON): колонки, заявки, карточки.
    ///
    /// # Errors
    ///
    /// [`FfiError::Network`] или [`FfiError::Http`].
    pub async fn team_status(&self, team_id: String) -> Result<String, FfiError> {
        let path = format!("/v1/teams/{team_id}/status");
        let value = self.request(reqwest::Method::GET, &path, None).await?;
        Ok(value.to_string())
    }

    /// Подписаться на поток обзора: колбэк вызывается на каждый кадр (раз в 2 секунды на сервере).
    ///
    /// Возвращает ручку — её нужно вызвать `stop()` при уходе с экрана, иначе поток продолжит работать.
    /// При обрыве приходит `on_error`, после чего подписка завершается: клиент решает, переподключаться ли.
    ///
    /// # Errors
    ///
    /// [`FfiError::Config`] не возникает; ошибки транспорта приходят через `on_error`.
    pub fn watch_overview(&self, listener: Box<dyn OverviewListener>) -> Arc<OverviewWatch> {
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let watch = Arc::new(OverviewWatch {
            stop: stop.clone(),
            task: std::sync::Mutex::new(None),
        });
        let url = format!("{}/v1/overview/events", self.base);
        let token = self.token.clone();
        let http = self.http.clone();
        let handle = spawn_background(async move {
            use futures_util::StreamExt;
            let request = http
                .get(&url)
                .header("authorization", format!("Bearer {token}"));
            let response = match request.send().await {
                Ok(response) => response,
                Err(error) => {
                    listener.on_error("network".to_owned(), error.to_string());
                    return;
                }
            };
            if !response.status().is_success() {
                listener.on_error(
                    format!("http_{}", response.status().as_u16()),
                    "поток недоступен".to_owned(),
                );
                return;
            }
            let mut stream = response.bytes_stream();
            let mut buffer = String::new();
            while let Some(chunk) = stream.next().await {
                if stop.load(std::sync::atomic::Ordering::SeqCst) {
                    return;
                }
                match chunk {
                    Ok(bytes) => buffer.push_str(&String::from_utf8_lossy(&bytes)),
                    Err(error) => {
                        listener.on_error("network".to_owned(), error.to_string());
                        return;
                    }
                }
                while let Some(index) = buffer.find("\n\n") {
                    let frame = buffer[..index].to_owned();
                    buffer.drain(..index + 2);
                    for line in frame.lines() {
                        if let Some(data) = line.strip_prefix("data: ") {
                            listener.on_overview(data.to_owned());
                        }
                    }
                }
            }
            if !stop.load(std::sync::atomic::Ordering::SeqCst) {
                listener.on_error("network".to_owned(), "поток закрыт сервером".to_owned());
            }
        });
        if let Some(handle) = handle
            && let Ok(mut guard) = watch.task.lock()
        {
            *guard = Some(handle);
        }
        watch
    }

    /// История сообщений сессии (JSON: `messages`, `last_seq`).
    ///
    /// # Errors
    ///
    /// [`FfiError`], если сессия не найдена или сервис недоступен.
    pub async fn messages(&self, session_id: String, after_seq: u64) -> Result<String, FfiError> {
        let path = format!("/v1/sessions/{session_id}/messages?after_seq={after_seq}");
        let value = self.request(reqwest::Method::GET, &path, None).await?;
        serde_json::to_string(&value).map_err(|error| FfiError::Config {
            message: error.to_string(),
        })
    }

    /// Отправить сообщение в сессию — начинает ход (JSON: `accepted`, `turn_id`).
    ///
    /// # Errors
    ///
    /// [`FfiError`], если сессия занята (`busy`), сервис перегружен или запрос отклонён.
    pub async fn send_to_session(
        &self,
        session_id: String,
        content: String,
    ) -> Result<String, FfiError> {
        let path = format!("/v1/sessions/{session_id}/messages");
        let payload = serde_json::json!({ "content": content });
        let value = self
            .request(reqwest::Method::POST, &path, Some(payload))
            .await?;
        serde_json::to_string(&value).map_err(|error| FfiError::Config {
            message: error.to_string(),
        })
    }

    /// Цели воркспейса (JSON: `goals`).
    ///
    /// # Errors
    ///
    /// [`FfiError`], если сервис недоступен.
    pub async fn goals(&self, workspace_id: String) -> Result<String, FfiError> {
        let path = format!("/v1/goals?workspace_id={workspace_id}");
        let value = self.request(reqwest::Method::GET, &path, None).await?;
        serde_json::to_string(&value).map_err(|error| FfiError::Config {
            message: error.to_string(),
        })
    }

    /// Утвердить версию цели (JSON: `goal`).
    ///
    /// # Errors
    ///
    /// [`FfiError`], если версия не существует или цель уже утверждена.
    pub async fn approve_goal(&self, goal_id: String, version: u32) -> Result<String, FfiError> {
        let path = format!("/v1/goals/{goal_id}/approve");
        let payload = serde_json::json!({ "version": version });
        let value = self
            .request(reqwest::Method::POST, &path, Some(payload))
            .await?;
        serde_json::to_string(&value).map_err(|error| FfiError::Config {
            message: error.to_string(),
        })
    }

    /// Начать работу по утверждённой цели — «ПОЕХАЛИ» (JSON: `goal`).
    ///
    /// # Errors
    ///
    /// [`FfiError`], если версия не утверждена.
    pub async fn start_goal(&self, goal_id: String) -> Result<String, FfiError> {
        let path = format!("/v1/goals/{goal_id}/start");
        let value = self.request(reqwest::Method::POST, &path, None).await?;
        serde_json::to_string(&value).map_err(|error| FfiError::Config {
            message: error.to_string(),
        })
    }

    /// Стоп-кран цели (JSON: `goal`).
    ///
    /// # Errors
    ///
    /// [`FfiError`], если цель не найдена.
    pub async fn stop_goal(&self, goal_id: String, reason: String) -> Result<String, FfiError> {
        let path = format!("/v1/goals/{goal_id}/stop");
        let payload = serde_json::json!({ "reason": reason });
        let value = self
            .request(reqwest::Method::POST, &path, Some(payload))
            .await?;
        serde_json::to_string(&value).map_err(|error| FfiError::Config {
            message: error.to_string(),
        })
    }

    /// Отправить сообщение по имени сессии (JSON).
    ///
    /// # Errors
    ///
    /// [`FfiError::Network`] или [`FfiError::Http`].
    pub async fn send_message(
        &self,
        workspace_id: String,
        from: String,
        to: String,
        body: String,
    ) -> Result<String, FfiError> {
        let payload = serde_json::json!({
            "workspace_id": workspace_id,
            "from": from,
            "to": to,
            "body": body,
        });
        let value = self
            .request(reqwest::Method::POST, "/v1/messages", Some(payload))
            .await?;
        Ok(value.to_string())
    }
}

/// Рантайм для фоновых потоков, когда снаружи нет текущего (например, вызов из Kotlin/Swift).
/// Живёт до конца процесса: статики не дропаются, поэтому не ловим «runtime dropped in async context».
fn background_runtime() -> Option<&'static tokio::runtime::Runtime> {
    static RUNTIME: std::sync::OnceLock<Option<tokio::runtime::Runtime>> =
        std::sync::OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .ok()
        })
        .as_ref()
}

/// Запустить фоновую задачу: в текущем рантайме, если он есть, иначе — в фоновом.
fn spawn_background<F>(future: F) -> Option<tokio::task::JoinHandle<()>>
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        return Some(handle.spawn(future));
    }
    background_runtime().map(|runtime| runtime.spawn(future))
}

uniffi::setup_scaffolding!();

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tokio::sync::Mutex;

    /// Мини-сервер, повторяющий контракт `/v1` для проверки FFI-клиента.
    async fn start_stub(seen: Arc<Mutex<Vec<String>>>) -> (String, tokio::task::JoinHandle<()>) {
        use axum::extract::State;
        use axum::routing::{get, post};
        use axum::{Json, Router};

        type Ctx = (Arc<Mutex<Vec<String>>>, u16);

        async fn record(
            State((seen, port)): State<Ctx>,
            method: &str,
            path: &str,
            auth: Option<String>,
        ) {
            let mut log = seen.lock().await;
            log.push(format!(
                "{} {} auth={}",
                method,
                path,
                auth.unwrap_or_default()
            ));
            let _ = port;
        }

        let app = Router::new()
            .route(
                "/v1/health",
                get(|State(ctx): State<Ctx>| async move {
                    record(State(ctx.clone()), "GET", "/v1/health", None).await;
                    Json(serde_json::json!({"status": "ok"}))
                }),
            )
            .route(
                "/v1/overview",
                get(|State(ctx): State<Ctx>| async move {
                    record(State(ctx.clone()), "GET", "/v1/overview", None).await;
                    Json(serde_json::json!({"sessions_total": 1}))
                }),
            )
            .route(
                "/v1/sessions/{id}/messages",
                get(|State(ctx): State<Ctx>, axum::extract::Path(id): axum::extract::Path<String>| async move {
                    record(State(ctx.clone()), "GET", "/v1/sessions/s1/messages", None).await;
                    let _ = id;
                    Json(serde_json::json!({
                        "messages": [{"role": "user", "content": [{"type": "text", "text": "привет"}]}],
                        "last_seq": 1
                    }))
                })
                .post(|State(ctx): State<Ctx>, body: String| async move {
                    record(State(ctx.clone()), "POST", "/v1/sessions/s1/messages", None).await;
                    let _ = body;
                    Json(serde_json::json!({"accepted": true, "turn_id": "t-1"}))
                }),
            )
            .route(
                "/v1/goals",
                get(|State(ctx): State<Ctx>| async move {
                    record(State(ctx.clone()), "GET", "/v1/goals", None).await;
                    Json(serde_json::json!({
                        "count": 1,
                        "goals": [{"id": "g1", "status": "draft", "title": "цель"}]
                    }))
                }),
            )
            .route(
                "/v1/goals/{id}/approve",
                post(|State(ctx): State<Ctx>, body: String| async move {
                    record(State(ctx.clone()), "POST", "/v1/goals/g1/approve", None).await;
                    assert!(body.contains("version"));
                    Json(serde_json::json!({"goal": {"id": "g1", "status": "approved"}}))
                }),
            )
            .route(
                "/v1/goals/{id}/start",
                post(|State(ctx): State<Ctx>| async move {
                    record(State(ctx.clone()), "POST", "/v1/goals/g1/start", None).await;
                    Json(serde_json::json!({"goal": {"id": "g1", "status": "started"}}))
                }),
            )
            .route(
                "/v1/goals/{id}/stop",
                post(|State(ctx): State<Ctx>| async move {
                    record(State(ctx.clone()), "POST", "/v1/goals/g1/stop", None).await;
                    Json(serde_json::json!({"goal": {"id": "g1", "status": "paused"}}))
                }),
            )
            .route(
                "/v1/cards/{id}/move",
                post(|State(ctx): State<Ctx>, headers: axum::http::HeaderMap, body: String| async move {
                    let auth = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_owned);
                    record(State(ctx.clone()), "POST", "/v1/cards/c1/move", auth).await;
                    let _ = body;
                    Json(serde_json::json!({"card": {"id": "c1"}}))
                }),
            )
            .with_state((seen, 0u16));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), handle)
    }

    #[tokio::test]
    async fn client_calls_protocol_and_reports_errors() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (base, handle) = start_stub(seen.clone()).await;

        let client = DshClient::new(base.clone(), "secret".to_owned()).expect("клиент");
        let health = client.health().await.expect("health");
        assert!(health.contains("\"ok\""), "{health}");

        let overview = client.overview().await.expect("overview");
        assert!(overview.contains("sessions_total"), "{overview}");

        let history = client.messages("s1".to_owned(), 0).await.expect("история");
        assert!(history.contains("привет"), "{history}");

        let sent = client
            .send_to_session("s1".to_owned(), "работай".to_owned())
            .await
            .expect("отправка");
        assert!(sent.contains("accepted"), "{sent}");

        let goals = client.goals("ws-1".to_owned()).await.expect("цели");
        assert!(goals.contains("g1"), "{goals}");
        let approved = client
            .approve_goal("g1".to_owned(), 1)
            .await
            .expect("утверждение");
        assert!(approved.contains("approved"), "{approved}");
        let started = client.start_goal("g1".to_owned()).await.expect("старт");
        assert!(started.contains("started"), "{started}");
        let stopped = client
            .stop_goal("g1".to_owned(), "проверка".to_owned())
            .await
            .expect("стоп");
        assert!(stopped.contains("paused"), "{stopped}");

        let moved = client
            .move_card("c1".to_owned(), "ready".to_owned(), "ffi".to_owned())
            .await
            .expect("move");
        assert!(moved.contains("\"c1\""), "{moved}");

        // Авторизация уходит заголовком, а не в query.
        let log = seen.lock().await.clone();
        assert!(
            log.iter()
                .any(|line| line.contains("POST /v1/cards/c1/move auth=Bearer secret")),
            "{log:?}"
        );

        // Ошибка сервера: 404 на неизвестном пути через board().
        let error = client.board("nope".to_owned()).await.expect_err("404");
        assert_eq!(error.code(), "http_404");

        handle.abort();
    }

    #[test]
    fn config_validation() {
        let Err(error) = DshClient::new("localhost:7822".to_owned(), "t".to_owned()) else {
            panic!("ожидалась ошибка схемы");
        };
        assert_eq!(error.code(), "config");
        assert!(matches!(error, FfiError::Config { .. }));

        let Err(error) = DshClient::new("   ".to_owned(), "t".to_owned()) else {
            panic!("ожидалась ошибка пустого адреса");
        };
        assert_eq!(error.code(), "config");
    }

    #[test]
    fn trailing_slash_is_trimmed() {
        let base = normalize_base("http://127.0.0.1:7822/").expect("нормализация");
        assert_eq!(base, "http://127.0.0.1:7822");
    }
}

#[cfg(test)]
mod watch_tests {
    use super::*;
    use std::sync::Mutex as StdMutex;
    use std::time::Duration;

    struct Collector {
        frames: Arc<StdMutex<Vec<String>>>,
        errors: Arc<StdMutex<Vec<(String, String)>>>,
    }

    impl OverviewListener for Collector {
        fn on_overview(&self, snapshot_json: String) {
            self.frames.lock().expect("lock").push(snapshot_json);
        }
        fn on_error(&self, code: String, detail: String) {
            self.errors.lock().expect("lock").push((code, detail));
        }
    }

    async fn start_sse_stub() -> (String, tokio::task::JoinHandle<()>) {
        use axum::Router;
        use axum::routing::get;

        async fn events() -> impl axum::response::IntoResponse {
            use axum::response::sse::{Event, Sse};
            use futures_util::stream;
            let frames = (0..3).map(|index| {
                Ok::<_, std::convert::Infallible>(
                    Event::default()
                        .event("overview")
                        .data(format!("{{\"tick\":{index}}}")),
                )
            });
            Sse::new(stream::iter(frames))
        }

        let app = Router::new().route("/v1/overview/events", get(events));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), handle)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn watch_receives_frames_and_stops() {
        let (base, server) = start_sse_stub().await;
        let client = DshClient::new(base, "t".to_owned()).expect("клиент");
        let frames = Arc::new(StdMutex::new(Vec::new()));
        let errors = Arc::new(StdMutex::new(Vec::new()));
        let listener = Box::new(Collector {
            frames: frames.clone(),
            errors: errors.clone(),
        });

        let watch = client.watch_overview(listener);
        for _ in 0..50 {
            if frames.lock().expect("lock").len() >= 3 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let received = frames.lock().expect("lock").clone();
        assert!(received.len() >= 3, "{received:?}");
        assert!(received[0].contains("\"tick\":0"), "{received:?}");

        watch.stop();
        watch.stop(); // повторный вызов безопасен
        server.abort();
    }
}
