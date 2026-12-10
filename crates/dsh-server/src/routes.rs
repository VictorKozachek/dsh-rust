//! HTTP-обработчики API v1.

use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use dsh_core::{Message, SessionEventEnvelope};
use dsh_session::{SessionPaths, SessionReader, SessionWriter, projection::Projection};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_stream::Stream;

use crate::runner::run_turn;
use crate::state::{Activity, AppState, Lifecycle, now_ms};
use tokio_util::sync::CancellationToken;

/// Счётчик для идентификаторов сессий в пределах процесса.
static SESSION_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Ошибка API в формате problem+json.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    detail: String,
    extra: Option<Value>,
}

impl ApiError {
    fn new(status: StatusCode, code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            status,
            code,
            detail: detail.into(),
            extra: None,
        }
    }

    fn with(mut self, extra: Value) -> Self {
        self.extra = Some(extra);
        self
    }

    fn not_found(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", detail)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut body = json!({
            "type": format!("https://dsh.local/errors/{}", self.code),
            "title": self.status.canonical_reason().unwrap_or("Error"),
            "status": self.status.as_u16(),
            "code": self.code,
            "detail": self.detail,
        });
        // Дополнительные поля (retry_after_ms, expected/actual) кладём рядом со стандартными:
        // ADR-0002 обещает клиенту `retry_after_ms` в теле, а не во вложенном объекте.
        if let Some(extra) = self.extra
            && let (Some(target), Some(source)) = (body.as_object_mut(), extra.as_object())
        {
            for (key, value) in source {
                target.insert(key.clone(), value.clone());
            }
        }
        (self.status, Json(body)).into_response()
    }
}

/// `GET /v1/health` — живость (без токена).
pub async fn health(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    // ADR-0016 §8: здоровье по компонентам, а не одним словом «ok».
    // Каталог ещё не создан — это не поломка: сервис создаст его сам при первой записи.
    let disk = match std::fs::metadata(state.sessions_dir()) {
        Ok(_) => true,
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    };
    // Память — SQLite-файл: наличие каталога и файла достаточно для «жива», без блокирующего запроса.
    let memory = state.config.paths.memory_dir.join("memory.db").exists()
        || state.config.paths.memory_dir.join("shared.db").exists();
    // «Настроен» = есть ключ и не mock: имя модели по умолчанию есть всегда, поэтому
    // проверять только имя — значит врать «llm=ok» при пустом ключе.
    let provider =
        !state.config.llm.api_key.expose().is_empty() && state.config.model.name != "mock";
    let budget = state.budget.level();
    let mut components = serde_json::Map::new();
    components.insert(
        "disk".to_owned(),
        json!({ "state": if disk { "ok" } else { "down" } }),
    );
    components.insert(
        "db".to_owned(),
        json!({ "state": if memory { "ok" } else { "down" } }),
    );
    components.insert(
        "llm".to_owned(),
        json!({
            // `mock` — не поломка, а «провайдер не настроен»: сервис жив, работать не с кем.
            "state": if provider { "ok" } else { "unconfigured" },
            "model": state.config.model.name,
        }),
    );
    components.insert(
        "budget".to_owned(),
        json!({ "state": budget.as_str(), "used_tokens": state.budget.used(), "limit_tokens": state.budget.limit() }),
    );
    components.insert("notify".to_owned(), json!({ "state": "off" }));
    // Верхний уровень — про живость сервиса, а не про наличие модели: `mock` не делает его больным,
    // иначе каждый скрипт, ждущий `ok`, ломался бы на тестовой конфигурации.
    let status = if !disk || !memory {
        "down"
    } else if budget == crate::state::BudgetLevel::Hard {
        "degraded"
    } else {
        "ok"
    };
    Json(json!({
        "status": status,
        "version": env!("CARGO_PKG_VERSION"),
        "uptime_secs": state.started_at.elapsed().as_secs(),
        "components": components,
    }))
}

/// `GET /v1/server` — возможности и лимиты.
pub async fn server_info() -> impl IntoResponse {
    Json(json!({
        "protocol": "1.0",
        "server_version": env!("CARGO_PKG_VERSION"),
        "features": ["sessions", "events", "messages", "cancel"],
        "limits": {
            "max_body_bytes": 4 * 1024 * 1024,
            "max_sessions_per_request": 500,
            "sse_heartbeat_secs": 15,
        },
    }))
}

/// Запрос создания сессии.
#[derive(Debug, Deserialize)]
pub struct CreateSessionRequest {
    /// Заголовок сессии (необязателен).
    #[serde(default)]
    pub title: Option<String>,
    /// Воркспейс сессии.
    #[serde(default)]
    pub workspace_id: Option<String>,
    /// Роль в воркспейсе (сессия-роль переиспользуется, ADR-0012).
    #[serde(default)]
    pub role: Option<String>,
    /// Пресет, из которого создаётся сессия.
    #[serde(default)]
    pub preset_id: Option<String>,
    /// Версия пресета; по умолчанию — последняя.
    #[serde(default)]
    pub preset_version: Option<u32>,
    /// Создать ещё один экземпляр роли даже при наличии живого.
    #[serde(default)]
    pub force: bool,
    /// Уникальное имя сессии в воркспейсе (`@name`).
    #[serde(default)]
    pub name: Option<String>,
}

/// Ответ создания сессии.
#[derive(Debug, Serialize)]
pub struct SessionSummary {
    /// Идентификатор.
    pub id: String,
    /// Заголовок.
    pub title: Option<String>,
    /// Модель.
    pub model: String,
    /// Жизненный цикл.
    pub lifecycle: Lifecycle,
    /// Активность.
    pub activity: Activity,
    /// Последний `seq` журнала.
    pub last_seq: u64,
    /// Начало активности, ms UNIX.
    pub last_activity_ms: i64,
}

/// `POST /v1/sessions` — создать сессию или вернуть живую сессию роли.
///
/// Если указаны `workspace_id` и `role`, по умолчанию возвращается существующая живая сессия этой роли
/// (ADR-0012): `created: false`. Новый экземпляр — только с `force: true`.
pub async fn create_session(
    State(state): State<Arc<AppState>>,
    Json(request): Json<CreateSessionRequest>,
) -> Result<(StatusCode, Json<SessionSummary>), ApiError> {
    // Пресет: фиксируем версию, чтобы сессия оставалась воспроизводимой.
    let preset = match &request.preset_id {
        Some(preset_id) => {
            let version = match request.preset_version {
                Some(version) => state
                    .presets
                    .version(preset_id, version)
                    .await
                    .map_err(preset_error)?,
                None => state
                    .presets
                    .latest(preset_id)
                    .await
                    .map_err(preset_error)?,
            };
            Some(version)
        }
        None => None,
    };

    // Воркспейс обязателен, если указан: сессия без воркспейса не имеет политики и памяти.
    if let Some(workspace_id) = &request.workspace_id {
        state
            .workspaces
            .get(workspace_id)
            .await
            .map_err(workspace_error)?
            .ok_or_else(|| ApiError::not_found(format!("воркспейс `{workspace_id}` не найден")))?;
    }

    if let Some(name) = &request.name {
        validate_name(name)?;
        if let Some(workspace_id) = &request.workspace_id
            && state
                .find_session_by_name(workspace_id, name)
                .await
                .is_some()
        {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "name_taken",
                format!("имя `{name}` уже занято в этом воркспейсе"),
            ));
        }
    }

    // Предел ресурсов: команда не должна съесть машину сессиями.
    let (total, in_workspace) = state.count_sessions(request.workspace_id.as_deref()).await;
    let limits = &state.config.limits;
    if total >= limits.max_sessions_total {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "session_limit",
            format!(
                "достигнут предел сервиса: {total} сессий (максимум {})",
                limits.max_sessions_total
            ),
        ));
    }
    if request.workspace_id.is_some() && in_workspace >= limits.max_sessions_per_workspace {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "session_limit",
            format!(
                "в воркспейсе {in_workspace} сессий (максимум {})",
                limits.max_sessions_per_workspace
            ),
        ));
    }

    // Переиспользование роли: одна живая сессия на пару (воркспейс, роль).
    if !request.force
        && let (Some(workspace_id), Some(role)) = (&request.workspace_id, &request.role)
        && let Some(existing) = state.find_session_by_role(workspace_id, role).await
    {
        let runtime = state.runtime(&existing.id).await.unwrap_or_default();
        let index = dsh_session::SessionPaths::new(state.session_dir(&existing.id))
            .read_index()
            .await
            .unwrap_or_default();
        return Ok((
            StatusCode::OK,
            Json(SessionSummary {
                id: existing.id,
                title: existing.title,
                model: existing.model,
                lifecycle: runtime.lifecycle,
                activity: runtime.effective_activity(),
                last_seq: index.last_seq(),
                last_activity_ms: now_ms(),
            }),
        ));
    }

    let counter = SESSION_COUNTER.fetch_add(1, Ordering::Relaxed);
    let id = format!("s-{}-{counter}", now_ms());
    let paths = SessionPaths::new(state.session_dir(&id));
    tokio::fs::create_dir_all(paths.artifacts())
        .await
        .map_err(|error| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "io_error",
                format!("не удалось создать каталог сессии: {error}"),
            )
        })?;

    let mut meta = dsh_session::SessionMeta {
        id: id.clone(),
        model: state.config.model.name.clone(),
        created_at_ms: now_ms(),
        format_version: dsh_session::FORMAT_VERSION,
        truncated_tail: false,
        workspace_id: request.workspace_id.clone(),
        role: request.role.clone(),
        name: request.name.clone(),
        title: request.title.clone(),
        preset_id: preset.as_ref().map(|version| version.preset_id.clone()),
        preset_version: preset.as_ref().map(|version| version.version),
        archived_at_ms: None,
    };
    if let Some(model) = preset.as_ref().and_then(|preset| preset.spec.model.clone()) {
        meta.model = model;
    }

    let writer = SessionWriter::open_with_meta(paths.root(), meta.clone())
        .await
        .map_err(|error| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "io_error",
                format!("не удалось открыть журнал: {error}"),
            )
        })?;
    writer.close().await.map_err(|error| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "io_error",
            format!("не удалось закрыть журнал: {error}"),
        )
    })?;

    state.ensure_runtime(&id).await;
    let runtime = state.runtime(&id).await.unwrap_or_default();
    Ok((
        StatusCode::CREATED,
        Json(SessionSummary {
            id,
            title: meta.title,
            model: meta.model,
            lifecycle: runtime.lifecycle,
            activity: runtime.effective_activity(),
            last_seq: 0,
            last_activity_ms: now_ms(),
        }),
    ))
}

/// Параметры списка сессий (ADR-0014 §5: фильтры считает сервер, не клиент).
#[derive(Debug, Deserialize)]
pub struct ListQuery {
    /// Фильтр по жизненному циклу.
    #[serde(default)]
    pub lifecycle: Option<String>,
    /// Фильтр по активности.
    #[serde(default)]
    pub activity: Option<String>,
    /// Фильтр по роли сессии.
    #[serde(default)]
    pub role: Option<String>,
    /// Фильтр по воркспейсу.
    #[serde(default)]
    pub workspace: Option<String>,
    /// Поиск по имени и заголовку (индекс, не тело журнала).
    #[serde(default)]
    pub q: Option<String>,
    /// Предел количества.
    #[serde(default)]
    pub limit: Option<usize>,
}

/// `GET /v1/sessions` — список сессий.
pub async fn list_sessions(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ListQuery>,
) -> Result<Json<Value>, ApiError> {
    let mut sessions = Vec::new();
    let mut entries = match tokio::fs::read_dir(state.sessions_dir()).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Json(json!({ "sessions": [], "count": 0 })));
        }
        Err(error) => {
            return Err(ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "io_error",
                format!("не удалось прочитать каталог сессий: {error}"),
            ));
        }
    };

    while let Some(entry) = entries.next_entry().await.map_err(|error| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "io_error",
            format!("ошибка чтения каталога: {error}"),
        )
    })? {
        if !entry.path().is_dir() {
            continue;
        }
        let paths = SessionPaths::new(entry.path());
        let Ok(meta) = paths.read_meta().await else {
            continue;
        };
        let index = paths.read_index().await.unwrap_or_default();
        let runtime = state
            .runtime(&meta.id)
            .await
            .unwrap_or_else(state_snapshot_placeholder);
        let summary = SessionSummary {
            id: meta.id,
            title: None,
            model: meta.model,
            lifecycle: runtime.lifecycle,
            activity: runtime.effective_activity(),
            last_seq: index.last_seq(),
            last_activity_ms: now_ms(),
        };
        if let Some(lifecycle) = &query.lifecycle
            && lifecycle_name(summary.lifecycle) != lifecycle
        {
            continue;
        }
        if let Some(activity) = &query.activity
            && activity_name(summary.activity) != activity
        {
            continue;
        }
        if let Some(role) = &query.role
            && meta.role.as_deref() != Some(role.as_str())
        {
            continue;
        }
        if let Some(workspace) = &query.workspace
            && meta.workspace_id.as_deref() != Some(workspace.as_str())
        {
            continue;
        }
        if let Some(needle) = &query.q {
            let needle = needle.to_lowercase();
            let haystack = format!(
                "{} {}",
                meta.name.clone().unwrap_or_default(),
                meta.title.clone().unwrap_or_default()
            )
            .to_lowercase();
            if !haystack.contains(&needle) {
                continue;
            }
        }
        sessions.push(serde_json::to_value(&summary).unwrap_or_default());
        if sessions.len() >= query.limit.unwrap_or(usize::MAX) {
            break;
        }
    }

    let count = sessions.len();
    Ok(Json(json!({ "sessions": sessions, "count": count })))
}

/// Параметры статистики сессий.
#[derive(Debug, Deserialize)]
pub struct StatsQuery {
    /// Разрезы через запятую: `lifecycle`, `activity`, `role`.
    #[serde(default)]
    pub group_by: Option<String>,
}

/// `GET /v1/sessions/stats` — счётчики для дерева и дашборда (ADR-0014 §5).
///
/// Возвращает только числа: дереву нужны бейджи, а не строки списка.
pub async fn session_stats(
    State(state): State<Arc<AppState>>,
    Query(query): Query<StatsQuery>,
) -> Result<Json<Value>, ApiError> {
    let groups: Vec<String> = query
        .group_by
        .unwrap_or_else(|| "lifecycle,activity".to_owned())
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect();

    let mut counters: std::collections::BTreeMap<String, std::collections::BTreeMap<String, u64>> =
        std::collections::BTreeMap::new();
    for group in &groups {
        counters.insert(group.clone(), std::collections::BTreeMap::new());
    }
    let mut total = 0u64;

    let mut entries = match tokio::fs::read_dir(state.sessions_dir()).await {
        Ok(entries) => entries,
        Err(_) => return Ok(Json(json!({ "total": 0, "counters": counters }))),
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        if !entry.path().is_dir() {
            continue;
        }
        let paths = SessionPaths::new(entry.path());
        let Ok(meta) = paths.read_meta().await else {
            continue;
        };
        if meta.archived_at_ms.is_some() {
            continue;
        }
        total += 1;
        let runtime = state
            .runtime(&meta.id)
            .await
            .unwrap_or_else(state_snapshot_placeholder);
        for group in &groups {
            let key = match group.as_str() {
                "lifecycle" => lifecycle_name(runtime.lifecycle).to_owned(),
                "activity" => activity_name(runtime.effective_activity()).to_owned(),
                "role" => meta.role.clone().unwrap_or_else(|| "без роли".to_owned()),
                _ => continue,
            };
            if let Some(bucket) = counters.get_mut(group) {
                *bucket.entry(key).or_insert(0) += 1;
            }
        }
    }

    Ok(Json(json!({ "total": total, "counters": counters })))
}

/// Заглушка рантайма для сессий, которых нет в памяти (после рестарта сервера).
fn state_snapshot_placeholder() -> crate::state::SessionRuntime {
    crate::state::SessionRuntime::default()
}

/// `GET /v1/sessions/{id}` — детали сессии.
pub async fn get_session(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let paths = SessionPaths::new(state.session_dir(&id));
    let meta = paths
        .read_meta()
        .await
        .map_err(|_| ApiError::not_found(format!("сессия `{id}` не найдена")))?;
    let index = paths.read_index().await.unwrap_or_default();
    state.ensure_runtime(&id).await;
    let runtime = state.runtime(&id).await.unwrap_or_default();
    Ok(Json(json!({
        "id": meta.id,
        "model": meta.model,
        "created_at_ms": meta.created_at_ms,
        "lifecycle": lifecycle_name(runtime.lifecycle),
        "activity": activity_name(runtime.effective_activity()),
        "current_turn": runtime.current_turn,
        "last_seq": index.last_seq(),
        "segments": index.segments.len(),
    })))
}

/// Параметры сообщений.
#[derive(Debug, Deserialize)]
pub struct MessagesQuery {
    /// Начать после этого `seq`.
    #[serde(default)]
    pub after_seq: Option<u64>,
    /// Сколько событий вернуть.
    #[serde(default)]
    pub limit: Option<usize>,
}

/// `GET /v1/sessions/{id}/messages` — сообщения из журнала.
pub async fn list_messages(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<MessagesQuery>,
) -> Result<Json<Value>, ApiError> {
    let reader = open_reader(&state, &id).await?;
    let after = query.after_seq.unwrap_or(0);
    let limit = query.limit.unwrap_or(50).min(500);
    let events = reader
        .read_range(after.saturating_add(1), u64::MAX)
        .await
        .map_err(internal)?;

    let mut projection = Projection::default();
    for envelope in events.iter().take(limit) {
        projection.apply(envelope);
    }
    Ok(Json(json!({
        "messages": projection.messages,
        "last_seq": events.iter().take(limit).map(|event| event.seq).max().unwrap_or(after),
        "has_more": events.len() > limit,
    })))
}

