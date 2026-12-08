//! Аутентификация по токену: `Authorization: Bearer <token>`.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::state::AppState;

/// Проверить токен запроса; при неверном — problem+json 401.
pub async fn require_token(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Response {
    let headers = request.headers();
    let presented = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        // Cookie ставит сам демон при открытии /board с loopback: так доска открывается
        // без ручного ввода токена. Cookie HttpOnly, SameSite=Strict, только для 127.0.0.1/localhost.
        .or_else(|| token_from_cookie(headers));

    match presented {
        Some(token) if constant_time_eq(token.as_bytes(), state.token.as_bytes()) => {
            next.run(request).await
        }
        _ => (
            StatusCode::UNAUTHORIZED,
            axum::Json(json!({
                "type": "https://dsh.local/errors/unauthorized",
                "title": "Unauthorized",
                "status": 401,
                "code": "unauthorized",
                "detail": "нужен заголовок Authorization: Bearer <token>",
            })),
        )
            .into_response(),
    }
}

/// Достать токен из cookie `dsh_token`.
fn token_from_cookie(headers: &axum::http::HeaderMap) -> Option<&str> {
    let raw = headers
        .get(axum::http::header::COOKIE)
        .and_then(|value| value.to_str().ok())?;
    raw.split(';')
        .filter_map(|part| part.trim().split_once('='))
        .find(|(name, _)| *name == "dsh_token")
        .map(|(_, value)| value.trim())
}

/// Похож ли запрос на локальный (страница доски ставит cookie только в этом случае).
pub fn is_loopback_host(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get(axum::http::header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(|host| {
            let host = host.split(':').next().unwrap_or(host);
            host == "127.0.0.1" || host == "localhost" || host == "[::1]" || host == "::1"
        })
        .unwrap_or(false)
}

/// Сравнение токена без раннего выхода (утечка по времени маловероятна, но дешево закрыть).
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let diff = left
        .iter()
        .zip(right.iter())
        .fold(0u8, |acc, (a, b)| acc | (a ^ b));
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_tokens() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
    }
}
