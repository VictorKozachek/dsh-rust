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
pub mod routes;
pub mod runner;
pub mod state;

use std::sync::Arc;

use axum::Router;
use axum::routing::{get, post};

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
        .route("/v1/sessions/{id}/events", get(routes::stream_events))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::require_token,
        ));

    Router::new()
        .route("/v1/health", get(routes::health))
        .merge(protected)
        .with_state(state)
}