/// Запрос на отправку сообщения.
#[derive(Debug, Deserialize)]
pub struct PostMessageRequest {
    /// Текст сообщения.
    pub content: String,
}

/// `POST /v1/sessions/{id}/messages` — отправить сообщение (ход исполняется в фоне).
pub async fn post_message(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(request): Json<PostMessageRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    if request.content.trim().is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "сообщение не может быть пустым",
        ));
    }
    let paths = SessionPaths::new(state.session_dir(&id));
    if paths.read_meta().await.is_err() {
        return Err(ApiError::not_found(format!("сессия `{id}` не найдена")));
    }
    state.ensure_runtime(&id).await;

    // Идемпотентность: повтор с тем же ключом не создаёт второй ход (ADR-0002 §5).
    let idempotency_key = headers
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    if let Some(key) = &idempotency_key {
        let known = state.idempotency.lock().await;
        if let Some(found) = known.get(key)
            && found.session_id == id
        {
            return Ok((
                StatusCode::ACCEPTED,
                Json(json!({
                    "accepted": true,
                    "session_id": found.session_id,
                    "turn_id": found.turn_id,
                    "queue_position": 1,
                    "idempotent": true,
                })),
            ));
        }
    }

    // Бюджет исчерпан — новые ходы не начинаются: деньги кончились, а не «попробуем ещё».
    if state.budget.exhausted() {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "budget_exhausted",
            format!(
                "суточный бюджет исчерпан: {} из {} токенов",
                state.budget.used(),
                state.budget.limit()
            ),
        )
        .with(
            json!({ "used_tokens": state.budget.used(), "limit_tokens": state.budget.limit() }),
        ));
    }

    // Занятая сессия отвечает `busy` до проверки слотов: клиенту нужно понимать,
    // что дело в самой сессии, а не в перегрузке сервера.
    if state
        .runtime(&id)
        .await
        .map(|runtime| runtime.lifecycle == crate::state::Lifecycle::Working)
        .unwrap_or(false)
    {
        return Err(
            ApiError::new(StatusCode::CONFLICT, "busy", "в сессии уже выполняется ход")
                .with(json!({ "retry_after_ms": 1_000 })),
        );
    }

    // Слоты: сверх лимита одновременных ходов — честный отказ с задержкой (ADR-0007 §4).
    let permit = match state.slots.clone().try_acquire_owned() {
        Ok(permit) => permit,
        Err(_) => {
            return Err(ApiError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "server_busy",
                "достигнут лимит одновременных ходов",
            )
            .with(json!({ "retry_after_ms": 2_000 })));
        }
    };

    let turn_id = format!(
        "t-{}-{}",
        now_ms(),
        SESSION_COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let cancel = CancellationToken::new();
    if let Err(retry_after_ms) = state.begin_turn(&id, &turn_id, cancel.clone()).await {
        // Ход уже идёт: `busy` — штатный ответ, не ошибка (ADR-0002).
        return Err(
            ApiError::new(StatusCode::CONFLICT, "busy", "в сессии уже выполняется ход")
                .with(json!({ "retry_after_ms": retry_after_ms })),
        );
    }

    if let Some(key) = idempotency_key {
        crate::state::prune_idempotency(&state).await;
        state.idempotency.lock().await.insert(
            key,
            crate::state::IdempotentTurn {
                session_id: id.clone(),
                turn_id: turn_id.clone(),
                at: std::time::SystemTime::now(),
            },
        );
    }

    let state_for_task = state.clone();
    let id_for_task = id.clone();
    let turn_for_task = turn_id.clone();
    tokio::spawn(async move {
        run_turn(
            state_for_task,
            id_for_task,
            turn_for_task,
            request.content,
            cancel,
            permit,
        )
        .await;
    });

    Ok((
        StatusCode::ACCEPTED,
        Json(json!({
            "accepted": true,
            "session_id": id,
            "turn_id": turn_id,
            "queue_position": 1,
        })),
    ))
}

/// `POST /v1/sessions/{id}/cancel` — отменить текущий ход.
pub async fn cancel_turn(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let cancelled = state.cancel_turn(&id).await;
    Ok(Json(json!({ "cancelled": cancelled })))
}

/// `GET /v1/sessions/{id}/events` — SSE-поток событий журнала.
pub async fn stream_events(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<MessagesQuery>,
    headers: HeaderMap,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    // Курсор: заголовок Last-Event-ID приоритетнее query-параметра.
    let last_event_id = headers
        .get("last-event-id")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    let mut since = last_event_id.or(query.after_seq).unwrap_or(0);

    let reader = open_reader(&state, &id).await?;
    let mut live = state.bus.subscribe(&id).await;
    let stream = async_stream::stream! {
        loop {
            // 1. Догоняем журнал: он источник правды и воспроизводится при реконнекте.
            let batch = reader
                .read_range(since.saturating_add(1), u64::MAX)
                .await
                .unwrap_or_default();
            for envelope in batch.into_iter().take(200) {
                since = envelope.seq;
                let data = serde_json::to_string(&envelope).unwrap_or_default();
                yield Ok(Event::default()
                    .id(envelope.seq.to_string())
                    .event(event_name(&envelope))
                    .data(data));
            }

            // 2. Ждём либо новое событие журнала, либо живой дельты стрима.
            tokio::select! {
                received = live.recv() => {
                    match received {
                        Ok(crate::state::LiveEvent::TextDelta(delta)) => {
                            let data = json!({
                                "seq": since,
                                "type": "text_delta",
                                "delta": delta,
                            });
                            yield Ok(Event::default()
                                .event("text_delta")
                                .data(data.to_string()));
                        }
                        Ok(crate::state::LiveEvent::ReasoningDelta(delta)) => {
                            let data = json!({
                                "seq": since,
                                "type": "reasoning_delta",
                                "delta": delta,
                            });
                            yield Ok(Event::default()
                                .event("reasoning_delta")
                                .data(data.to_string()));
                        }
                        Err(_) => {
                            // Подписчик отстал или канал закрыт: ждём следующего опроса журнала.
                            tokio::time::sleep(Duration::from_millis(250)).await;
                        }
                    }
                }
                () = tokio::time::sleep(Duration::from_millis(250)) => {}
            }
        }
    };

    Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))))
}

/// Открыть читатель журнала сессии.
async fn open_reader(state: &AppState, id: &str) -> Result<SessionReader, ApiError> {
    let root = state.session_dir(id);
    if !root.exists() {
        return Err(ApiError::not_found(format!("сессия `{id}` не найдена")));
    }
    SessionReader::open(&root)
        .await
        .map_err(|error| internal(format!("не удалось открыть журнал: {error}")))
}

/// Внутренняя ошибка.
pub(crate) fn internal(error: impl std::fmt::Display) -> ApiError {
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal",
        error.to_string(),
    )
}

/// Имя типа события для SSE.
fn event_name(envelope: &SessionEventEnvelope) -> String {
    serde_json::to_value(&envelope.event)
        .ok()
        .and_then(|value| {
            value
                .get("type")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
        })
        .unwrap_or_else(|| "event".to_owned())
}

/// Имя жизненного цикла для фильтров.
fn lifecycle_name(lifecycle: Lifecycle) -> &'static str {
    match lifecycle {
        Lifecycle::Working => "working",
        Lifecycle::Idle => "idle",
    }
}

/// Имя активности для фильтров.
fn activity_name(activity: Activity) -> &'static str {
    match activity {
        Activity::Thinking => "thinking",
        Activity::Running => "running",
        Activity::Editing => "editing",
        Activity::Done => "done",
        Activity::Idle => "idle",
    }
}

/// Явно неиспользуемый импорт для документирования контракта сообщений.
#[allow(dead_code)]
fn _message_shape(_message: &Message) {}

/// Запрос создания воркспейса.
#[derive(Debug, Deserialize)]
pub struct CreateWorkspaceRequest {
    /// Путь к каталогу проекта.
    pub path: String,
    /// Родительский воркспейс.
    #[serde(default)]
    pub parent_id: Option<String>,
    /// Имя.
    #[serde(default)]
    pub name: Option<String>,
    /// Назначение.
    #[serde(default)]
    pub kind: Option<dsh_workspace::WorkspaceKind>,
}

/// `POST /v1/workspaces` — добавить воркспейс (идемпотентно по пути).
pub async fn create_workspace(
    State(state): State<Arc<AppState>>,
    Json(request): Json<CreateWorkspaceRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let (workspace, created) = state
        .workspaces
        .add(dsh_workspace::AddWorkspace {
            parent_id: request.parent_id,
            path: std::path::PathBuf::from(request.path),
            name: request.name,
            kind: request.kind,
            policy: None,
        })
        .await
        .map_err(workspace_error)?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((
        status,
        Json(json!({ "created": created, "workspace": workspace })),
    ))
}

/// `GET /v1/workspaces` — список воркспейсов.
pub async fn list_workspaces(State(state): State<Arc<AppState>>) -> Result<Json<Value>, ApiError> {
    let workspaces = state.workspaces.list().await.map_err(workspace_error)?;
    Ok(Json(
        json!({ "workspaces": workspaces, "count": workspaces.len() }),
    ))
}

/// `GET /v1/workspaces/{id}` — воркспейс с эффективной политикой.
pub async fn get_workspace(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let workspace = state
        .workspaces
        .get(&id)
        .await
        .map_err(workspace_error)?
        .ok_or_else(|| ApiError::not_found(format!("воркспейс `{id}` не найден")))?;
    let policy = state
        .workspaces
        .effective_policy(&id)
        .await
        .map_err(workspace_error)?;
    Ok(Json(
        json!({ "workspace": workspace, "effective_policy": policy }),
    ))
}

/// `GET /v1/workspaces/{id}/tree` — поддерево воркспейса.
pub async fn workspace_tree(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let tree = state.workspaces.tree(&id).await.map_err(workspace_error)?;
    Ok(Json(json!({ "workspaces": tree, "count": tree.len() })))
}

/// `POST /v1/workspaces/{id}/archive` — архивировать лист.
pub async fn archive_workspace(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let workspace = state
        .workspaces
        .archive(&id)
        .await
        .map_err(workspace_error)?;
    Ok(Json(json!({ "workspace": workspace })))
}

/// Запрос создания пресета.
#[derive(Debug, Deserialize)]
pub struct CreatePresetRequest {
    /// Имя пресета.
    pub name: String,
    /// Снимок параметров.
    #[serde(default)]
    pub spec: dsh_preset::PresetSpec,
}

/// `POST /v1/presets` — создать пресет (версия 1).
pub async fn create_preset(
    State(state): State<Arc<AppState>>,
    Json(request): Json<CreatePresetRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let (preset, version) = state
        .presets
        .create(&request.name, request.spec)
        .await
        .map_err(preset_error)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "preset": preset, "version": version })),
    ))
}

/// `GET /v1/presets` — список пресетов.
pub async fn list_presets(State(state): State<Arc<AppState>>) -> Result<Json<Value>, ApiError> {
    let presets = state.presets.list().await.map_err(preset_error)?;
    Ok(Json(json!({ "presets": presets, "count": presets.len() })))
}

/// `POST /v1/presets/{id}/versions` — новая версия пресета.
pub async fn add_preset_version(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(spec): Json<dsh_preset::PresetSpec>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let version = state
        .presets
        .add_version(&id, spec)
        .await
        .map_err(preset_error)?;
    Ok((StatusCode::CREATED, Json(json!({ "version": version }))))
}

/// `GET /v1/presets/{id}/versions/{version}` — конкретная версия.
pub async fn get_preset_version(
    State(state): State<Arc<AppState>>,
    Path((id, version)): Path<(String, u32)>,
) -> Result<Json<Value>, ApiError> {
    let version = state
        .presets
        .version(&id, version)
        .await
        .map_err(preset_error)?;
    Ok(Json(json!({ "version": version })))
}

/// Ошибки воркспейсов → HTTP.
pub(crate) fn workspace_error(error: dsh_workspace::WorkspaceError) -> ApiError {
    match error {
        dsh_workspace::WorkspaceError::NotFound(detail) => ApiError::not_found(detail),
        dsh_workspace::WorkspaceError::InvalidPath(detail)
        | dsh_workspace::WorkspaceError::Tree(detail)
        | dsh_workspace::WorkspaceError::Policy(detail) => {
            ApiError::new(StatusCode::BAD_REQUEST, "invalid_workspace", detail)
        }
        other => internal(other),
    }
}

/// Ошибки пресетов → HTTP.
fn preset_error(error: dsh_preset::PresetError) -> ApiError {
    match error {
        dsh_preset::PresetError::NotFound(detail) => ApiError::not_found(detail),
        dsh_preset::PresetError::Invalid(detail) => {
            ApiError::new(StatusCode::BAD_REQUEST, "invalid_preset", detail)
        }
        other => internal(other),
    }
}

/// Запрос поиска по памяти.
#[derive(Debug, Deserialize)]
pub struct MemorySearchRequest {
    /// Текст запроса.
    pub query: String,
    /// Пространства имён.
    #[serde(default)]
    pub namespaces: Vec<String>,
    /// Виды записей.
    #[serde(default)]
    pub kinds: Vec<dsh_memory::EntryKind>,
    /// Сколько результатов.
    #[serde(default)]
    pub limit: Option<usize>,
    /// Включать черновики.
    #[serde(default)]
    pub include_drafts: bool,
}

/// `POST /v1/memory/search` — поиск по памяти.
pub async fn memory_search(
    State(state): State<Arc<AppState>>,
    Json(request): Json<MemorySearchRequest>,
) -> Result<Json<Value>, ApiError> {
    let store = state.memory.clone();
    let query = dsh_memory::SearchQuery {
        query: request.query,
        namespaces: request.namespaces,
        kinds: request.kinds,
        limit: request.limit.unwrap_or(10),
        include_drafts: request.include_drafts,
    };
    let hits = tokio::task::spawn_blocking(move || store.search(&query))
        .await
        .map_err(|error| internal(format!("поиск упал: {error}")))?
        .map_err(memory_error)?;

    let items: Vec<Value> = hits
        .into_iter()
        .enumerate()
        .map(|(rank, hit)| {
            json!({
                "id": hit.entry.id,
                "title": hit.entry.title,
                "snippet": hit.snippet,
                "score": hit.score,
                "rank": rank + 1,
                "kind": hit.entry.kind,
                "status": hit.entry.status,
                "namespace": hit.entry.namespace,
            })
        })
        .collect();
    Ok(Json(json!({ "items": items, "count": items.len() })))
}

/// Запрос записи в память.
#[derive(Debug, Deserialize)]
pub struct MemoryWriteRequest {
    /// Пространство имён (по умолчанию `shared`).
    #[serde(default)]
    pub namespace: Option<String>,
    /// Вид записи.
    pub kind: dsh_memory::EntryKind,
    /// Заголовок.
    pub title: String,
    /// Текст.
    pub text: String,
    /// Класс.
    #[serde(default)]
    pub class: Option<dsh_memory::EntryClass>,
    /// Автор (по умолчанию `model`).
    #[serde(default)]
    pub author: Option<String>,
    /// Уверенность.
    #[serde(default)]
    pub confidence: Option<f32>,
    /// Источники.
    #[serde(default)]
    pub sources: Vec<dsh_memory::EntrySource>,
}

/// `POST /v1/memory/entries` — записать в память (всегда черновик).
pub async fn memory_write(
    State(state): State<Arc<AppState>>,
    Json(request): Json<MemoryWriteRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let namespace = request.namespace.unwrap_or_else(|| "shared".to_owned());
    let class = request.class.unwrap_or(match request.kind {
        dsh_memory::EntryKind::Decision => dsh_memory::EntryClass::Decisions,
        dsh_memory::EntryKind::CodeNote => dsh_memory::EntryClass::Cards,
        _ => dsh_memory::EntryClass::Facts,
    });
    let entry = dsh_memory::NewEntry {
        namespace,
        kind: request.kind,
        title: request.title,
        text: request.text,
        class,
        author: request.author.unwrap_or_else(|| "model".to_owned()),
        confidence: request.confidence.unwrap_or(0.5),
        sources: request.sources,
    };
    let store = state.memory.clone();
    let (stored, created) = tokio::task::spawn_blocking(move || store.write(entry))
        .await
        .map_err(|error| internal(format!("запись упала: {error}")))?
        .map_err(memory_error)?;
    Ok((
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        Json(json!({ "created": created, "entry": stored })),
    ))
}

/// `GET /v1/memory/entries/{id}` — запись по идентификатору.
pub async fn memory_get(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let store = state.memory.clone();
    let entry = tokio::task::spawn_blocking(move || store.get(&id))
        .await
        .map_err(|error| internal(format!("чтение упало: {error}")))?
        .map_err(memory_error)?
        .ok_or_else(|| ApiError::not_found("запись памяти не найдена".to_owned()))?;
    Ok(Json(json!({ "entry": entry })))
}

/// Запрос верификации.
#[derive(Debug, Deserialize)]
pub struct VerifyRequest {
    /// Кто верифицирует: `human`, `reviewer:*`, `verifier:*`, `tester:*`.
    pub verified_by: String,
}

/// `POST /v1/memory/entries/{id}/verify` — подтвердить запись.
pub async fn memory_verify(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(request): Json<VerifyRequest>,
) -> Result<Json<Value>, ApiError> {
    let store = state.memory.clone();
    let entry = tokio::task::spawn_blocking(move || store.verify(&id, &request.verified_by))
        .await
        .map_err(|error| internal(format!("верификация упала: {error}")))?
        .map_err(memory_error)?;
    Ok(Json(json!({ "entry": entry })))
}

