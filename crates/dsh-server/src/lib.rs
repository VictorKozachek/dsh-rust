//! # dsh-server — демон dsh-rust
//!
//! HTTP/REST + SSE API v1 поверх журнала сессий (ADR-0002, ADR-0007, ADR-0012, ADR-0014).
//! Сервер не содержит бизнес-логики: он принимает запрос, вызывает подсистемы и сериализует ответ.
//!
//! ## Пример
//!
//! ```
//! use std::sync::Arc;
//! use dsh_server::{build_router, state::AppState};
//! use dsh_config::Config;
//! use dsh_tools::ToolRegistry;
//! use dsh_llm::MockProvider;
//!
//! let state = Arc::new(AppState::new(
//!     Config::default(),
//!     "token".to_owned(),
//!     Arc::new(MockProvider::new(Vec::new())),
//!     Arc::new(ToolRegistry::new()),
//! ));
//! let _router = build_router(state);
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod auth;
pub mod board_ui;
pub mod kanban_sync;
pub mod live_ui;
pub mod overview;
pub mod pipeline;
pub mod routes;
pub mod runner;
pub mod state;
pub mod web_ui;

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post};
use dsh_config::Config;
use dsh_llm::OpenAiCompatProvider;
use dsh_tools::{
    ListDir, MemorySearch, MemoryWrite, ReadFile, ToolPolicy, ToolRegistry, WriteFile,
};

use crate::state::AppState;

