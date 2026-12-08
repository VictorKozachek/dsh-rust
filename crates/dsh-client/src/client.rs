//! Клиент протокола dsh: HTTP/REST + SSE (ADR-0002).
//!
//! Клиент не содержит логики агента: он только вызывает API и отдаёт события потоком.
//! Используется CLI, десктопом и мобильными клиентами (через обёртку), поэтому здесь же
//! живут типы ответов протокола.

use std::time::Duration;

use dsh_core::SessionEventEnvelope;
use dsh_sse::SseParser;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};

use crate::error::ClientError;

/// Параметры списка сессий.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ListQuery {
    /// Фильтр по жизненному циклу.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lifecycle: Option<String>,
    /// Фильтр по активности.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    /// Предел количества.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

impl ListQuery {
    /// Превратить в строку query-параметров.
    fn to_query_string(&self) -> String {
        let mut parts = Vec::new();
        if let Some(lifecycle) = &self.lifecycle {
            parts.push(format!("lifecycle={lifecycle}"));
        }
        if let Some(activity) = &self.activity {
            parts.push(format!("activity={activity}"));
        }
        if let Some(limit) = self.limit {
            parts.push(format!("limit={limit}"));
        }
        if parts.is_empty() {
            String::new()
        } else {
            format!("?{}", parts.join("&"))
        }
    }
}

/// Ответ `/v1/health`.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Health {
    /// Статус сервиса.
    pub status: String,
    /// Версия сервера.
    pub version: String,
    /// Аптайм в секундах.
    #[serde(default)]
    pub uptime_secs: u64,
}

/// Ответ `/v1/server`.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct ServerInfo {
    /// Версия протокола.
    pub protocol: String,
    /// Версия сервера.
    pub server_version: String,
    /// Возможности.
    #[serde(default)]
    pub features: Vec<String>,
    /// Лимиты (сырой JSON — набор расширяемый).
    #[serde(default)]
    pub limits: serde_json::Value,
}

/// Краткая карточка сессии.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct SessionSummary {
    /// Идентификатор.
    pub id: String,
    /// Заголовок.
    #[serde(default)]
    pub title: Option<String>,
    /// Модель.
    pub model: String,
    /// Жизненный цикл.
    pub lifecycle: String,
    /// Активность.
    pub activity: String,
    /// Последний `seq`.
    #[serde(default)]
    pub last_seq: u64,
}

/// Список сессий.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct SessionList {
    /// Сессии.
    pub sessions: Vec<SessionSummary>,
    /// Количество.
    #[serde(default)]
    pub count: usize,
}

/// Детали сессии.
#[derive(Debug, Clone, Deserialize)]
pub struct SessionDetail {
    /// Идентификатор.
    pub id: String,
    /// Модель.
    pub model: String,
    /// Жизненный цикл.
    pub lifecycle: String,
    /// Активность.
    pub activity: String,
    /// Текущий ход.
    #[serde(default)]
    pub current_turn: Option<String>,
    /// Последний `seq`.
    #[serde(default)]
    pub last_seq: u64,
    /// Число сегментов.
    #[serde(default)]
    pub segments: usize,
}

/// Окно сообщений.
#[derive(Debug, Clone, Deserialize)]
pub struct MessagePage {
    /// Сообщения (в формате ядра).
    pub messages: Vec<dsh_core::Message>,
    /// Последний `seq` в окне.
    #[serde(default)]
    pub last_seq: u64,
    /// Есть ли ещё.
    #[serde(default)]
    pub has_more: bool,
}

/// Ответ на отправку сообщения.
#[derive(Debug, Clone, Deserialize)]
pub struct Accepted {
    /// Принято ли сообщение.
    pub accepted: bool,
    /// Сессия.
    pub session_id: String,
    /// Ход.
    pub turn_id: String,
}

/// Ответ на отмену.
#[derive(Debug, Clone, Deserialize)]
pub struct CancelResult {
    /// Было ли что отменять.
    pub cancelled: bool,
}

/// Событие потока: запись журнала или живая дельта стрима.
#[derive(Debug, Clone)]
pub enum StreamEvent {
    /// Запись журнала (воспроизводится при реконнекте, имеет `seq`).
    Journal(SessionEventEnvelope),
    /// Живой фрагмент текста ответа (в журнал не пишется).
    TextDelta(String),
    /// Живой фрагмент рассуждения модели.
    ReasoningDelta(String),
}