/// Запрос инвалидации.
#[derive(Debug, Deserialize)]
pub struct InvalidateRequest {
    /// Причина устаревания.
    pub reason: String,
}

/// `POST /v1/memory/entries/{id}/invalidate` — пометить запись устаревшей.
pub async fn memory_invalidate(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(request): Json<InvalidateRequest>,
) -> Result<Json<Value>, ApiError> {
    let store = state.memory.clone();
    let entry = tokio::task::spawn_blocking(move || store.invalidate(&id, &request.reason))
        .await
        .map_err(|error| internal(format!("инвалидация упала: {error}")))?
        .map_err(memory_error)?;
    Ok(Json(json!({ "entry": entry })))
}

/// `GET /v1/memory/stats` — сводка по памяти.
pub async fn memory_stats(State(state): State<Arc<AppState>>) -> Result<Json<Value>, ApiError> {
    let store = state.memory.clone();
    let stats = tokio::task::spawn_blocking(move || store.stats())
        .await
        .map_err(|error| internal(format!("статистика упала: {error}")))?
        .map_err(memory_error)?;
    Ok(Json(json!(stats)))
}

/// Ошибки памяти → HTTP.
pub(crate) fn memory_error(error: dsh_memory::MemoryError) -> ApiError {
    match error {
        dsh_memory::MemoryError::NotFound(detail) => ApiError::not_found(detail),
        dsh_memory::MemoryError::Invalid(detail) => {
            ApiError::new(StatusCode::BAD_REQUEST, "invalid_memory", detail)
        }
        other => internal(other),
    }
}

/// `POST /v1/memory/maintenance` — применить TTL: старые записи уходят в `stale`.
pub async fn memory_maintenance(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, ApiError> {
    let store = state.memory.clone();
    let expired = tokio::task::spawn_blocking(move || store.expire_by_ttl())
        .await
        .map_err(|error| internal(format!("обслуживание памяти упало: {error}")))?
        .map_err(memory_error)?;
    Ok(Json(json!({ "expired": expired })))
}

/// `POST /v1/memory/entries/{id}/promote` — продвинуть подтверждённую запись в `shared`.
pub async fn memory_promote(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let store = state.memory.clone();
    let entry = tokio::task::spawn_blocking(move || store.promote_to_shared(&id))
        .await
        .map_err(|error| internal(format!("продвижение упало: {error}")))?
        .map_err(memory_error)?;
    Ok(Json(json!({ "entry": entry })))
}

/// Запрос создания доски.
#[derive(Debug, Deserialize)]
pub struct CreateBoardRequest {
    /// Воркспейс.
    pub workspace_id: String,
    /// Имя.
    pub name: String,
    /// WIP-лимит (по умолчанию 3).
    #[serde(default)]
    pub wip_limit: Option<usize>,
}

/// `POST /v1/boards` — создать доску.
pub async fn create_board(
    State(state): State<Arc<AppState>>,
    Json(request): Json<CreateBoardRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let store = state.kanban.clone();
    let board = tokio::task::spawn_blocking(move || {
        store.create_board(
            &request.workspace_id,
            &request.name,
            request.wip_limit.unwrap_or(3),
        )
    })
    .await
    .map_err(|error| internal(format!("создание доски упало: {error}")))?
    .map_err(kanban_error)?;
    Ok((StatusCode::CREATED, Json(json!({ "board": board }))))
}

/// Параметры списка досок.
#[derive(Debug, Deserialize)]
pub struct BoardsQuery {
    /// Фильтр по воркспейсу.
    #[serde(default)]
    pub workspace_id: Option<String>,
}

/// `GET /v1/boards` — список досок.
pub async fn list_boards(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardsQuery>,
) -> Result<Json<Value>, ApiError> {
    let store = state.kanban.clone();
    let workspace = query.workspace_id.clone();
    let boards = tokio::task::spawn_blocking(move || store.list_boards(workspace.as_deref()))
        .await
        .map_err(|error| internal(format!("список досок упал: {error}")))?
        .map_err(kanban_error)?;
    Ok(Json(json!({ "boards": boards, "count": boards.len() })))
}

/// `GET /v1/boards/{id}` — доска с карточками.
pub async fn get_board(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let store = state.kanban.clone();
    let board_id = id.clone();
    let (board, cards) = tokio::task::spawn_blocking(move || {
        let board = store.get_board(&board_id)?;
        let cards = store.list_cards(&board_id, None)?;
        Ok::<_, dsh_kanban::KanbanError>((board, cards))
    })
    .await
    .map_err(|error| internal(format!("чтение доски упало: {error}")))?
    .map_err(kanban_error)?;
    let board = board.ok_or_else(|| ApiError::not_found(format!("доска `{id}` не найдена")))?;
    Ok(Json(json!({ "board": board, "cards": cards })))
}

/// Запрос создания карточки.
#[derive(Debug, Deserialize)]
pub struct CreateCardRequest {
    /// Заголовок.
    pub title: String,
    /// Описание.
    #[serde(default)]
    pub description: String,
    /// Роль.
    #[serde(default)]
    pub role: Option<String>,
    /// Приоритет.
    #[serde(default)]
    pub priority: i64,
    /// Критерии приёмки.
    #[serde(default)]
    pub acceptance: Vec<String>,
    /// Зависимости.
    #[serde(default)]
    pub depends: Vec<String>,
    /// Сессия-исполнитель.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Ветка.
    #[serde(default)]
    pub branch: Option<String>,
}

/// `POST /v1/boards/{id}/cards` — создать карточку в `backlog`.
pub async fn create_card(
    State(state): State<Arc<AppState>>,
    Path(board_id): Path<String>,
    Json(request): Json<CreateCardRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let store = state.kanban.clone();
    let card = tokio::task::spawn_blocking(move || {
        store.create_card(dsh_kanban::NewCard {
            board_id,
            title: request.title,
            description: request.description,
            role: request.role,
            priority: request.priority,
            acceptance: request.acceptance,
            depends: request.depends,
            session_id: request.session_id,
            branch: request.branch,
        })
    })
    .await
    .map_err(|error| internal(format!("создание карточки упало: {error}")))?
    .map_err(kanban_error)?;
    Ok((StatusCode::CREATED, Json(json!({ "card": card }))))
}

/// Параметры списка карточек.
#[derive(Debug, Deserialize)]
pub struct CardsQuery {
    /// Фильтр по колонке.
    #[serde(default)]
    pub column: Option<String>,
}

/// `GET /v1/boards/{id}/cards` — карточки доски.
pub async fn list_cards(
    State(state): State<Arc<AppState>>,
    Path(board_id): Path<String>,
    Query(query): Query<CardsQuery>,
) -> Result<Json<Value>, ApiError> {
    let column = match query.column.as_deref() {
        Some(value) => Some(dsh_kanban::Column::parse(value).map_err(kanban_error)?),
        None => None,
    };
    let store = state.kanban.clone();
    let cards = tokio::task::spawn_blocking(move || store.list_cards(&board_id, column))
        .await
        .map_err(|error| internal(format!("список карточек упал: {error}")))?
        .map_err(kanban_error)?;
    Ok(Json(json!({ "cards": cards, "count": cards.len() })))
}

/// `GET /v1/cards/{id}` — карточка.
pub async fn get_card(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let store = state.kanban.clone();
    let card_id = id.clone();
    let card = tokio::task::spawn_blocking(move || store.get_card(&card_id))
        .await
        .map_err(|error| internal(format!("чтение карточки упало: {error}")))?
        .map_err(kanban_error)?
        .ok_or_else(|| ApiError::not_found(format!("карточка `{id}` не найдена")))?;
    Ok(Json(json!({ "card": card })))
}

/// Запрос перемещения карточки.
#[derive(Debug, Deserialize)]
pub struct MoveCardRequest {
    /// Целевая колонка.
    pub to: String,
    /// Кто перемещает.
    #[serde(default = "default_actor")]
    pub actor: String,
    /// Ожидаемая версия (оптимистичная блокировка).
    #[serde(default)]
    pub version: Option<u32>,
}

/// Актор по умолчанию.
fn default_actor() -> String {
    "api".to_owned()
}

/// `POST /v1/cards/{id}/move` — переместить карточку с проверкой правил.
pub async fn move_card(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(request): Json<MoveCardRequest>,
) -> Result<Json<Value>, ApiError> {
    let to = dsh_kanban::Column::parse(&request.to).map_err(kanban_error)?;
    let store = state.kanban.clone();
    let card = tokio::task::spawn_blocking(move || {
        store.move_card(&id, to, &request.actor, request.version)
    })
    .await
    .map_err(|error| internal(format!("перемещение упало: {error}")))?
    .map_err(kanban_error)?;
    Ok(Json(json!({ "card": card })))
}

/// Запрос NACK.
#[derive(Debug, Deserialize)]
pub struct NackRequest {
    /// Причина возврата.
    pub reason: String,
    /// Кто возвращает.
    #[serde(default = "default_actor")]
    pub actor: String,
}

/// `POST /v1/cards/{id}/nack` — вернуть карточку в `ready` с причиной.
pub async fn nack_card(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(request): Json<NackRequest>,
) -> Result<Json<Value>, ApiError> {
    let store = state.kanban.clone();
    let card =
        tokio::task::spawn_blocking(move || store.nack(&id, &request.reason, &request.actor))
            .await
            .map_err(|error| internal(format!("nack упал: {error}")))?
            .map_err(kanban_error)?;
    Ok(Json(json!({ "card": card })))
}

/// `POST /v1/cards/{id}/acceptance/{position}/complete` — закрыть критерий приёмки.
pub async fn complete_acceptance(
    State(state): State<Arc<AppState>>,
    Path((id, position)): Path<(String, usize)>,
) -> Result<Json<Value>, ApiError> {
    let store = state.kanban.clone();
    let card = tokio::task::spawn_blocking(move || store.complete_acceptance(&id, position))
        .await
        .map_err(|error| internal(format!("критерий упал: {error}")))?
        .map_err(kanban_error)?;
    Ok(Json(json!({ "card": card })))
}

/// Запрос claim.
#[derive(Debug, Deserialize)]
pub struct ClaimRequest {
    /// Роль, для которой берём работу.
    pub role: String,
    /// Кто берёт.
    #[serde(default = "default_actor")]
    pub owner: String,
}

/// `POST /v1/boards/{id}/claim` — атомарно взять следующую работу для роли.
pub async fn claim_card(
    State(state): State<Arc<AppState>>,
    Path(board_id): Path<String>,
    Json(request): Json<ClaimRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let store = state.kanban.clone();
    let card = tokio::task::spawn_blocking(move || {
        store.claim_next(&board_id, &request.role, &request.owner)
    })
    .await
    .map_err(|error| internal(format!("claim упал: {error}")))?
    .map_err(kanban_error)?;
    match card {
        Some(card) => Ok((StatusCode::OK, Json(json!({ "card": card })))),
        None => Ok((StatusCode::NO_CONTENT, Json(json!({ "card": null })))),
    }
}

/// Проверить имя сессии: `^[a-z][a-z0-9-]{1,31}$` и не зарезервировано.
fn validate_name(name: &str) -> Result<(), ApiError> {
    const RESERVED: &[&str] = &["system", "board", "memory", "all", "here"];
    let valid = name.len() >= 2
        && name.len() <= 32
        && name.starts_with(|character: char| character.is_ascii_lowercase())
        && name.chars().all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
        });
    if !valid {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_name",
            "имя: строчные латинские буквы, цифры и `-`, 2..32 символа, начинается с буквы",
        ));
    }
    if RESERVED.contains(&name) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_name",
            format!("имя `{name}` зарезервировано"),
        ));
    }
    Ok(())
}

/// Ошибки канбана → HTTP.
pub(crate) fn kanban_error(error: dsh_kanban::KanbanError) -> ApiError {
    match error {
        dsh_kanban::KanbanError::NotFound(detail) => ApiError::not_found(detail),
        dsh_kanban::KanbanError::WipLimit(limit) => ApiError::new(
            StatusCode::CONFLICT,
            "wip_limit",
            format!("достигнут WIP-лимит ({limit})"),
        ),
        dsh_kanban::KanbanError::VersionConflict { expected, actual } => ApiError::new(
            StatusCode::CONFLICT,
            "version_conflict",
            format!("карточка изменена: ожидали версию {expected}, в базе {actual}"),
        )
        .with(json!({ "expected": expected, "actual": actual })),
        dsh_kanban::KanbanError::Rule(detail) => {
            ApiError::new(StatusCode::BAD_REQUEST, "kanban_rule", detail)
        }
        other => internal(other),
    }
}

/// `POST /v1/cards/{id}/renew` — продлить аренду карточки.
pub async fn renew_card(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let store = state.kanban.clone();
    let card = tokio::task::spawn_blocking(move || store.renew_lease(&id))
        .await
        .map_err(|error| internal(format!("аренда упала: {error}")))?
        .map_err(kanban_error)?;
    Ok(Json(json!({ "card": card })))
}

/// Запрос обслуживания доски.
#[derive(Debug, Deserialize)]
pub struct MaintenanceRequest {
    /// TTL аренды, ms (по умолчанию 10 минут).
    #[serde(default)]
    pub lease_ttl_ms: Option<i64>,
    /// Порог пинга гейта, ms (по умолчанию 90 минут).
    #[serde(default)]
    pub gate_ping_ms: Option<i64>,
    /// Порог передачи гейта, ms (по умолчанию 3 часа).
    #[serde(default)]
    pub gate_reassign_ms: Option<i64>,
    /// Порог инцидента гейта, ms (по умолчанию сутки).
    #[serde(default)]
    pub gate_incident_ms: Option<i64>,
}

/// `POST /v1/boards/{id}/maintenance` — освободить истёкшие аренды и выдать события SLA.
pub async fn board_maintenance(
    State(state): State<Arc<AppState>>,
    Path(board_id): Path<String>,
    Json(request): Json<MaintenanceRequest>,
) -> Result<Json<Value>, ApiError> {
    let store = state.kanban.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        let released =
            store.expire_leases(&board_id, request.lease_ttl_ms.unwrap_or(10 * 60 * 1000))?;
        let sla = store.check_sla(
            &board_id,
            request.gate_ping_ms.unwrap_or(90 * 60 * 1000),
            request.gate_reassign_ms.unwrap_or(3 * 60 * 60 * 1000),
            request.gate_incident_ms.unwrap_or(24 * 60 * 60 * 1000),
        )?;
        Ok::<_, dsh_kanban::KanbanError>((released, sla))
    })
    .await
    .map_err(|error| internal(format!("обслуживание доски упало: {error}")))?
    .map_err(kanban_error)?;

    Ok(Json(json!({
        "released": outcome.0,
        "sla": outcome.1.iter().map(|(card_id, level)| json!({ "card_id": card_id, "event": level })).collect::<Vec<_>>(),
    })))
}

/// `GET /v1/boards/{id}/aging` — возраст карточек на ревью.
pub async fn board_aging(
    State(state): State<Arc<AppState>>,
    Path(board_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let store = state.kanban.clone();
    let aging = tokio::task::spawn_blocking(move || store.gate_aging(&board_id))
        .await
        .map_err(|error| internal(format!("aging упал: {error}")))?
        .map_err(kanban_error)?;
    Ok(Json(json!({
        "aging": aging
            .into_iter()
            .map(|(card_id, age_ms)| json!({ "card_id": card_id, "age_ms": age_ms }))
            .collect::<Vec<_>>(),
    })))
}

/// Параметры потока событий доски.
#[derive(Debug, Deserialize)]
pub struct BoardEventsQuery {
    /// Начать после этого `seq`.
    #[serde(default)]
    pub since: Option<i64>,
}

/// `GET /v1/boards/{id}/events` — SSE-поток событий доски.
pub async fn stream_board_events(
    State(state): State<Arc<AppState>>,
    Path(board_id): Path<String>,
    Query(query): Query<BoardEventsQuery>,
    headers: HeaderMap,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let last_event_id = headers
        .get("last-event-id")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<i64>().ok());
    let mut since = last_event_id.or(query.since).unwrap_or(0);
    let store = state.kanban.clone();

    let stream = async_stream::stream! {
        loop {
            let store = store.clone();
            let board = board_id.clone();
            let batch = tokio::task::spawn_blocking(move || store.events(&board, since, 100))
                .await
                .unwrap_or_else(|_| Ok(Vec::new()))
                .unwrap_or_default();
            for event in batch {
                since = event.seq;
                let data = serde_json::to_string(&event).unwrap_or_default();
                yield Ok(Event::default()
                    .id(event.seq.to_string())
                    .event(event.event_type)
                    .data(data));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    };

    Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))))
}

/// Запрос создания канала.
#[derive(Debug, Deserialize)]
pub struct CreateChannelRequest {
    /// Воркспейс.
    pub workspace_id: String,
    /// Имя канала (`#review` или произвольное).
    pub name: String,
    /// Вид канала.
    #[serde(default)]
    pub kind: Option<dsh_channel::ChannelKind>,
    /// Участники.
    #[serde(default)]
    pub members: Vec<String>,
}

/// `POST /v1/channels` — создать канал.
pub async fn create_channel(
    State(state): State<Arc<AppState>>,
    Json(request): Json<CreateChannelRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let store = state.channels.clone();
    let kind = request.kind.unwrap_or(dsh_channel::ChannelKind::Group);
    let channel = tokio::task::spawn_blocking(move || {
        store.create_channel(&request.workspace_id, &request.name, kind, &request.members)
    })
    .await
    .map_err(|error| internal(format!("создание канала упало: {error}")))?
    .map_err(channel_error)?;
    Ok((StatusCode::CREATED, Json(json!({ "channel": channel }))))
}