/// Собрать роутер API: публичный `/v1/health` и защищённые маршруты.
pub fn build_router(state: Arc<AppState>) -> Router {
    let protected = Router::new()
        .route("/v1/server", get(routes::server_info))
        .route(
            "/v1/sessions",
            get(routes::list_sessions).post(routes::create_session),
        )
        .route("/v1/sessions/{id}", get(routes::get_session))
        .route(
            "/v1/sessions/{id}/messages",
            get(routes::list_messages).post(routes::post_message),
        )
        .route("/v1/sessions/{id}/cancel", post(routes::cancel_turn))
        .route("/v1/sessions/stats", get(routes::session_stats))
        .route("/v1/sessions/{id}/events", get(routes::stream_events))
        .route(
            "/v1/workspaces",
            get(routes::list_workspaces).post(routes::create_workspace),
        )
        .route("/v1/workspaces/{id}", get(routes::get_workspace))
        .route("/v1/workspaces/{id}/tree", get(routes::workspace_tree))
        .route(
            "/v1/workspaces/{id}/archive",
            post(routes::archive_workspace),
        )
        .route(
            "/v1/presets",
            get(routes::list_presets).post(routes::create_preset),
        )
        .route(
            "/v1/presets/{id}/versions",
            post(routes::add_preset_version),
        )
        .route(
            "/v1/presets/{id}/versions/{version}",
            get(routes::get_preset_version),
        )
        .route("/v1/files", get(routes::list_files))
        .route("/v1/memory/search", post(routes::memory_search))
        .route("/v1/memory/entries", post(routes::memory_write))
        .route("/v1/memory/entries/{id}", get(routes::memory_get))
        .route(
            "/v1/memory/entries/{id}/verify",
            post(routes::memory_verify),
        )
        .route(
            "/v1/memory/entries/{id}/invalidate",
            post(routes::memory_invalidate),
        )
        .route("/v1/memory/stats", get(routes::memory_stats))
        .route("/v1/memory/maintenance", post(routes::memory_maintenance))
        .route(
            "/v1/boards",
            get(routes::list_boards).post(routes::create_board),
        )
        .route("/v1/boards/{id}", get(routes::get_board))
        .route(
            "/v1/boards/{id}/cards",
            get(routes::list_cards).post(routes::create_card),
        )
        .route("/v1/boards/{id}/claim", post(routes::claim_card))
        .route("/v1/boards/{id}/import", post(routes::import_cards))
        .route("/v1/boards/{id}/advance", post(routes::advance_board))
        .route("/v1/boards/{id}/collect", post(routes::collect_board))
        .route(
            "/v1/budget",
            get(routes::budget_status).post(routes::set_budget),
        )
        .route("/v1/overview", get(routes::overview))
        .route("/v1/overview/events", get(routes::overview_events))
        .route(
            "/v1/autopilot",
            get(routes::autopilot_status).post(routes::autopilot_control),
        )
        .route("/v1/sync", post(routes::sync_now))
        .route(
            "/v1/boards/{id}/maintenance",
            post(routes::board_maintenance),
        )
        .route("/v1/boards/{id}/aging", get(routes::board_aging))
        .route("/v1/boards/{id}/events", get(routes::stream_board_events))
        .route("/v1/cards/{id}/renew", post(routes::renew_card))
        .route(
            "/v1/channels",
            get(routes::list_channels).post(routes::create_channel),
        )
        .route(
            "/v1/channels/{id}/messages",
            get(routes::list_channel_messages).post(routes::post_channel_message),
        )
        .route("/v1/inbox/{session}", get(routes::get_inbox))
        .route("/v1/inbox/{session}/ack", post(routes::ack_inbox))
        .route(
            "/v1/inbox/{session}/priority",
            post(routes::inbox_set_priority),
        )
        .route("/v1/inbox/{session}/reorder", post(routes::inbox_reorder))
        .route(
            "/v1/questions",
            get(routes::list_questions).post(routes::ask_question),
        )
        .route("/v1/questions/{id}/answer", post(routes::answer_question))
        .route("/v1/messages", post(routes::send_message_by_name))
        .route("/v1/names/{name}", get(routes::resolve_name))
        .route("/v1/orders", post(routes::create_order))
        .route("/v1/orders/{id}/report", post(routes::create_report))
        .route(
            "/v1/capabilities",
            get(routes::list_capabilities).post(routes::grant_capability),
        )
        .route(
            "/v1/capabilities/{id}",
            axum::routing::delete(routes::revoke_capability),
        )
        .route(
            "/v1/teams",
            get(routes::list_teams).post(routes::create_team),
        )
        .route("/v1/teams/{id}", get(routes::get_team))
        .route("/v1/teams/{id}/members", post(routes::add_team_member))
        .route(
            "/v1/teams/{id}/requests",
            get(routes::list_team_requests).post(routes::submit_team_request),
        )
        .route(
            "/v1/teams/{id}/requests/{rid}/decide",
            post(routes::decide_team_request),
        )
        .route("/v1/teams/{id}/status", get(routes::team_status))
        .route("/v1/teams/{id}/report", post(routes::team_report))
        .route("/v1/teams/{id}/rollup", get(routes::team_rollup))
        .route("/v1/teams/{id}/report/up", post(routes::team_report_up))
        .route(
            "/v1/teams/{id}/meetings",
            get(routes::list_meetings).post(routes::open_meeting),
        )
        .route("/v1/meetings/{id}/close", post(routes::close_meeting))
        .route(
            "/v1/teams/{id}/periods",
            get(routes::list_periods).post(routes::create_period),
        )
        .route("/v1/periods/{id}", get(routes::get_period))
        .route("/v1/periods/{id}/plan", post(routes::plan_period))
        .route("/v1/periods/{id}/close", post(routes::close_period))
        .route(
            "/v1/goals",
            get(routes::list_goals).post(routes::create_goal),
        )
        .route("/v1/goals/{id}", get(routes::get_goal))
        .route("/v1/goals/{id}/versions", post(routes::revise_goal))
        .route("/v1/goals/{id}/approve", post(routes::approve_goal))
        .route("/v1/goals/{id}/start", post(routes::start_goal))
        .route("/v1/goals/{id}/pause", post(routes::pause_goal))
        .route("/v1/goals/{id}/complete", post(routes::complete_goal))
        .route("/v1/goals/{id}/plan", post(routes::set_goal_plan))
        .route(
            "/v1/goals/{id}/plan/materialize",
            post(routes::materialize_plan),
        )
        .route("/v1/goals/{id}/plan/sync", post(routes::sync_goal_plan))
        .route("/v1/goals/{id}/stop", post(routes::stop_goal))
        .route("/v1/goals/{id}/resume", post(routes::resume_goal))
        .route(
            "/v1/goals/{id}/plan/{position}/complete",
            post(routes::complete_goal_step),
        )
        .route("/v1/sre/status", get(routes::sre_status))
        .route("/v1/incidents", get(routes::list_incidents))
        .route("/v1/incidents/{id}/ack", post(routes::ack_incident))
        .route("/v1/incidents/{id}/resolve", post(routes::resolve_incident))
        .route("/v1/cards/{id}", get(routes::get_card))
        .route("/v1/cards/{id}/move", post(routes::move_card))
        .route(
            "/v1/cards/{id}/blockers",
            get(routes::list_card_blockers).post(routes::add_card_blocker),
        )
        .route(
            "/v1/cards/{id}/release",
            post(routes::release_card_blockers),
        )
        .route("/v1/cards/{id}/nack", post(routes::nack_card))
        .route(
            "/v1/cards/{id}/acceptance/{position}/complete",
            post(routes::complete_acceptance),
        )
        .route(
            "/v1/memory/entries/{id}/promote",
            post(routes::memory_promote),
        )
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::require_token,
        ));

    Router::new()
        .route("/v1/health", get(routes::health))
        // Доска — публичная страница: она сама спрашивает токен и ходит к защищённому API.
        .route("/board", get(routes::board_page))
        .route("/live", get(routes::live_page))
        .route("/app", get(routes::web_app))
        .route("/app/", get(routes::web_app))
        .route("/app/app.js", get(routes::web_app_js))
        .route("/app/styles.css", get(routes::web_app_css))
        .route("/", get(routes::web_app_root))
        .merge(protected)
        // Лимит тела запроса: защита от случайных мегабайт в контексте (ADR-0002 §2).
        .layer(DefaultBodyLimit::max(4 * 1024 * 1024))
        .with_state(state)
}

