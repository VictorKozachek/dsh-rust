//! Ошибки клиента протокола.

use thiserror::Error;

/// Ошибка клиента dsh.
#[derive(Debug, Error)]
pub enum ClientError {
    /// Транспортная ошибка (сеть, таймаут).
    #[error("транспортная ошибка: {0}")]
    Transport(#[from] reqwest::Error),

    /// Сервер ответил ошибкой API.
    #[error("ошибка API {status}: {code} — {detail}")]
    Api {
        /// HTTP-статус.
        status: u16,
        /// Код ошибки из problem+json.
        code: String,
        /// Пояснение.
        detail: String,
    },

    /// Токен не принят (401).
    #[error("сервер отклонил токен")]
    Unauthorized,

    /// Сессия занята (409 busy): повторять через `retry_after_ms`.
    #[error("сессия занята: повторить через {retry_after_ms} мс")]
    Busy {
        /// Задержка перед повтором.
        retry_after_ms: u64,
    },

    /// Ответ сервера не разбирается как ожидаемый контракт.
    #[error("некорректный ответ сервера: {0}")]
    Protocol(String),

    /// Ошибка сериализации.
    #[error("ошибка JSON: {0}")]
    Serde(#[from] serde_json::Error),
}

impl ClientError {
    /// Является ли ошибка поводом для повтора запроса.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::Transport(_) | Self::Busy { .. })
    }
}