/// Параметры списка каналов.
#[derive(Debug, Deserialize)]
pub struct ChannelsQuery {
    /// Воркспейс.
    pub workspace_id: String,
}

/// `GET /v1/channels` — каналы воркспейса.
pub async fn list_channels(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ChannelsQuery>,
) -> Result<Json<Value>, ApiError> {
    let store = state.channels.clone();
    let channels = tokio::task::spawn_blocking(move || store.list_channels(&query.workspace_id))
        .await
        .map_err(|error| internal(format!("список каналов упал: {error}")))?
        .map_err(channel_error)?;
    Ok(Json(
        json!({ "channels": channels, "count": channels.len() }),
    ))
}

/// Запрос отправки в канал.
#[derive(Debug, Deserialize)]
pub struct PostChannelMessage {
    /// Отправитель (сессия).
    pub from: String,
    /// Текст.
    pub body: String,
    /// Ссылки.
    #[serde(default)]
    pub refs: Vec<String>,
    /// Приоритет доставки (по умолчанию — по виду сообщения: наряд 100, отчёт 50, прочее 0).
    #[serde(default)]
    pub priority: Option<i64>,
}

/// `POST /v1/channels/{id}/messages` — отправить сообщение.
pub async fn post_channel_message(
    State(state): State<Arc<AppState>>,
    Path(channel_id): Path<String>,
    Json(request): Json<PostChannelMessage>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let store = state.channels.clone();
    let priority = request.priority;
    let message = tokio::task::spawn_blocking(move || {
        let message =
            store.post_message(&channel_id, &request.from, &request.body, &request.refs)?;
        if let Some(priority) = priority {
            // Приоритет ставим всем получателям канала, кроме отправителя.
            for recipient in store.channel_members(&channel_id)? {
                if recipient == request.from {
                    continue;
                }
                store.set_priority(&recipient, &message.id, priority)?;
            }
        }
        Ok::<_, dsh_channel::ChannelError>(message)
    })
    .await
    .map_err(|error| internal(format!("отправка упала: {error}")))?
    .map_err(channel_error)?;
    Ok((StatusCode::CREATED, Json(json!({ "message": message }))))
}

/// Параметры сообщений канала.
#[derive(Debug, Deserialize)]
pub struct ChannelMessagesQuery {
    /// Начать после этого `seq`.
    #[serde(default)]
    pub since: Option<i64>,
    /// Сколько вернуть.
    #[serde(default)]
    pub limit: Option<usize>,
}

/// `GET /v1/channels/{id}/messages` — сообщения канала.
pub async fn list_channel_messages(
    State(state): State<Arc<AppState>>,
    Path(channel_id): Path<String>,
    Query(query): Query<ChannelMessagesQuery>,
) -> Result<Json<Value>, ApiError> {
    let store = state.channels.clone();
    let since = query.since.unwrap_or(0);
    let limit = query.limit.unwrap_or(50).min(200);
    let messages = tokio::task::spawn_blocking(move || store.messages(&channel_id, since, limit))
        .await
        .map_err(|error| internal(format!("чтение сообщений упало: {error}")))?
        .map_err(channel_error)?;
    Ok(Json(
        json!({ "messages": messages, "count": messages_count(&messages) }),
    ))
}

/// Длина списка сообщений (для читаемости ответа).
fn messages_count(messages: &[dsh_channel::Message]) -> usize {
    messages.len()
}

/// `GET /v1/inbox/{session}` — непрочитанные сообщения сессии.
pub async fn get_inbox(
    State(state): State<Arc<AppState>>,
    Path(session): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let store = state.channels.clone();
    let items = tokio::task::spawn_blocking(move || store.inbox(&session))
        .await
        .map_err(|error| internal(format!("чтение входящих упало: {error}")))?
        .map_err(channel_error)?;
    Ok(Json(json!({ "items": items, "count": items.len() })))
}

/// Запрос подтверждения доставки.
#[derive(Debug, Deserialize)]
pub struct AckRequest {
    /// Сообщение.
    pub message_id: String,
    /// Статус: `delivered` или `read`.
    #[serde(default)]
    pub status: Option<String>,
}

/// `POST /v1/inbox/{session}/ack` — подтвердить доставку/прочтение.
pub async fn ack_inbox(
    State(state): State<Arc<AppState>>,
    Path(session): Path<String>,
    Json(request): Json<AckRequest>,
) -> Result<Json<Value>, ApiError> {
    let status = match request.status.as_deref() {
        Some("read") => dsh_channel::DeliveryStatus::Read,
        _ => dsh_channel::DeliveryStatus::Delivered,
    };
    let store = state.channels.clone();
    tokio::task::spawn_blocking(move || store.acknowledge(&request.message_id, &session, status))
        .await
        .map_err(|error| internal(format!("подтверждение упало: {error}")))?
        .map_err(channel_error)?;
    Ok(Json(json!({ "acknowledged": true })))
}

/// Запрос отправки по имени.
#[derive(Debug, Deserialize)]
pub struct SendByNameRequest {
    /// Воркспейс (нужен для резолвинга имени).
    pub workspace_id: String,
    /// Отправитель.
    pub from: String,
    /// Имя адресата (`analyst` или `@analyst`).
    pub to: String,
    /// Текст.
    pub body: String,
    /// Ссылки.
    #[serde(default)]
    pub refs: Vec<String>,
}

/// `POST /v1/messages` — отправить сообщение по имени сессии.
pub async fn send_message_by_name(
    State(state): State<Arc<AppState>>,
    Json(request): Json<SendByNameRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let name = request.to.trim_start_matches('@');
    let target = state
        .find_session_by_name(&request.workspace_id, name)
        .await
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::NOT_FOUND,
                "name_not_found",
                format!("сессия `{name}` не найдена в воркспейсе"),
            )
        })?;

    // Отправитель тоже хранится как идентификатор сессии: inbox адресуется по id.
    let from_name = request.from.trim_start_matches('@');
    let sender = state
        .find_session_by_name(&request.workspace_id, from_name)
        .await
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::NOT_FOUND,
                "name_not_found",
                format!("отправитель `{from_name}` не найден в воркспейсе"),
            )
        })?;

    let store = state.channels.clone();
    let workspace_id = request.workspace_id.clone();
    let from = sender.id.clone();
    let to_id = target.id.clone();
    let body = request.body.clone();
    let refs = request.refs.clone();
    let result = tokio::task::spawn_blocking(move || {
        let channel = store.direct_channel(&workspace_id, &from, &to_id)?;
        store.post_message(&channel.id, &from, &body, &refs)
    })
    .await
    .map_err(|error| internal(format!("отправка по имени упала: {error}")))?
    .map_err(channel_error)?;

    Ok((
        StatusCode::CREATED,
        Json(json!({ "message": result, "to_session": target.id })),
    ))
}

/// `GET /v1/names/{name}` — резолвинг имени сессии в воркспейсе.
pub async fn resolve_name(
    State(state): State<Arc<AppState>>,
    Path(name): Path<String>,
    Query(query): Query<ChannelsQuery>,
) -> Result<Json<Value>, ApiError> {
    let target = state
        .find_session_by_name(&query.workspace_id, &name)
        .await
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::NOT_FOUND,
                "name_not_found",
                format!("сессия `{name}` не найдена"),
            )
        })?;
    Ok(Json(json!({ "name": name, "session_id": target.id })))
}

/// Ошибки каналов → HTTP.
pub(crate) fn channel_error(error: dsh_channel::ChannelError) -> ApiError {
    match error {
        dsh_channel::ChannelError::NotFound(detail) => ApiError::not_found(detail),
        dsh_channel::ChannelError::Rule(detail) => {
            ApiError::new(StatusCode::BAD_REQUEST, "channel_rule", detail)
        }
        dsh_channel::ChannelError::RateLimited { retry_after_ms } => ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "channel_rate_limited",
            "слишком много сообщений",
        )
        .with(json!({ "retry_after_ms": retry_after_ms })),
        dsh_channel::ChannelError::LoopDetected { a, b } => ApiError::new(
            StatusCode::CONFLICT,
            "loop_detected",
            format!("петля сообщений между {a} и {b}"),
        ),
        other => internal(other),
    }
}

/// Запрос наряда вниз по вертикали.
#[derive(Debug, Deserialize)]
pub struct CreateOrderRequest {
    /// Воркспейс-родитель (ставит наряд).
    pub from_workspace: String,
    /// Сессия-постановщик.
    pub from_session: String,
    /// Дочерний воркспейс (получает наряд).
    pub to_workspace: String,
    /// Сессия-получатель (например, оркестратор сервиса).
    pub to_session: String,
    /// Цель наряда.
    pub goal: String,
    /// Критерии приёмки.
    #[serde(default)]
    pub acceptance: Vec<String>,
    /// Приоритет.
    #[serde(default)]
    pub priority: i64,
    /// Срок, ms UNIX.
    #[serde(default)]
    pub deadline_ms: Option<i64>,
}

/// `POST /v1/orders` — поставить наряд по ребру дерева воркспейсов.
pub async fn create_order(
    State(state): State<Arc<AppState>>,
    Json(request): Json<CreateOrderRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    validate_edge(&state, &request.from_workspace, &request.to_workspace, true).await?;

    let store = state.channels.clone();
    let workspace_id = request.from_workspace.clone();
    let from = request.from_session.clone();
    let to = request.to_session.clone();
    let goal = request.goal.clone();
    let payload = json!({
        "acceptance": request.acceptance,
        "priority": request.priority,
        "deadline_ms": request.deadline_ms,
    });

    let message = tokio::task::spawn_blocking(move || {
        let channel = store.direct_channel(&workspace_id, &from, &to)?;
        store.post_typed_message(
            &channel.id,
            &from,
            &goal,
            &[],
            dsh_channel::MessageKind::Order,
            payload,
        )
    })
    .await
    .map_err(|error| internal(format!("наряд упал: {error}")))?
    .map_err(channel_error)?;

    Ok((
        StatusCode::CREATED,
        Json(json!({ "order": message, "order_id": message.id })),
    ))
}

/// Запрос отчёта вверх по вертикали.
#[derive(Debug, Deserialize)]
pub struct CreateReportRequest {
    /// Наряд.
    pub order_id: String,
    /// Воркспейс-ребёнок (отчитывается).
    pub from_workspace: String,
    /// Сессия-отправитель.
    pub from_session: String,
    /// Воркспейс-родитель.
    pub to_workspace: String,
    /// Сессия-получатель.
    pub to_session: String,
    /// Статус: done / partial / blocked / rejected.
    pub status: String,
    /// Резюме.
    pub summary: String,
}

/// `POST /v1/orders/{id}/report` — отчёт вверх по вертикали.
pub async fn create_report(
    State(state): State<Arc<AppState>>,
    Path(order_id): Path<String>,
    Json(request): Json<CreateReportRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    // Отчёт идёт вверх: родитель = to_workspace.
    validate_edge(
        &state,
        &request.from_workspace,
        &request.to_workspace,
        false,
    )
    .await?;
    if !matches!(
        request.status.as_str(),
        "done" | "partial" | "blocked" | "rejected"
    ) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_report",
            "статус отчёта: done | partial | blocked | rejected",
        ));
    }

    let store = state.channels.clone();
    let workspace_id = request.to_workspace.clone();
    let from = request.from_session.clone();
    let to = request.to_session.clone();
    let summary = request.summary.clone();
    let payload = json!({ "order_id": order_id, "status": request.status });

    let message = tokio::task::spawn_blocking(move || {
        let channel = store.direct_channel(&workspace_id, &from, &to)?;
        store.post_typed_message(
            &channel.id,
            &from,
            &summary,
            &[],
            dsh_channel::MessageKind::Report,
            payload,
        )
    })
    .await
    .map_err(|error| internal(format!("отчёт упал: {error}")))?
    .map_err(channel_error)?;

    Ok((StatusCode::CREATED, Json(json!({ "report": message }))))
}

/// Проверить, что два воркспейса связаны ребром дерева, и направление движения.
async fn validate_edge(
    state: &Arc<AppState>,
    from_workspace: &str,
    to_workspace: &str,
    downward: bool,
) -> Result<(), ApiError> {
    let from = state
        .workspaces
        .get(from_workspace)
        .await
        .map_err(workspace_error)?
        .ok_or_else(|| ApiError::not_found(format!("воркспейс `{from_workspace}` не найден")))?;
    let to = state
        .workspaces
        .get(to_workspace)
        .await
        .map_err(workspace_error)?
        .ok_or_else(|| ApiError::not_found(format!("воркспейс `{to_workspace}` не найден")))?;

    let adjacent = to.parent_id.as_deref() == Some(from.id.as_str())
        || from.parent_id.as_deref() == Some(to.id.as_str());
    if !adjacent {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "not_adjacent",
            "наряд и отчёт ходят только по рёбрам дерева воркспейсов",
        ));
    }
    if downward && to.parent_id.as_deref() != Some(from.id.as_str()) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "wrong_direction",
            "наряд ставится только вниз: родитель → ребёнок",
        ));
    }
    if !downward && from.parent_id.as_deref() != Some(to.id.as_str()) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "wrong_direction",
            "отчёт идёт только вверх: ребёнок → родитель",
        ));
    }
    Ok(())
}

/// Запрос выдачи capability.
#[derive(Debug, Deserialize)]
pub struct GrantCapabilityRequest {
    /// Кому выдан (воркспейс-получатель).
    pub workspace_id: String,
    /// Разрешённые корни (файлы или каталоги).
    pub paths: Vec<String>,
    /// Режим: read или write.
    #[serde(default)]
    pub mode: Option<String>,
    /// Срок жизни, секунды (по умолчанию 1 час, максимум 24 часа).
    #[serde(default)]
    pub ttl_secs: Option<u64>,
    /// Кто выдал.
    #[serde(default)]
    pub granted_by: Option<String>,
}

/// `POST /v1/capabilities` — выдать доступ к чужим корням с TTL.
pub async fn grant_capability(
    State(state): State<Arc<AppState>>,
    Json(request): Json<GrantCapabilityRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    if request.paths.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_capability",
            "нужен хотя бы один путь",
        ));
    }
    let ttl_secs = request.ttl_secs.unwrap_or(3600).min(24 * 3600);
    let paths: Vec<std::path::PathBuf> =
        request.paths.iter().map(std::path::PathBuf::from).collect();
    let capability = state
        .capabilities
        .grant(
            &request.workspace_id,
            paths,
            request.mode.as_deref().unwrap_or("read"),
            (ttl_secs as i64) * 1000,
            request.granted_by.as_deref().unwrap_or("api"),
        )
        .await;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "capability": capability })),
    ))
}