/// Отправить инцидент во внешний webhook (если настроен `DSH_SRE_WEBHOOK`).
async fn notify_webhook(incident: &dsh_sre::Incident) {
    let Ok(url) = std::env::var("DSH_SRE_WEBHOOK") else {
        return;
    };
    if url.trim().is_empty() {
        return;
    }
    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            eprintln!("dsh-server: не удалось собрать webhook-клиент: {error}");
            return;
        }
    };
    if let Err(error) = client.post(&url).json(incident).send().await {
        eprintln!("dsh-server: webhook инцидента не доставлен: {error}");
    }
}

/// Собрать реестр инструментов: файлы воркспейса + память, плюс выданные capability-корни.
///
/// # Errors
///
/// Ошибка политики инструментов (недоступный корень воркспейса).
pub fn build_registry(
    config: &Config,
    memory: Arc<dsh_memory::MemoryStore>,
    extra_roots: &[std::path::PathBuf],
) -> anyhow::Result<ToolRegistry> {
    let policy = Arc::new(ToolPolicy::with_options(
        config.tools.workspace.clone(),
        true,
        config.tools.max_output_bytes,
    )?);
    if !extra_roots.is_empty() {
        policy.add_extra_roots(extra_roots);
    }
    let mut registry = ToolRegistry::new();
    registry.register(Arc::new(ReadFile::new(policy.clone())));
    registry.register(Arc::new(WriteFile::new(policy.clone())));
    registry.register(Arc::new(ListDir::new(policy)));
    registry.register(Arc::new(MemoryWrite::new(memory.clone(), "shared")));
    registry.register(Arc::new(MemorySearch::new(
        memory,
        vec!["shared".to_owned()],
    )));
    Ok(registry)
}

