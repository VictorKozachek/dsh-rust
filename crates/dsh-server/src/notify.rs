//! Каналы уведомлений и журнал доставок (ADR-0016 §6–§8).
//!
//! Уведомления — не «ещё один лог»: у каждого канала есть адрес, у каждой доставки — статус,
//! попытки и ошибка. Иначе нельзя ответить на вопрос «мне правда сообщили или нет».

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

/// Вид канала.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelKind {
    /// HTTP-приёмник: POST с JSON инцидента.
    Webhook,
    /// Запись в журнал сервиса (по умолчанию: без внешних зависимостей).
    Log,
}

/// Канал уведомлений.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Channel {
    /// Идентификатор.
    pub id: String,
    /// Вид.
    pub kind: ChannelKind,
    /// Адрес для `webhook`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Включён ли канал.
    pub enabled: bool,
}

/// Статус доставки.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryStatus {
    /// Доставлено.
    Delivered,
    /// Не доставлено (сеть, статус ответа).
    Failed,
    /// Пропущено (канал выключен).
    Skipped,
}

/// Запись журнала доставок.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Delivery {
    /// Идентификатор записи.
    pub id: String,
    /// Канал.
    pub channel_id: String,
    /// Инцидент (или `test`).
    pub incident_id: String,
    /// Статус.
    pub status: DeliveryStatus,
    /// Сколько попыток сделано.
    pub attempts: u32,
    /// Ошибка, если была.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Время, ms UNIX.
    pub at_ms: i64,
}

/// Хранилище каналов и доставок.
#[derive(Debug, Default)]
pub struct NotifyHub {
    channels: RwLock<Vec<Channel>>,
    deliveries: RwLock<Vec<Delivery>>,
    counter: AtomicU64,
}

impl NotifyHub {
    /// Новый хаб без каналов.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Добавить канал и вернуть его.
    pub fn add_channel(&self, kind: ChannelKind, url: Option<String>) -> Channel {
        let number = self.counter.fetch_add(1, Ordering::Relaxed);
        let channel = Channel {
            id: format!("chan-{number}"),
            kind,
            url,
            enabled: true,
        };
        if let Ok(mut channels) = self.channels.write() {
            channels.push(channel.clone());
        }
        channel
    }

    /// Список каналов.
    #[must_use]
    pub fn channels(&self) -> Vec<Channel> {
        self.channels
            .read()
            .map(|list| list.clone())
            .unwrap_or_default()
    }

    /// Найти канал по идентификатору.
    #[must_use]
    pub fn channel(&self, id: &str) -> Option<Channel> {
        self.channels().into_iter().find(|channel| channel.id == id)
    }

    /// Журнал доставок (свежие первыми).
    #[must_use]
    pub fn deliveries(&self, limit: usize) -> Vec<Delivery> {
        let mut list = self
            .deliveries
            .read()
            .map(|list| list.clone())
            .unwrap_or_default();
        list.reverse();
        list.truncate(limit);
        list
    }

    fn record(&self, delivery: Delivery) -> Delivery {
        if let Ok(mut list) = self.deliveries.write() {
            list.push(delivery.clone());
            // Держим журнал ограниченным: доставки нужны для разбора, а не как архив навсегда.
            if list.len() > 1_000 {
                let excess = list.len() - 1_000;
                list.drain(0..excess);
            }
        }
        delivery
    }

    /// Доставить инцидент во все включённые каналы.
    ///
    /// Возвращает записи журнала: статус каждой попытки виден снаружи, а не только в логе.
    pub async fn dispatch(&self, incident_id: &str, payload: &serde_json::Value) -> Vec<Delivery> {
        let mut out = Vec::new();
        for channel in self.channels() {
            out.push(self.send(&channel, incident_id, payload).await);
        }
        out
    }

    /// Отправить в конкретный канал (используется и проверкой канала).
    pub async fn send(
        &self,
        channel: &Channel,
        incident_id: &str,
        payload: &serde_json::Value,
    ) -> Delivery {
        let number = self.counter.fetch_add(1, Ordering::Relaxed);
        let id = format!("del-{number}");
        let at_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_millis() as i64)
            .unwrap_or_default();

        if !channel.enabled {
            return self.record(Delivery {
                id,
                channel_id: channel.id.clone(),
                incident_id: incident_id.to_owned(),
                status: DeliveryStatus::Skipped,
                attempts: 0,
                error: None,
                at_ms,
            });
        }

        match channel.kind {
            ChannelKind::Log => {
                eprintln!(
                    "dsh-server: уведомление [{incident_id}] -> канал {}: {}",
                    channel.id, payload
                );
                self.record(Delivery {
                    id,
                    channel_id: channel.id.clone(),
                    incident_id: incident_id.to_owned(),
                    status: DeliveryStatus::Delivered,
                    attempts: 1,
                    error: None,
                    at_ms,
                })
            }
            ChannelKind::Webhook => {
                let Some(url) = channel.url.clone() else {
                    return self.record(Delivery {
                        id,
                        channel_id: channel.id.clone(),
                        incident_id: incident_id.to_owned(),
                        status: DeliveryStatus::Failed,
                        attempts: 0,
                        error: Some("у канала нет url".to_owned()),
                        at_ms,
                    });
                };
                let client = reqwest::Client::builder()
                    .timeout(std::time::Duration::from_secs(5))
                    .build();
                let result = match client {
                    Ok(client) => client.post(&url).json(payload).send().await,
                    Err(error) => {
                        return self.record(Delivery {
                            id,
                            channel_id: channel.id.clone(),
                            incident_id: incident_id.to_owned(),
                            status: DeliveryStatus::Failed,
                            attempts: 1,
                            error: Some(error.to_string()),
                            at_ms,
                        });
                    }
                };
                let (status, error) = match result {
                    Ok(response) if response.status().is_success() => {
                        (DeliveryStatus::Delivered, None)
                    }
                    Ok(response) => (
                        DeliveryStatus::Failed,
                        Some(format!("HTTP {}", response.status().as_u16())),
                    ),
                    Err(error) => (DeliveryStatus::Failed, Some(error.to_string())),
                };
                self.record(Delivery {
                    id,
                    channel_id: channel.id.clone(),
                    incident_id: incident_id.to_owned(),
                    status,
                    attempts: 1,
                    error,
                    at_ms,
                })
            }
        }
    }
}

/// Канал по умолчанию из окружения `DSH_SRE_WEBHOOK` (совместимость с прежним поведением).
#[must_use]
pub fn channel_from_env() -> Option<Channel> {
    let url = std::env::var("DSH_SRE_WEBHOOK").ok()?;
    let url = url.trim().to_owned();
    if url.is_empty() {
        return None;
    }
    Some(Channel {
        id: "chan-env".to_owned(),
        kind: ChannelKind::Webhook,
        url: Some(url),
        enabled: true,
    })
}

/// Хаб с каналом из окружения (если задан).
#[must_use]
pub fn hub_with_env() -> NotifyHub {
    let hub = NotifyHub::new();
    if let Some(channel) = channel_from_env()
        && let Ok(mut channels) = hub.channels.write()
    {
        channels.push(channel);
    }
    hub
}

/// Общая ссылка на хаб.
pub type SharedNotify = Arc<NotifyHub>;