/// `GET /v1/capabilities` — выданные гранты.
pub async fn list_capabilities(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, ApiError> {
    let capabilities = state.capabilities.list().await;
    Ok(Json(json!({
        "capabilities": capabilities,
        "count": capabilities.len(),
    })))
}

/// `DELETE /v1/capabilities/{id}` — отозвать грант.
pub async fn revoke_capability(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let revoked = state.capabilities.revoke(&id).await;
    if !revoked {
        return Err(ApiError::not_found(format!("грант `{id}` не найден")));
    }
    Ok(Json(json!({ "revoked": true })))
}

/// `GET /v1/sre/status` — метрики хоста и открытые инциденты.
pub async fn sre_status(State(state): State<Arc<AppState>>) -> Result<Json<Value>, ApiError> {
    let metrics = dsh_sre::collect_host_metrics(&state.config.paths.data_dir);
    let incidents = state.sre.open();
    Ok(Json(json!({
        "metrics": metrics,
        "thresholds": state.sre.thresholds(),
        "incidents": incidents,
    })))
}

/// `GET /v1/incidents` — инциденты (все).
pub async fn list_incidents(State(state): State<Arc<AppState>>) -> Result<Json<Value>, ApiError> {
    let incidents = state.sre.list();
    Ok(Json(
        json!({ "incidents": incidents, "count": incidents.len() }),
    ))
}

/// `POST /v1/incidents/{id}/ack` — взять инцидент в разбор.
pub async fn ack_incident(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let incident = state.sre.acknowledge(&id).map_err(sre_error)?;
    Ok(Json(json!({ "incident": incident })))
}

/// `POST /v1/incidents/{id}/resolve` — закрыть инцидент.
pub async fn resolve_incident(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let incident = state.sre.resolve(&id).map_err(sre_error)?;
    Ok(Json(json!({ "incident": incident })))
}

/// Ошибки SRE → HTTP.
pub(crate) fn sre_error(error: dsh_sre::SreError) -> ApiError {
    match error {
        dsh_sre::SreError::NotFound(detail) => ApiError::not_found(detail),
    }
}

/// Запрос создания цели.
#[derive(Debug, Deserialize)]
pub struct CreateGoalRequest {
    /// Воркспейс.
    pub workspace_id: String,
    /// Название.
    pub title: String,
    /// Формулировка.
    pub objective: String,
    /// Автор.
    #[serde(default)]
    pub author: Option<String>,
}

/// `POST /v1/goals` — создать цель (черновик, версия 1).
pub async fn create_goal(
    State(state): State<Arc<AppState>>,
    Json(request): Json<CreateGoalRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let store = state.goals.clone();
    let goal = tokio::task::spawn_blocking(move || {
        store.create(
            &request.workspace_id,
            &request.title,
            &request.objective,
            request.author.as_deref().unwrap_or("human"),
        )
    })
    .await
    .map_err(|error| internal(format!("создание цели упало: {error}")))?
    .map_err(goal_error)?;
    Ok((StatusCode::CREATED, Json(json!({ "goal": goal }))))
}

/// Параметры списка целей.
#[derive(Debug, Deserialize)]
pub struct GoalsQuery {
    /// Воркспейс.
    pub workspace_id: String,
}

/// `GET /v1/goals` — цели воркспейса.
pub async fn list_goals(
    State(state): State<Arc<AppState>>,
    Query(query): Query<GoalsQuery>,
) -> Result<Json<Value>, ApiError> {
    let store = state.goals.clone();
    let goals = tokio::task::spawn_blocking(move || store.list(&query.workspace_id))
        .await
        .map_err(|error| internal(format!("список целей упал: {error}")))?
        .map_err(goal_error)?;
    Ok(Json(json!({ "goals": goals, "count": goals.len() })))
}

/// `GET /v1/goals/{id}` — цель.
pub async fn get_goal(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let store = state.goals.clone();
    let goal_id = id.clone();
    let goal = tokio::task::spawn_blocking(move || store.get(&goal_id))
        .await
        .map_err(|error| internal(format!("чтение цели упало: {error}")))?
        .map_err(goal_error)?
        .ok_or_else(|| ApiError::not_found(format!("цель `{id}` не найдена")))?;
    Ok(Json(json!({ "goal": goal })))
}

/// Запрос новой версии формулировки.
#[derive(Debug, Deserialize)]
pub struct ReviseGoalRequest {
    /// Новая формулировка.
    pub objective: String,
    /// Что изменилось.
    #[serde(default)]
    pub note: Option<String>,
    /// Автор.
    #[serde(default)]
    pub author: Option<String>,
}

/// `POST /v1/goals/{id}/versions` — новая версия формулировки.
pub async fn revise_goal(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(request): Json<ReviseGoalRequest>,
) -> Result<Json<Value>, ApiError> {
    let store = state.goals.clone();
    let goal = tokio::task::spawn_blocking(move || {
        store.revise(
            &id,
            &request.objective,
            request.note.as_deref(),
            request.author.as_deref().unwrap_or("human"),
        )
    })
    .await
    .map_err(|error| internal(format!("правка цели упала: {error}")))?
    .map_err(goal_error)?;
    Ok(Json(json!({ "goal": goal })))
}

/// Запрос утверждения версии.
#[derive(Debug, Deserialize)]
pub struct ApproveGoalRequest {
    /// Версия.
    pub version: u32,
    /// Кто утверждает.
    #[serde(default)]
    pub actor: Option<String>,
}

/// `POST /v1/goals/{id}/approve` — утвердить версию.
pub async fn approve_goal(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(request): Json<ApproveGoalRequest>,
) -> Result<Json<Value>, ApiError> {
    let store = state.goals.clone();
    let goal = tokio::task::spawn_blocking(move || {
        store.approve(
            &id,
            request.version,
            request.actor.as_deref().unwrap_or("human"),
        )
    })
    .await
    .map_err(|error| internal(format!("утверждение цели упало: {error}")))?
    .map_err(goal_error)?;
    Ok(Json(json!({ "goal": goal })))
}

/// `POST /v1/goals/{id}/start` — «ПОЕХАЛИ»: начать работу по утверждённой версии.
pub async fn start_goal(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let store = state.goals.clone();
    let goal = tokio::task::spawn_blocking(move || store.start(&id))
        .await
        .map_err(|error| internal(format!("старт цели упал: {error}")))?
        .map_err(goal_error)?;
    Ok(Json(json!({ "goal": goal })))
}

/// Запрос паузы.
#[derive(Debug, Deserialize)]
pub struct PauseGoalRequest {
    /// Причина.
    #[serde(default)]
    pub reason: String,
}

/// `POST /v1/goals/{id}/pause` — приостановить.
pub async fn pause_goal(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(request): Json<PauseGoalRequest>,
) -> Result<Json<Value>, ApiError> {
    let store = state.goals.clone();
    let goal = tokio::task::spawn_blocking(move || store.pause(&id, &request.reason))
        .await
        .map_err(|error| internal(format!("пауза цели упала: {error}")))?
        .map_err(goal_error)?;
    Ok(Json(json!({ "goal": goal })))
}

/// `POST /v1/goals/{id}/complete` — завершить цель.
pub async fn complete_goal(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let store = state.goals.clone();
    let goal = tokio::task::spawn_blocking(move || store.complete(&id))
        .await
        .map_err(|error| internal(format!("завершение цели упало: {error}")))?
        .map_err(goal_error)?;
    Ok(Json(json!({ "goal": goal })))
}

/// Запрос плана.
#[derive(Debug, Deserialize)]
pub struct SetPlanRequest {
    /// Шаги: заголовок и роль.
    pub steps: Vec<PlanStepRequest>,
}

/// Шаг плана в запросе.
#[derive(Debug, Deserialize)]
pub struct PlanStepRequest {
    /// Заголовок.
    pub title: String,
    /// Роль.
    #[serde(default)]
    pub role: Option<String>,
}

/// `POST /v1/goals/{id}/plan` — задать план.
pub async fn set_goal_plan(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(request): Json<SetPlanRequest>,
) -> Result<Json<Value>, ApiError> {
    let store = state.goals.clone();
    let steps: Vec<(String, Option<String>)> = request
        .steps
        .into_iter()
        .map(|step| (step.title, step.role))
        .collect();
    let goal = tokio::task::spawn_blocking(move || store.set_plan(&id, &steps))
        .await
        .map_err(|error| internal(format!("план цели упал: {error}")))?
        .map_err(goal_error)?;
    Ok(Json(json!({ "goal": goal })))
}

/// `POST /v1/goals/{id}/plan/{position}/complete` — отметить шаг плана.
pub async fn complete_goal_step(
    State(state): State<Arc<AppState>>,
    Path((id, position)): Path<(String, usize)>,
) -> Result<Json<Value>, ApiError> {
    let store = state.goals.clone();
    let goal = tokio::task::spawn_blocking(move || store.complete_step(&id, position))
        .await
        .map_err(|error| internal(format!("шаг плана упал: {error}")))?
        .map_err(goal_error)?;
    Ok(Json(json!({ "goal": goal })))
}

/// Ошибки целей → HTTP.
pub(crate) fn goal_error(error: dsh_goal::GoalError) -> ApiError {
    match error {
        dsh_goal::GoalError::NotFound(detail) => ApiError::not_found(detail),
        dsh_goal::GoalError::Rule(detail) => {
            ApiError::new(StatusCode::BAD_REQUEST, "goal_rule", detail)
        }
        other => internal(other),
    }
}

/// Запрос импорта карточек из файловой доски.
#[derive(Debug, Deserialize)]
pub struct ImportCardsRequest {
    /// Путь к каталогу `.kanban` (или к самому каталогу карточек).
    pub path: String,
}

/// `POST /v1/boards/{id}/import` — импортировать карточки из `.kanban/tasks|cards/*.md`.
///
/// Понимает формат плагина `dsh-kanban` (`tasks/NNN.md`) и формат этого репозитория
/// (`cards/K-XXX-*.md`): frontmatter `id/title/status/owner/role/spec/tokens/branch/worktree/updated/note`,
/// тело — описание, чек-лист — критерии приёмки. Идемпотентно по `external_id`: изменившиеся обновляются.
pub async fn import_cards(
    State(state): State<Arc<AppState>>,
    Path(board_id): Path<String>,
    Json(request): Json<ImportCardsRequest>,
) -> Result<Json<Value>, ApiError> {
    let root = std::path::PathBuf::from(&request.path);
    if !root.is_dir() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_path",
            format!("`{}` — не каталог", root.display()),
        ));
    }

    let mut report = crate::kanban_sync::SyncReport::default();
    crate::kanban_sync::sync_directory(&state.kanban, &board_id, &root, &mut report).await;
    Ok(Json(json!({
        "imported": report.imported,
        "updated": report.updated,
        "skipped": report.unchanged,
        "failed": report.failed,
        "failed_files": report.failed_files,
    })))
}

/// `POST /v1/sync` — принудительная автосинхронизация досок из `.kanban`.
pub async fn sync_now(State(state): State<Arc<AppState>>) -> Result<Json<Value>, ApiError> {
    let report = crate::kanban_sync::sync_all(&state)
        .await
        .map_err(|error| internal(format!("синхронизация упала: {error}")))?;
    Ok(Json(json!(report)))
}

/// `GET /board` — страница доски. С loopback ставит HttpOnly-cookie с токеном,
/// чтобы доска открывалась без ручного ввода (ADR-0004, раздел про доску).
pub async fn board_page(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    let mut response = axum::response::Html(crate::board_ui::BOARD_PAGE).into_response();
    if crate::auth::is_loopback_host(&headers) {
        let cookie = format!(
            "dsh_token={}; Path=/; HttpOnly; SameSite=Strict; Max-Age=604800",
            state.token
        );
        if let Ok(value) = axum::http::HeaderValue::from_str(&cookie) {
            response
                .headers_mut()
                .append(axum::http::header::SET_COOKIE, value);
        }
    }
    response
}

/// Запрос материализации плана цели в карточки доски.
#[derive(Debug, Deserialize)]
pub struct MaterializePlanRequest {
    /// Доска, на которую кладём карточки.
    pub board_id: String,
}

/// `POST /v1/goals/{id}/plan/materialize` — превратить шаги плана в карточки доски.
///
/// Каждая карточка получает роль шага, критерий приёмки «готово» и зависимость от предыдущего шага,
/// так что диспетчер не может взять шаг раньше, чем закрыт предыдущий.
pub async fn materialize_plan(
    State(state): State<Arc<AppState>>,
    Path(goal_id): Path<String>,
    Json(request): Json<MaterializePlanRequest>,
) -> Result<Json<Value>, ApiError> {
    let goals = state.goals.clone();
    let goal = tokio::task::spawn_blocking(move || goals.get(&goal_id))
        .await
        .map_err(|error| internal(format!("чтение цели упало: {error}")))?
        .map_err(goal_error)?
        .ok_or_else(|| ApiError::not_found("цель не найдена".to_owned()))?;

    if goal.plan.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "goal_rule",
            "у цели нет плана: сначала задай шаги",
        ));
    }

    let store = state.kanban.clone();
    let board_id = request.board_id.clone();
    let goal_title = goal.title.clone();
    let goal_id_value = goal.id.clone();
    let mut created = Vec::new();
    let mut previous: Option<String> = None;
    let mut steps = Vec::new();

    for step in &goal.plan {
        if let Some(card_id) = &step.card_id {
            previous = Some(card_id.clone());
            steps.push(json!({ "position": step.position, "card_id": card_id, "existing": true }));
            continue;
        }
        let title = step.title.clone();
        let role = step.role.clone();
        let description = format!("Шаг плана цели «{goal_title}».");
        let depends: Vec<String> = previous.iter().cloned().collect();
        let store = store.clone();
        let board = board_id.clone();
        let card = tokio::task::spawn_blocking(move || {
            store.create_card(dsh_kanban::NewCard {
                board_id: board,
                title,
                description,
                role,
                priority: 0,
                acceptance: vec!["шаг выполнен и проверен".to_owned()],
                depends,
                session_id: None,
                branch: None,
            })
        })
        .await
        .map_err(|error| internal(format!("создание карточки упало: {error}")))?
        .map_err(kanban_error)?;

        let goal_id = goal_id_value.clone();
        let card_id = card.id.clone();
        let position = step.position;
        let goals = state.goals.clone();
        tokio::task::spawn_blocking(move || goals.set_step_card(&goal_id, position, &card_id))
            .await
            .map_err(|error| internal(format!("привязка карточки упала: {error}")))?
            .map_err(goal_error)?;

        previous = Some(card.id.clone());
        created.push(card.id.clone());
        steps.push(json!({ "position": step.position, "card_id": card.id, "existing": false }));
    }

    Ok(Json(json!({ "created": created, "steps": steps })))
}

/// Запрос продвижения доски.
#[derive(Debug, Deserialize)]
pub struct AdvanceRequest {
    /// Роль, за которую выдаём работу (по умолчанию `worker`).
    #[serde(default)]
    pub role: Option<String>,
    /// Воркспейс: в нём ищем сессию роли. Если не задан — доска ищется по всем.
    #[serde(default)]
    pub workspace_id: Option<String>,
}

/// `POST /v1/boards/{id}/advance` — диспетчер: взять готовую работу и отправить наряд в сессию роли.
///
/// Та же логика, что у таймера автопилота (см. [`crate::pipeline::advance`]).
pub async fn advance_board(
    State(state): State<Arc<AppState>>,
    Path(board_id): Path<String>,
    Json(request): Json<AdvanceRequest>,
) -> Result<Json<Value>, ApiError> {
    let role = request.role.clone().unwrap_or_else(|| "worker".to_owned());
    let workspace = request.workspace_id.clone();
    let report = crate::pipeline::advance(&state, &board_id, &role, workspace.as_deref()).await?;
    Ok(Json(report))
}

/// Запрос сбора результатов доски.
#[derive(Debug, Deserialize)]
pub struct CollectRequest {
    /// Ограничить доску ролью (необязательно).
    #[serde(default)]
    pub role: Option<String>,
}

/// `POST /v1/boards/{id}/collect` — забрать итог работы сессий с карточек.
///
/// Та же логика, что у таймера автопилота (см. [`crate::pipeline::collect`]).
pub async fn collect_board(
    State(state): State<Arc<AppState>>,
    Path(board_id): Path<String>,
    Json(request): Json<CollectRequest>,
) -> Result<Json<Value>, ApiError> {
    let role = request.role.clone();
    let report = crate::pipeline::collect(&state, &board_id, role.as_deref()).await?;
    Ok(Json(report))
}

/// `POST /v1/goals/{id}/plan/sync` — обновить прогресс шагов плана по карточкам доски.
///
/// Шаг считается выполненным, когда его карточка в `merged`. Возвращает цель с прогрессом.
pub async fn sync_goal_plan(
    State(state): State<Arc<AppState>>,
    Path(goal_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let goals = state.goals.clone();
    let id = goal_id.clone();
    let goal = tokio::task::spawn_blocking(move || goals.get(&id))
        .await
        .map_err(|error| internal(format!("чтение цели упало: {error}")))?
        .map_err(goal_error)?
        .ok_or_else(|| ApiError::not_found("цель не найдена".to_owned()))?;

    for step in &goal.plan {
        let Some(card_id) = &step.card_id else {
            continue;
        };
        let store = state.kanban.clone();
        let id = card_id.clone();
        let card = tokio::task::spawn_blocking(move || store.get_card(&id))
            .await
            .map_err(|error| internal(format!("карточка упала: {error}")))?
            .map_err(kanban_error)?;
        let Some(card) = card else {
            continue;
        };
        if card.column == dsh_kanban::Column::Done && !step.done {
            let goals = state.goals.clone();
            let goal_id = goal_id.clone();
            let position = step.position;
            tokio::task::spawn_blocking(move || goals.complete_step(&goal_id, position))
                .await
                .map_err(|error| internal(format!("шаг плана упал: {error}")))?
                .map_err(goal_error)?;
        }
    }

    let goals = state.goals.clone();
    let id = goal_id.clone();
    let updated = tokio::task::spawn_blocking(move || goals.get(&id))
        .await
        .map_err(|error| internal(format!("чтение цели упало: {error}")))?
        .map_err(goal_error)?
        .ok_or_else(|| ApiError::not_found("цель не найдена".to_owned()))?;

    let mut steps = Vec::new();
    for step in &updated.plan {
        let column = match &step.card_id {
            Some(card_id) => {
                let store = state.kanban.clone();
                let id = card_id.clone();
                let card = tokio::task::spawn_blocking(move || store.get_card(&id))
                    .await
                    .map_err(|error| internal(format!("карточка упала: {error}")))?
                    .map_err(kanban_error)?;
                card.map(|card| card.column.as_str().to_owned())
            }
            None => None,
        };
        steps.push(json!({
            "position": step.position,
            "card_id": step.card_id,
            "column": column,
            "done": step.done,
        }));
    }
    let total = updated.plan.len();
    let done = updated.plan.iter().filter(|step| step.done).count();

    Ok(Json(json!({
        "goal": updated,
        "progress": {
            "total": total,
            "done": done,
            "percent": done.checked_mul(100).and_then(|value| value.checked_div(total)).unwrap_or(0),
            "steps": steps,
        }
    })))
}

/// Запрос управления автопилотом.
#[derive(Debug, Deserialize)]
pub struct AutopilotRequest {
    /// Включить/выключить цикл.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Интервал проходов, секунды (минимум 5).
    #[serde(default)]
    pub interval_secs: Option<u64>,
    /// Сделать один проход прямо сейчас.
    #[serde(default)]
    pub run_now: bool,
    /// Роль, за которую выдаём работу.
    #[serde(default)]
    pub role: Option<String>,
}

/// Запрос создания канала уведомлений.
#[derive(Debug, Deserialize)]
pub struct ChannelRequest {
    /// `webhook` или `log`.
    pub kind: String,
    /// Адрес для webhook.
    #[serde(default)]
    pub url: Option<String>,
}

/// `GET /v1/notifications/channels` — каналы уведомлений.
pub async fn list_notify_channels(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, ApiError> {
    let channels = state.notify.channels();
    Ok(Json(
        json!({ "count": channels.len(), "channels": channels }),
    ))
}

/// `POST /v1/notifications/channels` — добавить канал.
pub async fn create_notify_channel(
    State(state): State<Arc<AppState>>,
    Json(request): Json<ChannelRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let kind = match request.kind.as_str() {
        "webhook" => crate::notify::ChannelKind::Webhook,
        "log" => crate::notify::ChannelKind::Log,
        other => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_channel",
                format!("неизвестный вид канала: {other}"),
            ));
        }
    };
    if kind == crate::notify::ChannelKind::Webhook
        && request.url.as_deref().unwrap_or("").is_empty()
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_channel",
            "webhook требует url",
        ));
    }
    let channel = state.notify.add_channel(kind, request.url);
    Ok((StatusCode::CREATED, Json(json!({ "channel": channel }))))
}