/// Запустить демон: собрать подсистемы, починить журналы и слушать адрес.
///
/// # Errors
///
/// Ошибки конфигурации провайдера, политики инструментов, восстановления журналов и биндинга.
pub async fn serve_with(config: Config, token: String, addr: SocketAddr) -> anyhow::Result<()> {
    let api_key = config.llm.api_key.expose().to_owned();
    if api_key.is_empty() {
        eprintln!("dsh-server: ключ API не задан — ходы будут завершаться ошибкой провайдера");
    }
    let provider = OpenAiCompatProvider::new(dsh_llm::OpenAiCompatConfig::new(
        config.llm.base_url.clone(),
        api_key,
        config.model.name.clone(),
    ))?;

    let memory = AppState::open_memory(&config);
    let registry = build_registry(&config, memory.clone(), &[])?;

    let state = Arc::new(AppState::with_memory(
        config,
        token,
        Arc::new(provider),
        Arc::new(registry),
        memory,
    ));

    if let Err(error) = state::seed_role_presets(&state).await {
        eprintln!("dsh-server: не удалось создать ролевые пресеты: {error}");
    }

    // TTL: устаревшие записи уходят в stale при старте (и по запросу maintenance).
    if let Ok(expired) = state.memory.expire_by_ttl()
        && expired > 0
    {
        eprintln!("dsh-server: память: помечено устаревшими {expired} записей по TTL");
    }

    // Автопилот: раз в 5 секунд проверяем, не пора ли сделать проход (интервал задаёт человек).
    {
        let auto_state = state.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(5));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticker.tick().await;
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|value| value.as_millis() as i64)
                    .unwrap_or_default();
                if !auto_state.autopilot.due(now) {
                    continue;
                }
                match pipeline::run_pass(&auto_state, "worker").await {
                    Ok(report) => {
                        eprintln!("dsh-server: автопилот: проход по доскам выполнен");
                        auto_state.autopilot.record(now, report);
                    }
                    Err(error) => {
                        eprintln!("dsh-server: автопилот: проход не удался: {error:?}");
                    }
                }
            }
        });
    }

    // Просрочка вопросов: если ответа нет к дедлайну — спрашивающий получает напоминание.
    {
        let q_state = state.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(30));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticker.tick().await;
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|value| value.as_millis() as i64)
                    .unwrap_or_default();
                let store = q_state.channels.clone();
                let expired =
                    match tokio::task::spawn_blocking(move || store.expire_questions(now)).await {
                        Ok(Ok(expired)) => expired,
                        Ok(Err(error)) => {
                            eprintln!("dsh-server: вопросы: {error}");
                            continue;
                        }
                        Err(error) => {
                            eprintln!("dsh-server: вопросы: задача упала: {error}");
                            continue;
                        }
                    };
                for question in expired {
                    eprintln!(
                        "dsh-server: вопрос {} от {} остался без ответа",
                        question.id, question.from
                    );
                }
            }
        });
    }

    // Автосинхронизация досок: находим проекты с `.kanban`, заводим доски и подтягиваем карточки.
    {
        let sync_state = state.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(60));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticker.tick().await;
                match kanban_sync::sync_all(&sync_state).await {
                    Ok(report) if report.changed() => {
                        eprintln!(
                            "dsh-server: доски: проектов {}, новых досок {}, карточек +{} ~{}",
                            report.projects, report.boards_created, report.imported, report.updated
                        );
                    }
                    Ok(_) => {}
                    Err(error) => eprintln!("dsh-server: автосинхронизация досок: {error}"),
                }
            }
        });
    }

    // SRE: раз в минуту снимаем метрики и проверяем пороги. Это не работа модели —
    // детерминированные правила (ADR-0016 §2), модель подключается к разбору инцидента.
    {
        let sre_state = state.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(60));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticker.tick().await;
                let metrics = dsh_sre::collect_host_metrics(&sre_state.config.paths.data_dir);
                for incident in sre_state.sre.evaluate(&metrics) {
                    eprintln!(
                        "dsh-server: инцидент {} [{:?}] {}",
                        incident.rule, incident.severity, incident.detail
                    );
                    notify_webhook(&incident).await;
                }
            }
        });
    }

    let repair = state::repair_all(&state).await?;
    if repair.changed() {
        eprintln!(
            "dsh-server: восстановление журналов: закрыто ходов {}, неизвестных результатов {}",
            repair.closed_turns, repair.unknown_results
        );
    }

    let listener = tokio::net::TcpListener::bind(addr).await?;
    eprintln!("dsh-server: слушаю http://{addr}");
    axum::serve(listener, build_router(state)).await?;
    Ok(())
}