impl StreamEvent {
    /// Номер `seq`, если событие из журнала.
    #[must_use]
    pub fn seq(&self) -> Option<u64> {
        match self {
            Self::Journal(envelope) => Some(envelope.seq),
            _ => None,
        }
    }
}

/// Клиент API dsh.
#[derive(Debug, Clone)]
pub struct Client {
    base_url: String,
    token: String,
    http: reqwest::Client,
}

impl Client {
    /// Создать клиент.
    ///
    /// # Errors
    ///
    /// Ошибка сборки HTTP-клиента (например, TLS).
    pub fn new(base_url: impl Into<String>, token: impl Into<String>) -> Result<Self, ClientError> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(120))
            .build()?;
        Ok(Self {
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            token: token.into(),
            http,
        })
    }

    /// Клиент с готовым HTTP-клиентом (общий пул соединений).
    #[must_use]
    pub fn with_client(
        base_url: impl Into<String>,
        token: impl Into<String>,
        http: reqwest::Client,
    ) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            token: token.into(),
            http,
        }
    }

    /// Базовый URL.
    #[must_use]
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Проверка живости (без токена).
    ///
    /// # Errors
    ///
    /// Транспортная ошибка или некорректный ответ.
    pub async fn health(&self) -> Result<Health, ClientError> {
        let response = self.http.get(self.url("/v1/health")).send().await?;
        self.parse(response).await
    }

    /// Возможности сервера.
    ///
    /// # Errors
    ///
    /// Ошибка API или транспорта.
    pub async fn server_info(&self) -> Result<ServerInfo, ClientError> {
        let response = self
            .authorized(self.http.get(self.url("/v1/server")))
            .send()
            .await?;
        self.parse(response).await
    }

    /// Создать сессию.
    ///
    /// # Errors
    ///
    /// Ошибка API или транспорта.
    pub async fn create_session(&self, title: Option<&str>) -> Result<SessionSummary, ClientError> {
        let body = serde_json::json!({ "title": title });
        let request = self
            .authorized(self.http.post(self.url("/v1/sessions")))
            .json(&body);
        let response = request.send().await?;
        self.parse(response).await
    }

    /// Список сессий.
    ///
    /// # Errors
    ///
    /// Ошибка API или транспорта.
    pub async fn list_sessions(&self, query: &ListQuery) -> Result<SessionList, ClientError> {
        let url = format!("{}{}", self.url("/v1/sessions"), query.to_query_string());
        let response = self.authorized(self.http.get(url)).send().await?;
        self.parse(response).await
    }

    /// Детали сессии.
    ///
    /// # Errors
    ///
    /// Ошибка API или транспорта.
    pub async fn session(&self, id: &str) -> Result<SessionDetail, ClientError> {
        let response = self
            .authorized(self.http.get(self.url(&format!("/v1/sessions/{id}"))))
            .send()
            .await?;
        self.parse(response).await
    }

    /// Окно сообщений.
    ///
    /// # Errors
    ///
    /// Ошибка API или транспорта.
    pub async fn messages(
        &self,
        id: &str,
        after_seq: u64,
        limit: usize,
    ) -> Result<MessagePage, ClientError> {
        let url = format!(
            "{}?after_seq={after_seq}&limit={limit}",
            self.url(&format!("/v1/sessions/{id}/messages"))
        );
        let response = self.authorized(self.http.get(url)).send().await?;
        self.parse(response).await
    }

    /// Отправить сообщение в сессию.
    ///
    /// # Errors
    ///
    /// [`ClientError::Busy`], если ход уже идёт; ошибка API или транспорта.
    pub async fn post_message(&self, id: &str, content: &str) -> Result<Accepted, ClientError> {
        let body = serde_json::json!({ "content": content });
        let response = self
            .authorized(
                self.http
                    .post(self.url(&format!("/v1/sessions/{id}/messages"))),
            )
            .json(&body)
            .send()
            .await?;
        self.parse(response).await
    }

    /// Отменить текущий ход.
    ///
    /// # Errors
    ///
    /// Ошибка API или транспорта.
    pub async fn cancel(&self, id: &str) -> Result<CancelResult, ClientError> {
        let response = self
            .authorized(
                self.http
                    .post(self.url(&format!("/v1/sessions/{id}/cancel"))),
            )
            .send()
            .await?;
        self.parse(response).await
    }

    /// Поток событий сессии начиная с `since` (после указанного `seq`).
    ///
    /// Поток бесконечный: клиент сам решает, когда прекратить чтение. Реконнект — с `since`
    /// равным последнему полученному `seq`. В поток попадают и записи журнала, и живые дельты.
    pub fn event_stream(
        &self,
        id: &str,
        since: u64,
    ) -> impl futures_util::Stream<Item = Result<StreamEvent, ClientError>> + '_ {
        let url = self.url(&format!("/v1/sessions/{id}/events?after_seq={since}"));
        let request = self
            .authorized(self.http.get(url))
            .header("accept", "text/event-stream");
        async_stream::try_stream! {
            let response = request.send().await?;
            let status = response.status();
            if !status.is_success() {
                let error = self.parse_error(response).await;
                Err(error)?;
                return;
            }
            let mut stream = response.bytes_stream();
            let mut parser = SseParser::new();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk?;
                for event in parser.push(&chunk) {
                    let Some(data) = event.data() else { continue };
                    if data.trim() == "[DONE]" {
                        return;
                    }
                    if matches!(event.event.as_deref(), Some("text_delta" | "reasoning_delta")) {
                        if let Ok(value) = serde_json::from_str::<serde_json::Value>(data)
                            && let Some(delta) = value.get("delta").and_then(serde_json::Value::as_str)
                        {
                            let live = if event.event.as_deref() == Some("text_delta") {
                                StreamEvent::TextDelta(delta.to_owned())
                            } else {
                                StreamEvent::ReasoningDelta(delta.to_owned())
                            };
                            yield live;
                        }
                        continue;
                    }
                    let envelope: SessionEventEnvelope = serde_json::from_str(data)
                        .map_err(|error| ClientError::Protocol(format!("событие не разобрано: {error}")))?;
                    yield StreamEvent::Journal(envelope);
                }
            }
        }
    }

    /// Поток только записей журнала (без живых дельт).
    pub fn events(
        &self,
        id: &str,
        since: u64,
    ) -> impl futures_util::Stream<Item = Result<SessionEventEnvelope, ClientError>> + '_ {
        let stream = self.event_stream(id, since);
        async_stream::try_stream! {
            futures_util::pin_mut!(stream);
            while let Some(item) = stream.next().await {
                if let StreamEvent::Journal(envelope) = item? {
                    yield envelope;
                }
            }
        }
    }

    /// Добавить заголовок авторизации.
    fn authorized(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        request.bearer_auth(&self.token)
    }

    /// Полный URL.
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    /// Разобрать успешный ответ или вернуть ошибку API.
    async fn parse<T: for<'de> Deserialize<'de>>(
        &self,
        response: reqwest::Response,
    ) -> Result<T, ClientError> {
        if !response.status().is_success() {
            return Err(self.parse_error(response).await);
        }
        let bytes = response.bytes().await?;
        serde_json::from_slice(&bytes)
            .map_err(|error| ClientError::Protocol(format!("ответ не разобран: {error}")))
    }

    /// Превратить ответ-ошибку в [`ClientError`].
    async fn parse_error(&self, response: reqwest::Response) -> ClientError {
        let status = response.status().as_u16();
        let body = response.text().await.unwrap_or_default();
        let parsed: Option<serde_json::Value> = serde_json::from_str(&body).ok();
        let code = parsed
            .as_ref()
            .and_then(|value| value.get("code"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("error")
            .to_owned();

        match status {
            401 => ClientError::Unauthorized,
            409 if code == "busy" => {
                let retry_after_ms = parsed
                    .as_ref()
                    .and_then(|value| value.get("extra"))
                    .and_then(|value| value.get("retry_after_ms"))
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(1_000);
                ClientError::Busy { retry_after_ms }
            }
            _ => ClientError::Api {
                status,
                code,
                detail: parsed
                    .as_ref()
                    .and_then(|value| value.get("detail"))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(&body)
                    .to_owned(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_string_skips_empty_filters() {
        assert_eq!(ListQuery::default().to_query_string(), "");
        let query = ListQuery {
            lifecycle: Some("idle".to_owned()),
            activity: None,
            limit: Some(10),
        };
        assert_eq!(query.to_query_string(), "?lifecycle=idle&limit=10");
    }

    #[test]
    fn retryable_errors_are_detected() {
        assert!(ClientError::Busy { retry_after_ms: 5 }.is_retryable());
        assert!(!ClientError::Unauthorized.is_retryable());
    }
}