/// `POST /v1/notifications/channels/{id}/test` — реальная проверка канала.
pub async fn test_notify_channel(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let channel = state
        .notify
        .channel(&id)
        .ok_or_else(|| ApiError::not_found(format!("канал `{id}` не найден")))?;
    let payload = json!({
        "kind": "test",
        "text": "проверка канала уведомлений DSH",
    });
    let delivery = state.notify.send(&channel, "test", &payload).await;
    Ok(Json(json!({ "delivery": delivery })))
}

/// `GET /v1/notifications/deliveries` — журнал доставок.
pub async fn list_notify_deliveries(
    State(state): State<Arc<AppState>>,
    Query(query): Query<MessagesQuery>,
) -> Result<Json<Value>, ApiError> {
    let limit = query.limit.unwrap_or(50).min(200);
    let deliveries = state.notify.deliveries(limit);
    Ok(Json(
        json!({ "count": deliveries.len(), "deliveries": deliveries }),
    ))
}

/// `GET /v1/budget` — суточный бюджет токенов: лимит и расход.
pub async fn budget_status(State(state): State<Arc<AppState>>) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({
        "limit_tokens": state.budget.limit(),
        "used_tokens": state.budget.used(),
        "exhausted": state.budget.exhausted(),
        "level": state.budget.level().as_str(),
        "thresholds": { "soft": 0.7, "warn": 0.9, "hard": 1.0 },
    })))
}

/// Запрос установки лимита бюджета.
#[derive(Debug, Deserialize)]
pub struct BudgetRequest {
    /// Суточный лимит токенов; 0 — без ограничения.
    pub limit_tokens: i64,
}

/// `POST /v1/budget` — задать суточный лимит токенов (0 — снять ограничение).
pub async fn set_budget(
    State(state): State<Arc<AppState>>,
    Json(request): Json<BudgetRequest>,
) -> Result<Json<Value>, ApiError> {
    state.budget.set_limit(request.limit_tokens);
    Ok(Json(json!({
        "limit_tokens": state.budget.limit(),
        "used_tokens": state.budget.used(),
        "exhausted": state.budget.exhausted(),
        "level": state.budget.level().as_str(),
    })))
}

/// `GET /v1/autopilot` — состояние цикла и последний отчёт.
pub async fn autopilot_status(State(state): State<Arc<AppState>>) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({
        "enabled": state.autopilot.enabled(),
        "interval_secs": state.autopilot.interval_secs(),
        "last_report": state.autopilot.last_report(),
    })))
}

/// `POST /v1/autopilot` — включить/выключить цикл автопилота или сделать проход.
pub async fn autopilot_control(
    State(state): State<Arc<AppState>>,
    Json(request): Json<AutopilotRequest>,
) -> Result<Json<Value>, ApiError> {
    if let Some(interval) = request.interval_secs {
        state.autopilot.set_interval_secs(interval);
    }
    if let Some(enabled) = request.enabled {
        state.autopilot.set_enabled(enabled);
    }
    let role = request.role.clone().unwrap_or_else(|| "worker".to_owned());
    let mut report = None;
    if request.run_now {
        let value = crate::pipeline::run_pass(&state, &role).await?;
        state.autopilot.record(now_ms(), value.clone());
        report = Some(value);
    }
    Ok(Json(json!({
        "enabled": state.autopilot.enabled(),
        "interval_secs": state.autopilot.interval_secs(),
        "report": report,
    })))
}

/// Запрос стоп-крана.
#[derive(Debug, Deserialize)]
pub struct StopGoalRequest {
    /// Причина остановки.
    #[serde(default)]
    pub reason: Option<String>,
}

/// `POST /v1/goals/{id}/stop` — стоп-кран: карточки цели блокируются, ходы отменяются.
pub async fn stop_goal(
    State(state): State<Arc<AppState>>,
    Path(goal_id): Path<String>,
    Json(request): Json<StopGoalRequest>,
) -> Result<Json<Value>, ApiError> {
    let reason = request
        .reason
        .clone()
        .unwrap_or_else(|| "остановлено человеком".to_owned());
    let goals = state.goals.clone();
    let id = goal_id.clone();
    let reason_for_goal = reason.clone();
    let goal = tokio::task::spawn_blocking(move || goals.pause(&id, &reason_for_goal))
        .await
        .map_err(|error| internal(format!("пауза цели упала: {error}")))?
        .map_err(goal_error)?;

    let mut blocked = Vec::new();
    let mut cancelled = Vec::new();
    for step in &goal.plan {
        let Some(card_id) = &step.card_id else {
            continue;
        };
        let store = state.kanban.clone();
        let id = card_id.clone();
        let card = tokio::task::spawn_blocking(move || store.get_card(&id))
            .await
            .map_err(|error| internal(format!("карточка упала: {error}")))?
            .map_err(kanban_error)?;
        let Some(card) = card else {
            continue;
        };
        if matches!(
            card.column,
            dsh_kanban::Column::Done | dsh_kanban::Column::Backlog | dsh_kanban::Column::Blocked
        ) {
            continue;
        }
        let owner = card.owner.clone();
        let store = state.kanban.clone();
        let id = card.id.clone();
        let reason = reason.clone();
        let moved = tokio::task::spawn_blocking(move || {
            store
                .move_card(&id, dsh_kanban::Column::Blocked, "stop-crank", None)
                .map(|card| (card, reason))
        })
        .await
        .map_err(|error| internal(format!("блокировка упала: {error}")))?;
        match moved {
            Ok((card, _)) => blocked.push(json!({ "card_id": card.id })),
            Err(error) => blocked.push(json!({ "card_id": card.id, "error": format!("{error}") })),
        }
        if let Some(owner) = owner
            && state.cancel_turn(&owner).await
        {
            cancelled.push(json!({ "session_id": owner }));
        }
    }

    Ok(Json(json!({
        "goal": goal,
        "blocked": blocked,
        "cancelled_sessions": cancelled,
    })))
}

/// `POST /v1/goals/{id}/resume` — снять стоп-кран: карточки цели возвращаются в очередь, цель снова идёт.
pub async fn resume_goal(
    State(state): State<Arc<AppState>>,
    Path(goal_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let goals = state.goals.clone();
    let id = goal_id.clone();
    let goal = tokio::task::spawn_blocking(move || goals.start(&id))
        .await
        .map_err(|error| internal(format!("старт цели упал: {error}")))?
        .map_err(goal_error)?;

    let mut released = Vec::new();
    for step in &goal.plan {
        let Some(card_id) = &step.card_id else {
            continue;
        };
        let store = state.kanban.clone();
        let id = card_id.clone();
        let card = tokio::task::spawn_blocking(move || store.get_card(&id))
            .await
            .map_err(|error| internal(format!("карточка упала: {error}")))?
            .map_err(kanban_error)?;
        let Some(card) = card else {
            continue;
        };
        if card.column != dsh_kanban::Column::Blocked {
            continue;
        }
        let store = state.kanban.clone();
        let id = card.id.clone();
        let moved = tokio::task::spawn_blocking(move || {
            store.move_card(&id, dsh_kanban::Column::Ready, "resume", None)
        })
        .await
        .map_err(|error| internal(format!("разблокировка упала: {error}")))?;
        match moved {
            Ok(card) => released.push(json!({ "card_id": card.id })),
            Err(error) => released.push(json!({ "card_id": card.id, "error": format!("{error}") })),
        }
    }

    Ok(Json(json!({ "goal": goal, "released": released })))
}

/// Запрос приоритета доставки.
#[derive(Debug, Deserialize)]
pub struct PriorityRequest {
    /// Сообщение.
    pub message_id: String,
    /// Приоритет: больше — раньше в очереди.
    pub priority: i64,
}

/// `POST /v1/inbox/{session}/priority` — поставить приоритет сообщению в очереди.
pub async fn inbox_set_priority(
    State(state): State<Arc<AppState>>,
    Path(session): Path<String>,
    Json(request): Json<PriorityRequest>,
) -> Result<Json<Value>, ApiError> {
    let store = state.channels.clone();
    let session_id = session.clone();
    tokio::task::spawn_blocking(move || {
        store.set_priority(&session_id, &request.message_id, request.priority)
    })
    .await
    .map_err(|error| internal(format!("приоритет упал: {error}")))?
    .map_err(channel_error)?;
    let (status, inbox) = inbox_after(&state, &session).await?;
    Ok(Json(
        json!({ "ok": true, "status": status, "items": inbox }),
    ))
}

/// Запрос перестановки в очереди.
#[derive(Debug, Deserialize)]
pub struct ReorderRequest {
    /// Сообщение, которое двигаем.
    pub message_id: String,
    /// Куда: 0 — в начало очереди.
    pub position: usize,
}

/// `POST /v1/inbox/{session}/reorder` — переставить сообщение в очереди получателя.
pub async fn inbox_reorder(
    State(state): State<Arc<AppState>>,
    Path(session): Path<String>,
    Json(request): Json<ReorderRequest>,
) -> Result<Json<Value>, ApiError> {
    let store = state.channels.clone();
    let session_id = session.clone();
    let order = tokio::task::spawn_blocking(move || {
        store.reorder(&session_id, &request.message_id, request.position)
    })
    .await
    .map_err(|error| internal(format!("перестановка упала: {error}")))?
    .map_err(channel_error)?;
    let (_, inbox) = inbox_after(&state, &session).await?;
    Ok(Json(json!({ "order": order, "items": inbox })))
}

/// Текущая очередь получателя (для ответов на изменение порядка).
async fn inbox_after(state: &Arc<AppState>, session: &str) -> Result<(usize, Value), ApiError> {
    let store = state.channels.clone();
    let session_id = session.to_owned();
    let items = tokio::task::spawn_blocking(move || store.inbox(&session_id))
        .await
        .map_err(|error| internal(format!("чтение входящих упало: {error}")))?
        .map_err(channel_error)?;
    let count = items.len();
    Ok((count, json!(items)))
}

/// Запрос: задать вопрос другой сессии.
#[derive(Debug, Deserialize)]
pub struct AskRequest {
    /// Воркспейс (для резолвинга имён).
    pub workspace_id: String,
    /// Кто спрашивает (имя или id сессии).
    pub from: String,
    /// Кого спрашивают (имя или id сессии).
    pub to: String,
    /// Текст вопроса.
    pub body: String,
    /// Сколько секунд ждать ответ (по умолчанию 300).
    #[serde(default)]
    pub timeout_secs: Option<u64>,
}

/// `POST /v1/questions` — задать вопрос другой сессии: вопрос с дедлайном и высоким приоритетом.
pub async fn ask_question(
    State(state): State<Arc<AppState>>,
    Json(request): Json<AskRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let from_name = request.from.trim_start_matches('@');
    let to_name = request.to.trim_start_matches('@');
    let sender = state
        .find_session_by_name(&request.workspace_id, from_name)
        .await
        .ok_or_else(|| ApiError::not_found(format!("сессия `{from_name}` не найдена")))?;
    let target = state
        .find_session_by_name(&request.workspace_id, to_name)
        .await
        .ok_or_else(|| ApiError::not_found(format!("сессия `{to_name}` не найдена")))?;
    if sender.id == target.id {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_question",
            "нельзя спросить самого себя",
        ));
    }

    let timeout_ms = (request.timeout_secs.unwrap_or(300) as i64) * 1000;
    let deadline = now_ms() + timeout_ms;
    let store = state.channels.clone();
    let workspace = request.workspace_id.clone();
    let from = sender.id.clone();
    let to = target.id.clone();
    let body = request.body.clone();
    let question = tokio::task::spawn_blocking(move || {
        let channel = store.direct_channel(&workspace, &from, &to)?;
        store.ask(&channel.id, &from, &to, &body, Some(deadline))
    })
    .await
    .map_err(|error| internal(format!("вопрос упал: {error}")))?
    .map_err(channel_error)?;

    Ok((
        StatusCode::CREATED,
        Json(json!({ "question": question, "to_session": target.id })),
    ))
}

/// Запрос ответа на вопрос.
#[derive(Debug, Deserialize)]
pub struct AnswerRequest {
    /// Кто отвечает (id сессии или имя).
    pub from: String,
    /// Текст ответа.
    pub body: String,
    /// Воркспейс — нужен, если `from` задан именем.
    #[serde(default)]
    pub workspace_id: Option<String>,
}

/// `POST /v1/questions/{id}/answer` — ответить на вопрос.
pub async fn answer_question(
    State(state): State<Arc<AppState>>,
    Path(question_id): Path<String>,
    Json(request): Json<AnswerRequest>,
) -> Result<Json<Value>, ApiError> {
    let from = if state.session_meta(&request.from).await.is_some() {
        request.from.clone()
    } else {
        let workspace = request.workspace_id.clone().ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_question",
                "для ответа по имени нужен workspace_id",
            )
        })?;
        state
            .find_session_by_name(&workspace, request.from.trim_start_matches('@'))
            .await
            .ok_or_else(|| ApiError::not_found("сессия-отправитель не найдена"))?
            .id
    };

    let store = state.channels.clone();
    let body = request.body.clone();
    let question = tokio::task::spawn_blocking(move || store.answer(&question_id, &from, &body))
        .await
        .map_err(|error| internal(format!("ответ упал: {error}")))?
        .map_err(channel_error)?;
    Ok(Json(json!({ "question": question })))
}

/// Параметры списка вопросов.
#[derive(Debug, Deserialize)]
pub struct QuestionsQuery {
    /// Сессия (id).
    pub session: String,
    /// Только открытые (по умолчанию true).
    #[serde(default)]
    pub open_only: Option<bool>,
}

/// `GET /v1/questions` — вопросы сессии.
pub async fn list_questions(
    State(state): State<Arc<AppState>>,
    Query(query): Query<QuestionsQuery>,
) -> Result<Json<Value>, ApiError> {
    let store = state.channels.clone();
    let session = query.session.clone();
    let open_only = query.open_only.unwrap_or(true);
    let questions = tokio::task::spawn_blocking(move || store.questions(&session, open_only))
        .await
        .map_err(|error| internal(format!("список вопросов упал: {error}")))?
        .map_err(channel_error)?;
    Ok(Json(
        json!({ "questions": questions, "count": questions.len() }),
    ))
}

/// Запрос создания команды.
#[derive(Debug, Deserialize)]
pub struct CreateTeamRequest {
    /// Воркспейс.
    pub workspace_id: String,
    /// Имя команды.
    pub name: String,
    /// Лид — сессия (по умолчанию ищется живая сессия роли `orchestrator`).
    #[serde(default)]
    pub lead_session_id: Option<String>,
    /// WIP-лимит доски команды (по умолчанию 3).
    #[serde(default)]
    pub wip_limit: Option<usize>,
}

/// `POST /v1/teams` — создать команду, её доску и (по умолчанию) подхватить лида-оркестратора.
pub async fn create_team(
    State(state): State<Arc<AppState>>,
    Json(request): Json<CreateTeamRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let lead = match request.lead_session_id.clone() {
        Some(id) => id,
        None => state
            .find_session_by_role(&request.workspace_id, "orchestrator")
            .await
            .map(|session| session.id)
            .ok_or_else(|| {
                ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "no_lead",
                    "нет живой сессии роли orchestrator: создай лида или передай lead_session_id",
                )
            })?,
    };
    if state.session_meta(&lead).await.is_none() {
        return Err(ApiError::not_found(format!(
            "сессия лида `{lead}` не найдена"
        )));
    }

    let wip_limit = request.wip_limit.unwrap_or(3);
    let kanban = state.kanban.clone();
    let name = request.name.clone();
    let workspace_id = request.workspace_id.clone();
    let board =
        tokio::task::spawn_blocking(move || kanban.create_board(&workspace_id, &name, wip_limit))
            .await
            .map_err(|error| internal(format!("доска команды упала: {error}")))?
            .map_err(kanban_error)?;

    let teams = state.teams.clone();
    let board_id = board.id.clone();
    let team = tokio::task::spawn_blocking(move || {
        teams.create(dsh_team::NewTeam {
            workspace_id: request.workspace_id,
            name: request.name,
            lead_session_id: lead,
            board_id,
            wip_limit,
        })
    })
    .await
    .map_err(|error| internal(format!("создание команды упало: {error}")))?
    .map_err(team_error)?;

    let kanban = state.kanban.clone();
    let board_for_link = board.id.clone();
    let team_id = team.id.clone();
    tokio::task::spawn_blocking(move || kanban.set_board_team(&board_for_link, &team_id))
        .await
        .map_err(|error| internal(format!("привязка доски упала: {error}")))?
        .map_err(kanban_error)?;

    Ok((
        StatusCode::CREATED,
        Json(json!({ "team": team, "board": board })),
    ))
}

/// Параметры списка команд.
#[derive(Debug, Deserialize)]
pub struct TeamsQuery {
    /// Воркспейс (опционально).
    #[serde(default)]
    pub workspace_id: Option<String>,
}

/// `GET /v1/teams` — команды.
pub async fn list_teams(
    State(state): State<Arc<AppState>>,
    Query(query): Query<TeamsQuery>,
) -> Result<Json<Value>, ApiError> {
    let teams = state.teams.clone();
    let workspace = query.workspace_id.clone();
    let list = tokio::task::spawn_blocking(move || teams.list(workspace.as_deref()))
        .await
        .map_err(|error| internal(format!("список команд упал: {error}")))?
        .map_err(team_error)?;
    Ok(Json(json!({ "teams": list, "count": list.len() })))
}

/// `GET /v1/teams/{id}` — команда.
pub async fn get_team(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let teams = state.teams.clone();
    let team_id = id.clone();
    let team = tokio::task::spawn_blocking(move || teams.get(&team_id))
        .await
        .map_err(|error| internal(format!("чтение команды упало: {error}")))?
        .map_err(team_error)?
        .ok_or_else(|| ApiError::not_found(format!("команда `{id}` не найдена")))?;
    Ok(Json(json!({ "team": team })))
}

/// Запрос добавления участника.
#[derive(Debug, Deserialize)]
pub struct AddMemberRequest {
    /// Сессия участника.
    pub session_id: String,
    /// Роль в команде.
    #[serde(default)]
    pub role: Option<String>,
    /// Сколько карточек может вести одновременно.
    #[serde(default)]
    pub capacity: Option<u32>,
}

/// `POST /v1/teams/{id}/members` — добавить участника.
pub async fn add_team_member(
    State(state): State<Arc<AppState>>,
    Path(team_id): Path<String>,
    Json(request): Json<AddMemberRequest>,
) -> Result<Json<Value>, ApiError> {
    let teams = state.teams.clone();
    let role = request.role.clone().unwrap_or_else(|| "worker".to_owned());
    let capacity = request.capacity.unwrap_or(0);
    let team = tokio::task::spawn_blocking(move || {
        teams.add_member(&team_id, &request.session_id, &role, capacity)
    })
    .await
    .map_err(|error| internal(format!("участник упал: {error}")))?
    .map_err(team_error)?;
    Ok(Json(json!({ "team": team })))
}

/// Запрос создания заявки.
#[derive(Debug, Deserialize)]
pub struct SubmitRequest {
    /// Кто просит.
    pub from: String,
    /// Заголовок.
    pub title: String,
    /// Описание.
    #[serde(default)]
    pub body: String,
    /// Ссылки.
    #[serde(default)]
    pub refs: Vec<String>,
    /// Сколько часов даётся на рассмотрение (по умолчанию 24).
    #[serde(default)]
    pub sla_hours: Option<u64>,
}

/// `POST /v1/teams/{id}/requests` — заявка на работу команде.
pub async fn submit_team_request(
    State(state): State<Arc<AppState>>,
    Path(team_id): Path<String>,
    Json(request): Json<SubmitRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let teams = state.teams.clone();
    let sla_ms = Some((request.sla_hours.unwrap_or(24) as i64) * 3600 * 1000);
    let submitted = tokio::task::spawn_blocking(move || {
        teams.submit_request(
            &team_id,
            &request.from,
            &request.title,
            &request.body,
            &request.refs,
            sla_ms,
        )
    })
    .await
    .map_err(|error| internal(format!("заявка упала: {error}")))?
    .map_err(team_error)?;
    Ok((StatusCode::CREATED, Json(json!({ "request": submitted }))))
}

/// Параметры заявок команды.
#[derive(Debug, Deserialize)]
pub struct TeamRequestsQuery {
    /// Показывать только открытые (по умолчанию true).
    #[serde(default)]
    pub open_only: Option<bool>,
}

/// `GET /v1/teams/{id}/requests` — заявки команды.
pub async fn list_team_requests(
    State(state): State<Arc<AppState>>,
    Path(team_id): Path<String>,
    Query(query): Query<TeamRequestsQuery>,
) -> Result<Json<Value>, ApiError> {
    let teams = state.teams.clone();
    let open_only = query.open_only.unwrap_or(true);
    let requests = tokio::task::spawn_blocking(move || teams.requests(&team_id, open_only))
        .await
        .map_err(|error| internal(format!("список заявок упал: {error}")))?
        .map_err(team_error)?;
    Ok(Json(
        json!({ "requests": requests, "count": requests.len() }),
    ))
}

/// Запрос решения по заявке.
#[derive(Debug, Deserialize)]
pub struct DecideRequest {
    /// Решение: accept | clarify | reject.
    pub action: String,
    /// Критерии приёмки (для accept).
    #[serde(default)]
    pub acceptance: Vec<String>,
    /// Роль исполнителя (для accept).
    #[serde(default)]
    pub role: Option<String>,
    /// Причина/вопрос (для clarify/reject).
    #[serde(default)]
    pub reason: Option<String>,
}

/// `POST /v1/teams/{id}/requests/{rid}/decide` — решение лида по заявке.
pub async fn decide_team_request(
    State(state): State<Arc<AppState>>,
    Path((team_id, request_id)): Path<(String, String)>,
    Json(request): Json<DecideRequest>,
) -> Result<Json<Value>, ApiError> {
    let decision = match request.action.as_str() {
        "accept" => dsh_team::Decision::Accept {
            acceptance: request.acceptance.clone(),
            role: request.role.clone(),
        },
        "clarify" => dsh_team::Decision::Clarify {
            reason: request
                .reason
                .clone()
                .unwrap_or_else(|| "нужно уточнение".to_owned()),
        },
        "reject" => dsh_team::Decision::Reject {
            reason: request
                .reason
                .clone()
                .unwrap_or_else(|| "отклонено".to_owned()),
        },
        other => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_decision",
                format!("действие `{other}`: ожидалось accept | clarify | reject"),
            ));
        }
    };

    let teams = state.teams.clone();
    let kanban = state.kanban.clone();
    let team_for_check = team_id.clone();
    let decided = tokio::task::spawn_blocking(move || teams.decide(&kanban, &request_id, decision))
        .await
        .map_err(|error| internal(format!("решение упало: {error}")))?
        .map_err(team_error)?;
    if decided.team_id != team_for_check {
        return Err(ApiError::not_found("заявка принадлежит другой команде"));
    }
    Ok(Json(json!({ "request": decided })))
}

/// `GET /v1/teams/{id}/status` — картина команды: доска, заявки, лид.
pub async fn team_status(
    State(state): State<Arc<AppState>>,
    Path(team_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let teams = state.teams.clone();
    let id = team_id.clone();
    let team = tokio::task::spawn_blocking(move || teams.get(&id))
        .await
        .map_err(|error| internal(format!("чтение команды упало: {error}")))?
        .map_err(team_error)?
        .ok_or_else(|| ApiError::not_found(format!("команда `{team_id}` не найдена")))?;

    let kanban = state.kanban.clone();
    let board_id = team.board_id.clone();
    let cards = tokio::task::spawn_blocking(move || kanban.list_cards(&board_id, None))
        .await
        .map_err(|error| internal(format!("карточки упали: {error}")))?
        .map_err(kanban_error)?;
    let mut columns = serde_json::Map::new();
    for column in [
        "backlog",
        "ready",
        "in-progress",
        "in-review",
        "testing",
        "ready-to-merge",
        "merged",
        "blocked",
    ] {
        let count = cards
            .iter()
            .filter(|card| card.column.as_str() == column)
            .count();
        columns.insert(column.to_owned(), json!(count));
    }

    let teams = state.teams.clone();
    let id = team_id.clone();
    let open_requests = tokio::task::spawn_blocking(move || teams.requests(&id, true))
        .await
        .map_err(|error| internal(format!("заявки упали: {error}")))?
        .map_err(team_error)?;

    Ok(Json(json!({
        "team": team,
        "columns": columns,
        "cards_total": cards.len(),
        "open_requests": open_requests.len(),
        "requests": open_requests,
    })))
}

/// Ошибки команд → HTTP.
pub(crate) fn team_error(error: dsh_team::TeamError) -> ApiError {
    match error {
        dsh_team::TeamError::NotFound(detail) => ApiError::not_found(detail),
        dsh_team::TeamError::Rule(detail) => {
            ApiError::new(StatusCode::BAD_REQUEST, "team_rule", detail)
        }
        other => internal(other),
    }
}

/// Запрос внешнего блокера.
#[derive(Debug, Deserialize)]
pub struct BlockerRequest {
    /// Карточка-блокер (на другой доске команды).
    pub blocker_card_id: String,
    /// Доска блокера.
    pub blocker_board_id: String,
    /// Кому сообщить о снятии блокера (сессия/канал); необязательно.
    #[serde(default)]
    pub notify_session_id: Option<String>,
}

/// `POST /v1/cards/{id}/blockers` — поставить карточку в ожидание чужой карточки (другая команда).
///
/// Карточка уходит в `blocked`, исполнитель берёт другую работу. Когда блокер влит, карточка
/// автоматически вернётся в `ready` (событие `card.unblocked`), а ожидающая сторона получит сообщение.
pub async fn add_card_blocker(
    State(state): State<Arc<AppState>>,
    Path(card_id): Path<String>,
    Json(request): Json<BlockerRequest>,
) -> Result<Json<Value>, ApiError> {
    let card = {
        let store = state.kanban.clone();
        let id = card_id.clone();
        let blocker = request.blocker_card_id.clone();
        let board = request.blocker_board_id.clone();
        tokio::task::spawn_blocking(move || store.add_blocker(&id, &blocker, &board))
            .await
            .map_err(|error| internal(format!("блокер упал: {error}")))?
            .map_err(kanban_error)?
    };

    // Сообщаем ожидающей стороне, что карточка встала в ожидание: у неё есть «якорь» в канале.
    if let Some(session_id) = request.notify_session_id.clone() {
        let store = state.channels.clone();
        let from = "dispatcher".to_owned();
        let body = format!(
            "Карточка {} ждёт {} из команды-владельца доски {}",
            card.title, request.blocker_card_id, request.blocker_board_id
        );
        let workspace = state
            .session_meta(&session_id)
            .await
            .and_then(|meta| meta.workspace_id);
        if let Some(workspace) = workspace {
            let to = session_id.clone();
            tokio::task::spawn_blocking(move || {
                let channel = store.direct_channel(&workspace, &from, &to)?;
                store.post_typed_message(
                    &channel.id,
                    &from,
                    &body,
                    &[],
                    dsh_channel::MessageKind::Message,
                    json!({ "blocker": request.blocker_card_id }).to_owned(),
                )
            })
            .await
            .map_err(|error| internal(format!("уведомление упало: {error}")))?
            .map_err(channel_error)?;
        }
    }

    Ok(Json(json!({ "card": card })))
}

/// `GET /v1/cards/{id}/blockers` — блокеры карточки.
pub async fn list_card_blockers(
    State(state): State<Arc<AppState>>,
    Path(card_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let store = state.kanban.clone();
    let blockers = tokio::task::spawn_blocking(move || store.blockers(&card_id))
        .await
        .map_err(|error| internal(format!("блокеры упали: {error}")))?
        .map_err(kanban_error)?;
    Ok(Json(
        json!({ "blockers": blockers, "count": blockers.len() }),
    ))
}

/// `POST /v1/cards/{id}/release` — снять блокеры, закрытые этой карточкой (если merge сделан в обход).
pub async fn release_card_blockers(
    State(state): State<Arc<AppState>>,
    Path(card_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let store = state.kanban.clone();
    let released = tokio::task::spawn_blocking(move || store.release_blocked_by(&card_id))
        .await
        .map_err(|error| internal(format!("освобождение упало: {error}")))?
        .map_err(kanban_error)?;

    // Оповещаем владельцев освободившихся карточек.
    for card in &released {
        if let Some(owner) = card.owner.clone() {
            let store = state.channels.clone();
            let workspace = state
                .session_meta(&owner)
                .await
                .and_then(|meta| meta.workspace_id);
            if let Some(workspace) = workspace {
                let body = format!("Блокер снят, карточка «{}» снова в очереди", card.title);
                let to = owner.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let channel = store.direct_channel(&workspace, "dispatcher", &to)?;
                    store.post_typed_message(
                        &channel.id,
                        "dispatcher",
                        &body,
                        &[],
                        dsh_channel::MessageKind::Message,
                        json!({ "unblocked": true }).to_owned(),
                    )
                })
                .await;
            }
        }
    }

    Ok(Json(json!({ "released": released })))
}

/// `GET /v1/overview` — снимок: сессии по воркспейсам, их состояния, доски, инциденты.
pub async fn overview(State(state): State<Arc<AppState>>) -> Result<Json<Value>, ApiError> {
    let snapshot = crate::overview::snapshot(&state).await?;
    Ok(Json(snapshot))
}

/// `GET /v1/overview/events` — SSE-поток снимка (обновление раз в 2 секунды).
pub async fn overview_events(
    State(state): State<Arc<AppState>>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let stream = async_stream::stream! {
        loop {
            match crate::overview::snapshot(&state).await {
                Ok(snapshot) => {
                    let data = serde_json::to_string(&snapshot).unwrap_or_default();
                    let seq = snapshot
                        .get("time_ms")
                        .and_then(Value::as_i64)
                        .unwrap_or_default()
                        .to_string();
                    yield Ok(Event::default().id(seq).event("overview").data(data));
                }
                Err(error) => {
                    yield Ok(Event::default()
                        .event("error")
                        .data(json!({ "detail": format!("{error:?}") }).to_string()));
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    };
    Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))))
}

/// `GET /live` — мобильная страница «кто работает сейчас».
pub async fn live_page(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    let mut response = axum::response::Html(crate::live_ui::LIVE_PAGE).into_response();
    if crate::auth::is_loopback_host(&headers) {
        let cookie = format!(
            "dsh_token={}; Path=/; HttpOnly; SameSite=Strict; Max-Age=604800",
            state.token
        );
        if let Ok(value) = axum::http::HeaderValue::from_str(&cookie) {
            response
                .headers_mut()
                .append(axum::http::header::SET_COOKIE, value);
        }
    }
    response
}

/// Запрос открытия встречи.
#[derive(Debug, Deserialize)]
pub struct OpenMeetingRequest {
    /// Вид: daily | review | planning | retro.
    #[serde(default)]
    pub kind: Option<String>,
    /// Повестка.
    #[serde(default)]
    pub agenda: Vec<String>,
    /// Участники (сессии).
    #[serde(default)]
    pub participants: Vec<String>,
}

/// `POST /v1/teams/{id}/meetings` — открыть встречу команды.
pub async fn open_meeting(
    State(state): State<Arc<AppState>>,
    Path(team_id): Path<String>,
    Json(request): Json<OpenMeetingRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let teams = state.teams.clone();
    let kind = dsh_team::MeetingKind::parse(request.kind.as_deref().unwrap_or("daily"));
    let agenda = request.agenda.clone();
    let participants = request.participants.clone();
    let meeting = tokio::task::spawn_blocking(move || {
        teams.open_meeting(&team_id, kind, &agenda, &participants)
    })
    .await
    .map_err(|error| internal(format!("встреча упала: {error}")))?
    .map_err(team_error)?;
    Ok((StatusCode::CREATED, Json(json!({ "meeting": meeting }))))
}

/// `GET /v1/teams/{id}/meetings` — встречи команды.
pub async fn list_meetings(
    State(state): State<Arc<AppState>>,
    Path(team_id): Path<String>,
    Query(query): Query<TeamRequestsQuery>,
) -> Result<Json<Value>, ApiError> {
    let teams = state.teams.clone();
    let open_only = query.open_only.unwrap_or(false);
    let meetings = tokio::task::spawn_blocking(move || teams.meetings(&team_id, open_only))
        .await
        .map_err(|error| internal(format!("список встреч упал: {error}")))?
        .map_err(team_error)?;
    Ok(Json(
        json!({ "meetings": meetings, "count": meetings.len() }),
    ))
}

/// Запрос закрытия встречи.
#[derive(Debug, Deserialize)]
pub struct CloseMeetingRequest {
    /// Решения.
    #[serde(default)]
    pub decisions: Vec<DecisionRequest>,
    /// Минутки.
    #[serde(default)]
    pub minutes: String,
    /// Причина, если решений нет.
    #[serde(default)]
    pub no_decisions_reason: Option<String>,
}

/// Решение в запросе.
#[derive(Debug, Deserialize)]
pub struct DecisionRequest {
    /// Вид: decision | blocker_resolution | goal_change | card_create.
    #[serde(default)]
    pub kind: Option<String>,
    /// Текст.
    pub text: String,
    /// Ссылка (карточка, цель).
    #[serde(default)]
    pub reference: Option<String>,
}

/// `POST /v1/meetings/{id}/close` — закрыть встречу с решениями.
///
/// Решение вида `card_create` создаёт карточку на доске команды — решения встречи не теряются.
pub async fn close_meeting(
    State(state): State<Arc<AppState>>,
    Path(meeting_id): Path<String>,
    Json(request): Json<CloseMeetingRequest>,
) -> Result<Json<Value>, ApiError> {
    let teams = state.teams.clone();
    let id = meeting_id.clone();
    let meeting = tokio::task::spawn_blocking(move || teams.get_meeting(&id))
        .await
        .map_err(|error| internal(format!("встреча упала: {error}")))?
        .map_err(team_error)?
        .ok_or_else(|| ApiError::not_found(format!("встреча `{meeting_id}` не найдена")))?;

    let mut decisions: Vec<dsh_team::MeetingDecision> = request
        .decisions
        .iter()
        .map(|decision| dsh_team::MeetingDecision {
            kind: decision
                .kind
                .clone()
                .unwrap_or_else(|| "decision".to_owned()),
            text: decision.text.clone(),
            reference: decision.reference.clone(),
        })
        .collect();

    // Решения «создать карточку» материализуются до закрытия встречи.
    let board_id = {
        let teams = state.teams.clone();
        let team_id = meeting.team_id.clone();
        let team = tokio::task::spawn_blocking(move || teams.get(&team_id))
            .await
            .map_err(|error| internal(format!("команда упала: {error}")))?
            .map_err(team_error)?
            .ok_or_else(|| ApiError::not_found("команда встречи не найдена"))?;
        team.board_id
    };
    for decision in &mut decisions {
        if decision.kind != "card_create" {
            continue;
        }
        let kanban = state.kanban.clone();
        let board_id = board_id.clone();
        let title = decision.text.clone();
        let card = tokio::task::spawn_blocking(move || {
            kanban.create_card(dsh_kanban::NewCard {
                board_id,
                title,
                description: "Создано решением встречи".to_owned(),
                role: None,
                priority: 0,
                acceptance: vec!["сделано и проверено".to_owned()],
                depends: Vec::new(),
                session_id: None,
                branch: None,
            })
        })
        .await
        .map_err(|error| internal(format!("карточка встречи упала: {error}")))?
        .map_err(kanban_error)?;
        decision.reference = Some(card.id);
    }

    let teams = state.teams.clone();
    let minutes = request.minutes.clone();
    let reason = request.no_decisions_reason.clone();
    let closed = tokio::task::spawn_blocking(move || {
        teams.close_meeting(&meeting_id, &decisions, &minutes, reason.as_deref())
    })
    .await
    .map_err(|error| internal(format!("закрытие встречи упало: {error}")))?
    .map_err(team_error)?;
    Ok(Json(json!({ "meeting": closed })))
}

/// `POST /v1/teams/{id}/report` — отчёт команды наверх: доска, заявки, блокеры, встречи.
///
/// Детерминированная часть собирается из данных (без модели): карточки по колонкам, открытые
/// и просроченные заявки, заблокированные карточки, последняя встреча. Модель может дополнить
/// текст, но факты не выдумываются.
pub async fn team_report(
    State(state): State<Arc<AppState>>,
    Path(team_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let id = team_id.clone();
    let teams = state.teams.clone();
    let team = tokio::task::spawn_blocking(move || teams.get(&id))
        .await
        .map_err(|error| internal(format!("команда упала: {error}")))?
        .map_err(team_error)?
        .ok_or_else(|| ApiError::not_found(format!("команда `{team_id}` не найдена")))?;

    let kanban = state.kanban.clone();
    let board_id = team.board_id.clone();
    let cards = tokio::task::spawn_blocking(move || kanban.list_cards(&board_id, None))
        .await
        .map_err(|error| internal(format!("карточки упали: {error}")))?
        .map_err(kanban_error)?;

    let mut columns = serde_json::Map::new();
    for column in [
        "backlog",
        "ready",
        "in-progress",
        "in-review",
        "testing",
        "ready-to-merge",
        "merged",
        "blocked",
    ] {
        let count = cards
            .iter()
            .filter(|card| card.column.as_str() == column)
            .count();
        columns.insert(column.to_owned(), json!(count));
    }

    let blocked: Vec<Value> = cards
        .iter()
        .filter(|card| card.column.as_str() == "blocked")
        .map(|card| {
            json!({
                "id": card.id,
                "title": card.title,
                "reason": card.blocked_reason,
            })
        })
        .collect();

    let teams = state.teams.clone();
    let id = team_id.clone();
    let open_requests = tokio::task::spawn_blocking(move || teams.requests(&id, true))
        .await
        .map_err(|error| internal(format!("заявки упали: {error}")))?
        .map_err(team_error)?;
    let teams = state.teams.clone();
    let id = team_id.clone();
    let open_meetings = tokio::task::spawn_blocking(move || teams.meetings(&id, true))
        .await
        .map_err(|error| internal(format!("встречи упали: {error}")))?
        .map_err(team_error)?;

    let summary = format!(
        "{}: в работе {}, на ревью {}, влито {}, заблокировано {}, открытых заявок {}, встреч идёт {}",
        team.name,
        columns
            .get("in-progress")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        columns
            .get("in-review")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        columns.get("merged").and_then(Value::as_u64).unwrap_or(0),
        blocked.len(),
        open_requests.len(),
        open_meetings.len()
    );

    Ok(Json(json!({
        "team": team,
        "summary": summary,
        "columns": columns,
        "cards_total": cards.len(),
        "blocked": blocked,
        "open_requests": open_requests,
        "open_meetings": open_meetings,
    })))
}

/// Запрос создания периода.
#[derive(Debug, Deserialize)]
pub struct CreatePeriodRequest {
    /// Название.
    pub name: String,
    /// Цель периода.
    #[serde(default)]
    pub goal_id: Option<String>,
    /// Сколько дней длится период (по умолчанию 14).
    #[serde(default)]
    pub days: Option<u64>,
}

/// `POST /v1/teams/{id}/periods` — создать период (спринт) команды.
pub async fn create_period(
    State(state): State<Arc<AppState>>,
    Path(team_id): Path<String>,
    Json(request): Json<CreatePeriodRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let now = now_ms();
    let end = now + (request.days.unwrap_or(14) as i64) * 24 * 3600 * 1000;
    let teams = state.teams.clone();
    let goal = request.goal_id.clone();
    let period = tokio::task::spawn_blocking(move || {
        teams.create_period(&team_id, goal.as_deref(), &request.name, now, end)
    })
    .await
    .map_err(|error| internal(format!("период упал: {error}")))?
    .map_err(team_error)?;
    Ok((StatusCode::CREATED, Json(json!({ "period": period }))))
}

/// `GET /v1/teams/{id}/periods` — периоды команды.
pub async fn list_periods(
    State(state): State<Arc<AppState>>,
    Path(team_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let teams = state.teams.clone();
    let periods = tokio::task::spawn_blocking(move || teams.periods(&team_id))
        .await
        .map_err(|error| internal(format!("периоды упали: {error}")))?
        .map_err(team_error)?;
    Ok(Json(json!({ "periods": periods, "count": periods.len() })))
}

/// `GET /v1/periods/{id}` — период.
pub async fn get_period(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let teams = state.teams.clone();
    let look_id = id.clone();
    let period = tokio::task::spawn_blocking(move || teams.get_period(&look_id))
        .await
        .map_err(|error| internal(format!("период упал: {error}")))?
        .map_err(team_error)?
        .ok_or_else(|| ApiError::not_found(format!("период `{id}` не найден")))?;
    Ok(Json(json!({ "period": period })))
}

/// Запрос отбора карточек в период.
#[derive(Debug, Deserialize)]
pub struct PlanPeriodRequest {
    /// Карточки бэклога, которые берём в период.
    pub cards: Vec<String>,
}

/// `POST /v1/periods/{id}/plan` — отобрать карточки бэклога в период (они переходят в `ready`).
pub async fn plan_period(
    State(state): State<Arc<AppState>>,
    Path(period_id): Path<String>,
    Json(request): Json<PlanPeriodRequest>,
) -> Result<Json<Value>, ApiError> {
    let teams = state.teams.clone();
    let kanban = state.kanban.clone();
    let cards = request.cards.clone();
    let period =
        tokio::task::spawn_blocking(move || teams.plan_period(&kanban, &period_id, &cards))
            .await
            .map_err(|error| internal(format!("план периода упал: {error}")))?
            .map_err(team_error)?;
    Ok(Json(json!({ "period": period })))
}

/// `POST /v1/periods/{id}/close` — закрыть период: план/факт, что переносится.
pub async fn close_period(
    State(state): State<Arc<AppState>>,
    Path(period_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let teams = state.teams.clone();
    let kanban = state.kanban.clone();
    let report = tokio::task::spawn_blocking(move || teams.close_period(&kanban, &period_id))
        .await
        .map_err(|error| internal(format!("закрытие периода упало: {error}")))?
        .map_err(team_error)?;
    Ok(Json(json!(report)))
}

/// `GET /v1/teams/{id}/rollup` — сводка команды вместе с дочерними командами по дереву воркспейсов.
///
/// Иерархия берётся из дерева (ADR-0015): команда живёт в воркспейсе, дочерние команды — в дочерних
/// воркспейсах. Так «направление» складывается из команд, не требуя второй иерархии.
pub async fn team_rollup(
    State(state): State<Arc<AppState>>,
    Path(team_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let teams = state.teams.clone();
    let id = team_id.clone();
    let team = tokio::task::spawn_blocking(move || teams.get(&id))
        .await
        .map_err(|error| internal(format!("команда упала: {error}")))?
        .map_err(team_error)?
        .ok_or_else(|| ApiError::not_found(format!("команда `{team_id}` не найдена")))?;

    let workspaces = state.workspaces.list().await.map_err(workspace_error)?;
    let children_workspaces: Vec<String> = workspaces
        .iter()
        .filter(|workspace| workspace.parent_id.as_deref() == Some(team.workspace_id.as_str()))
        .map(|workspace| workspace.id.clone())
        .collect();

    let all_teams = state.teams.clone();
    let teams_all = tokio::task::spawn_blocking(move || all_teams.list(None))
        .await
        .map_err(|error| internal(format!("команды упали: {error}")))?
        .map_err(team_error)?;
    let child_teams: Vec<dsh_team::Team> = teams_all
        .into_iter()
        .filter(|candidate| children_workspaces.contains(&candidate.workspace_id))
        .collect();

    let mut entries = Vec::new();
    for child in &child_teams {
        let kanban = state.kanban.clone();
        let board_id = child.board_id.clone();
        let cards = tokio::task::spawn_blocking(move || kanban.list_cards(&board_id, None))
            .await
            .map_err(|error| internal(format!("карточки упали: {error}")))?
            .map_err(kanban_error)?;
        let in_progress = cards
            .iter()
            .filter(|card| card.column.as_str() == "in-progress")
            .count();
        let blocked = cards
            .iter()
            .filter(|card| card.column.as_str() == "blocked")
            .count();
        let merged = cards
            .iter()
            .filter(|card| card.column.as_str() == "merged")
            .count();
        entries.push(json!({
            "team_id": child.id,
            "team": child.name,
            "workspace_id": child.workspace_id,
            "in_progress": in_progress,
            "blocked": blocked,
            "merged": merged,
            "cards_total": cards.len(),
        }));
    }

    Ok(Json(json!({
        "team": team,
        "children": entries,
        "children_total": entries.len(),
        "in_progress_total": entries.iter().filter_map(|entry| entry["in_progress"].as_u64()).sum::<u64>(),
        "blocked_total": entries.iter().filter_map(|entry| entry["blocked"].as_u64()).sum::<u64>(),
    })))
}

/// `POST /v1/teams/{id}/report/up` — отправить отчёт родительской команде (вверх по дереву).
///
/// Отчёт собирается по фактам (как `/report`) и уходит сообщением `report` лиду родительской команды.
/// Если родителя нет — отчёт возвращается без доставки и это не ошибка: верхняя команда есть не всегда.
pub async fn team_report_up(
    State(state): State<Arc<AppState>>,
    Path(team_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let teams = state.teams.clone();
    let id = team_id.clone();
    let team = tokio::task::spawn_blocking(move || teams.get(&id))
        .await
        .map_err(|error| internal(format!("команда упала: {error}")))?
        .map_err(team_error)?
        .ok_or_else(|| ApiError::not_found(format!("команда `{team_id}` не найдена")))?;

    let workspaces = state.workspaces.list().await.map_err(workspace_error)?;
    let parent_workspace = workspaces
        .iter()
        .find(|workspace| Some(workspace.id.as_str()) == Some(team.workspace_id.as_str()))
        .and_then(|workspace| workspace.parent_id.clone());

    let summary = format!(
        "Отчёт команды «{}»: карточек {}, идёт периодов {}, открытых встреч {}",
        team.name,
        state
            .kanban
            .list_cards(&team.board_id, None)
            .map(|cards| cards.len())
            .unwrap_or(0),
        state
            .teams
            .periods(&team.id)
            .map(|list| list.len())
            .unwrap_or(0),
        state
            .teams
            .meetings(&team.id, true)
            .map(|list| list.len())
            .unwrap_or(0)
    );

    let Some(parent_workspace) = parent_workspace else {
        return Ok(Json(json!({
            "delivered": false,
            "summary": summary,
            "reason": "у команды нет родительского воркспейса",
        })));
    };

    let parent_team = {
        let teams = state.teams.clone();
        let workspace = parent_workspace.clone();
        tokio::task::spawn_blocking(move || teams.by_workspace(&workspace))
            .await
            .map_err(|error| internal(format!("родительская команда упала: {error}")))?
            .map_err(team_error)?
    };
    let Some(parent_team) = parent_team else {
        return Ok(Json(json!({
            "delivered": false,
            "summary": summary,
            "reason": "в родительском воркспейсе нет команды",
        })));
    };

    let store = state.channels.clone();
    let workspace = parent_team.workspace_id.clone();
    let to = parent_team.lead_session_id.clone();
    let body = summary.clone();
    let payload = json!({ "report_from_team": team.id, "team": team.name }).to_owned();
    let message = tokio::task::spawn_blocking(move || {
        let channel = store.direct_channel(&workspace, "dispatcher", &to)?;
        store.post_typed_message(
            &channel.id,
            "dispatcher",
            &body,
            &[],
            dsh_channel::MessageKind::Report,
            payload,
        )
    })
    .await
    .map_err(|error| internal(format!("доставка отчёта упала: {error}")))?
    .map_err(channel_error)?;

    Ok(Json(json!({
        "delivered": true,
        "summary": summary,
        "to_team": parent_team.id,
        "to_session": parent_team.lead_session_id,
        "message_id": message.id,
    })))
}

/// `GET /app` — веб-клиент (страница).
///
/// С localhost ставит HttpOnly-cookie с токеном (как `/board` и `/live`): клиент открывается сразу,
/// без ввода токена. С других адресов cookie не выдаётся — там токен вводится руками.
pub async fn web_app(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let mut response = axum::response::Html(crate::web_ui::index_html()).into_response();
    if crate::auth::is_loopback_host(&headers) {
        let cookie = format!(
            "dsh_token={}; Path=/; HttpOnly; SameSite=Strict; Max-Age=604800",
            state.token
        );
        if let Ok(value) = axum::http::HeaderValue::from_str(&cookie) {
            response
                .headers_mut()
                .append(axum::http::header::SET_COOKIE, value);
        }
    }
    // Клиент — часть бинаря: после обновления демона браузер не должен показывать старый JS.
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    response
}

/// `GET /` — тот же клиент (чтобы не требовать помнить путь).
pub async fn web_app_root() -> axum::response::Redirect {
    axum::response::Redirect::temporary("/app")
}

/// `GET /app/app.js` — скрипт клиента.
pub async fn web_app_js() -> impl IntoResponse {
    (
        [
            (
                axum::http::header::CONTENT_TYPE,
                "text/javascript; charset=utf-8",
            ),
            (axum::http::header::CACHE_CONTROL, "no-store"),
        ],
        crate::web_ui::APP_JS,
    )
}

/// `GET /app/styles.css` — стили клиента.
pub async fn web_app_css() -> impl IntoResponse {
    (
        [
            (axum::http::header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (axum::http::header::CACHE_CONTROL, "no-store"),
        ],
        crate::web_ui::STYLES_CSS,
    )
}

/// Параметры списка файлов.
#[derive(Debug, Deserialize)]
pub struct FilesQuery {
    /// Воркспейс, чей корень показываем.
    pub workspace_id: String,
    /// Относительный путь внутри воркспейса (по умолчанию корень).
    #[serde(default)]
    pub path: Option<String>,
}

/// `GET /v1/files` — содержимое каталога воркспейса (для дерева файлов в клиенте).
///
/// Только внутри корня воркспейса: `..` и абсолютные пути отклоняются. Симлинки не раскрываются.
pub async fn list_files(
    State(state): State<Arc<AppState>>,
    Query(query): Query<FilesQuery>,
) -> Result<Json<Value>, ApiError> {
    let workspace = state
        .workspaces
        .get(&query.workspace_id)
        .await
        .map_err(workspace_error)?
        .ok_or_else(|| {
            ApiError::not_found(format!("воркспейс `{}` не найден", query.workspace_id))
        })?;

    let root = std::fs::canonicalize(&workspace.path).map_err(|error| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_workspace",
            format!("корень воркспейса недоступен: {error}"),
        )
    })?;
    let relative = query.path.clone().unwrap_or_default();
    let requested = root.join(&relative);
    let canonical = std::fs::canonicalize(&requested).map_err(|error| {
        ApiError::new(
            StatusCode::NOT_FOUND,
            "not_found",
            format!("`{relative}`: {error}"),
        )
    })?;
    if !canonical.starts_with(&root) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "outside_workspace",
            "путь вне корня воркспейса",
        ));
    }

    let mut entries = Vec::new();
    let mut read = tokio::fs::read_dir(&canonical)
        .await
        .map_err(|error| internal(format!("каталог не читается: {error}")))?;
    while let Ok(Some(entry)) = read.next_entry().await {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name == "node_modules" || name == "target" {
            continue;
        }
        let metadata = match entry.metadata().await {
            Ok(metadata) => metadata,
            Err(_) => continue,
        };
        let is_dir = metadata.is_dir();
        let path = if relative.is_empty() {
            name.clone()
        } else {
            format!("{relative}/{name}")
        };
        entries.push(json!({
            "name": name,
            "path": path,
            "is_dir": is_dir,
            "size": if is_dir { 0 } else { metadata.len() },
        }));
        if entries.len() >= 500 {
            break;
        }
    }
    entries.sort_by(|left, right| {
        let left_dir = left["is_dir"].as_bool().unwrap_or(false);
        let right_dir = right["is_dir"].as_bool().unwrap_or(false);
        right_dir.cmp(&left_dir).then_with(|| {
            left["name"]
                .as_str()
                .unwrap_or("")
                .cmp(right["name"].as_str().unwrap_or(""))
        })
    });

    Ok(Json(json!({
        "workspace_id": workspace.id,
        "path": relative,
        "entries": entries,
    })))
}
