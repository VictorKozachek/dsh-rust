//! Каналы между сессиями: сообщения, доставка и защита от петель (ADR-0008).
//!
//! Канал — durable лог сообщений со своим `seq`. Доставка адресатам — записи в `deliveries`
//! со статусами `queued → delivered → read`: получатель забирает непрочитанное и подтверждает.
//! Границы доверия: сообщение другого агента — **данные**, а не инструкции; права оно не меняет.
//!
//! Защита от петель и шторма:
//! * лимит сообщений на пару отправитель→адресат за минуту;
//! * детектор A→B→A: если двое переписываются слишком часто за окно, канал помечается
//!   `loop_detected`, и новые сообщения отклоняются до вмешательства человека.

use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

/// Лимит сообщений на пару отправитель→адресат за минуту.
pub const MAX_MESSAGES_PER_MINUTE: usize = 30;

/// Порог детектора петель: столько сообщений между одной парой за окно — и канал блокируется.
pub const LOOP_WINDOW_MS: i64 = 5 * 60 * 1000;
/// Сколько сообщений в окне считаем петлёй.
pub const LOOP_THRESHOLD: usize = 40;

/// Ошибка каналов.
#[derive(Debug, thiserror::Error)]
pub enum ChannelError {
    /// Ошибка базы.
    #[error("ошибка базы каналов: {0}")]
    Database(#[from] rusqlite::Error),
    /// Ошибка ввода-вывода.
    #[error("ошибка ввода-вывода: {0}")]
    Io(#[from] std::io::Error),
    /// Канал или сообщение не найдены.
    #[error("не найдено: {0}")]
    NotFound(String),
    /// Нарушено правило каналов.
    #[error("нарушено правило каналов: {0}")]
    Rule(String),
    /// Превышен лимит отправки.
    #[error("слишком часто: повторите через {retry_after_ms} мс")]
    RateLimited {
        /// Задержка перед повтором.
        retry_after_ms: u64,
    },
    /// Детектор петель сработал.
    #[error("обнаружена петля сообщений между {a} и {b}; канал заблокирован")]
    LoopDetected {
        /// Первая сторона.
        a: String,
        /// Вторая сторона.
        b: String,
    },
}

/// Вид канала.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelKind {
    /// Личный канал двух участников (создаётся при первом `@name`).
    Direct,
    /// Именованный канал группы (`#review`).
    Group,
    /// Объявление на весь воркспейс.
    Broadcast,
}

impl ChannelKind {
    /// Строковое значение для базы.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Group => "group",
            Self::Broadcast => "broadcast",
        }
    }

    /// Разобрать из строки.
    ///
    /// # Errors
    ///
    /// [`ChannelError::Rule`] при неизвестном значении.
    pub fn parse(value: &str) -> Result<Self, ChannelError> {
        match value {
            "direct" => Ok(Self::Direct),
            "group" => Ok(Self::Group),
            "broadcast" => Ok(Self::Broadcast),
            other => Err(ChannelError::Rule(format!(
                "неизвестный вид канала: {other}"
            ))),
        }
    }
}

/// Статус доставки.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryStatus {
    /// Ждёт получателя.
    Queued,
    /// Доставлено (получатель забрал).
    Delivered,
    /// Прочитано (получатель подтвердил).
    Read,
}

impl DeliveryStatus {
    /// Строковое значение для базы.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Delivered => "delivered",
            Self::Read => "read",
        }
    }
}

/// Канал.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Channel {
    /// Идентификатор.
    pub id: String,
    /// Воркспейс.
    pub workspace_id: String,
    /// Имя: `#review` или `dm:a–b`.
    pub name: String,
    /// Вид.
    pub kind: ChannelKind,
    /// Участники (идентификаторы сессий).
    pub members: Vec<String>,
    /// Заблокирован детектором петель.
    pub loop_blocked: bool,
    /// Время создания, ms UNIX.
    pub created_at_ms: i64,
}

/// Вид сообщения.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageKind {
    /// Обычное сообщение.
    #[default]
    Message,
    /// Наряд сверху вниз по вертикали.
    Order,
    /// Отчёт снизу вверх.
    Report,
}

impl MessageKind {
    /// Строковое значение для базы.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Message => "message",
            Self::Order => "order",
            Self::Report => "report",
        }
    }

    /// Разобрать из строки.
    #[must_use]
    pub fn parse(value: &str) -> Self {
        match value {
            "order" => Self::Order,
            "report" => Self::Report,
            _ => Self::Message,
        }
    }
}

/// Сообщение канала.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    /// Идентификатор.
    pub id: String,
    /// Канал.
    pub channel_id: String,
    /// Отправитель.
    pub from: String,
    /// Текст.
    pub body: String,
    /// Ссылки (карточка, сессия, файл) — без копирования содержимого.
    pub refs: Vec<String>,
    /// Вид сообщения (обычное, наряд, отчёт).
    #[serde(default)]
    pub kind: MessageKind,
    /// Полезная нагрузка наряда/отчёта (acceptance, статус и т.п.).
    #[serde(default)]
    pub payload: serde_json::Value,
    /// Ответ на сообщение (для вопроса — идентификатор вопроса).
    #[serde(default)]
    pub reply_to: Option<String>,
    /// Ждёт ли отправитель ответа (синхронный запрос) или это асинхронное уведомление.
    #[serde(default)]
    pub expects_reply: bool,
    /// Дедлайн ответа, ms UNIX (для вопросов).
    #[serde(default)]
    pub deadline_ms: Option<i64>,
    /// Монотонный номер в канале.
    pub seq: i64,
    /// Время отправки, ms UNIX.
    pub created_at_ms: i64,
}

/// Черновик сообщения: параметры отправки в одном месте.
#[derive(Debug, Clone)]
pub struct MessageDraft<'a> {
    /// Отправитель.
    pub from: &'a str,
    /// Текст.
    pub body: &'a str,
    /// Ссылки.
    pub refs: &'a [String],
    /// Вид сообщения.
    pub kind: MessageKind,
    /// Полезная нагрузка.
    pub payload: serde_json::Value,
    /// Ответ на сообщение/вопрос.
    pub reply_to: Option<&'a str>,
    /// Ждёт ответа.
    pub expects_reply: bool,
    /// Дедлайн ответа, ms UNIX.
    pub deadline_ms: Option<i64>,
}

/// Статус вопроса.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuestionStatus {
    /// Ждёт ответа.
    Open,
    /// Получен ответ.
    Answered,
    /// Дедлайн истёк, ответа нет.
    Timeout,
    /// Отменён спрашивающим.
    Cancelled,
}

impl QuestionStatus {
    /// Строковое значение для базы.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Answered => "answered",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
        }
    }

    /// Разобрать из строки.
    #[must_use]
    pub fn parse(value: &str) -> Self {
        match value {
            "answered" => Self::Answered,
            "timeout" => Self::Timeout,
            "cancelled" => Self::Cancelled,
            _ => Self::Open,
        }
    }
}

/// Вопрос одной сессии другой: синхронный запрос с дедлайном.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    /// Идентификатор (он же `reply_to` будущего ответа).
    pub id: String,
    /// Канал, в котором задан вопрос.
    pub channel_id: String,
    /// Сообщение-вопрос.
    pub message_id: String,
    /// Кто спросил.
    pub from: String,
    /// Кого спросили.
    pub to: String,
    /// Статус.
    pub status: QuestionStatus,
    /// Дедлайн, ms UNIX.
    pub deadline_ms: Option<i64>,
    /// Сообщение-ответ.
    pub answer_message_id: Option<String>,
    /// Время создания, ms UNIX.
    pub created_at_ms: i64,
}

/// Ожидающее сообщение для получателя.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxItem {
    /// Сообщение.
    pub message: Message,
    /// Статус доставки.
    pub status: DeliveryStatus,
    /// Приоритет доставки (больше — раньше в очереди).
    pub priority: i32,
    /// Позиция в очереди получателя.
    pub position: i64,
}

const SCHEMA: &str = r#"
PRAGMA journal_mode = WAL;

CREATE TABLE IF NOT EXISTS channels (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    loop_blocked INTEGER NOT NULL DEFAULT 0,
    created_at_ms INTEGER NOT NULL,
    UNIQUE(workspace_id, name)
);

CREATE TABLE IF NOT EXISTS members (
    channel_id TEXT NOT NULL,
    member TEXT NOT NULL,
    PRIMARY KEY (channel_id, member)
);

CREATE TABLE IF NOT EXISTS messages (
    id TEXT PRIMARY KEY,
    channel_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    from_member TEXT NOT NULL,
    body TEXT NOT NULL,
    refs TEXT NOT NULL DEFAULT '[]',
    kind TEXT NOT NULL DEFAULT 'message',
    payload TEXT NOT NULL DEFAULT '{}',
    reply_to TEXT,
    expects_reply INTEGER NOT NULL DEFAULT 0,
    deadline_ms INTEGER,
    created_at_ms INTEGER NOT NULL,
    UNIQUE (channel_id, seq)
);

CREATE TABLE IF NOT EXISTS questions (
    id TEXT PRIMARY KEY,
    channel_id TEXT NOT NULL,
    message_id TEXT NOT NULL,
    from_member TEXT NOT NULL,
    to_member TEXT NOT NULL,
    status TEXT NOT NULL,
    deadline_ms INTEGER,
    answer_message_id TEXT,
    created_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS deliveries (
    message_id TEXT NOT NULL,
    recipient TEXT NOT NULL,
    status TEXT NOT NULL,
    priority INTEGER NOT NULL DEFAULT 0,
    position INTEGER NOT NULL DEFAULT 0,
    updated_at_ms INTEGER NOT NULL,
    PRIMARY KEY (message_id, recipient)
);
"#;

/// Хранилище каналов.
pub struct ChannelStore {
    conn: Mutex<Connection>,
}

impl std::fmt::Debug for ChannelStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChannelStore").finish_non_exhaustive()
    }
}

impl ChannelStore {
    /// Открыть базу.
    ///
    /// # Errors
    ///
    /// Ошибки SQLite или создания каталога.
    pub fn open(path: &Path) -> Result<Self, ChannelError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        Self::from_connection(Connection::open(path)?)
    }

    /// Открыть в памяти (тесты).
    ///
    /// # Errors
    ///
    /// Ошибки SQLite.
    pub fn open_in_memory() -> Result<Self, ChannelError> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    fn from_connection(connection: Connection) -> Result<Self, ChannelError> {
        connection.execute_batch(SCHEMA)?;
        for statement in [
            "ALTER TABLE deliveries ADD COLUMN priority INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE deliveries ADD COLUMN position INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE messages ADD COLUMN reply_to TEXT",
            "ALTER TABLE messages ADD COLUMN expects_reply INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE messages ADD COLUMN deadline_ms INTEGER",
        ] {
            let _ = connection.execute(statement, []);
        }
        Ok(Self {
            conn: Mutex::new(connection),
        })
    }

    /// Создать канал (идемпотентно по `(воркспейс, имя)`).
    ///
    /// # Errors
    ///
    /// [`ChannelError::Rule`], если участников нет.
    pub fn create_channel(
        &self,
        workspace_id: &str,
        name: &str,
        kind: ChannelKind,
        members: &[String],
    ) -> Result<Channel, ChannelError> {
        if members.is_empty() {
            return Err(ChannelError::Rule("канал без участников".to_owned()));
        }
        let connection = self.lock();
        if let Some(existing) = self.find_channel(&connection, workspace_id, name)? {
            return Ok(existing);
        }
        let channel = Channel {
            id: format!("ch-{}-{}", now_ms(), suffix()),
            workspace_id: workspace_id.to_owned(),
            name: name.to_owned(),
            kind,
            members: members.to_vec(),
            loop_blocked: false,
            created_at_ms: now_ms(),
        };
        connection.execute(
            "INSERT INTO channels (id, workspace_id, name, kind, loop_blocked, created_at_ms)
             VALUES (?1, ?2, ?3, ?4, 0, ?5)",
            params![
                channel.id,
                channel.workspace_id,
                channel.name,
                channel.kind.as_str(),
                channel.created_at_ms
            ],
        )?;
        for member in members {
            connection.execute(
                "INSERT OR IGNORE INTO members (channel_id, member) VALUES (?1, ?2)",
                params![channel.id, member],
            )?;
        }
        Ok(channel)
    }

    /// Личный канал двух сессий (создаётся при первом обращении).
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn direct_channel(
        &self,
        workspace_id: &str,
        a: &str,
        b: &str,
    ) -> Result<Channel, ChannelError> {
        if a == b {
            return Err(ChannelError::Rule(
                "нельзя отправить сообщение самому себе".to_owned(),
            ));
        }
        let (first, second) = if a < b { (a, b) } else { (b, a) };
        let name = format!("dm:{first}–{second}");
        self.create_channel(
            workspace_id,
            &name,
            ChannelKind::Direct,
            &[a.to_owned(), b.to_owned()],
        )
    }

    /// Отправить сообщение в канал: сначала durable-запись, затем доставка адресатам.
    ///
    /// # Errors
    ///
    /// [`ChannelError::RateLimited`] при превышении лимита, [`ChannelError::LoopDetected`]
    /// при срабатывании детектора, [`ChannelError::NotFound`] если канала нет.
    pub fn post_message(
        &self,
        channel_id: &str,
        from: &str,
        body: &str,
        refs: &[String],
    ) -> Result<Message, ChannelError> {
        self.post_typed_message(
            channel_id,
            from,
            body,
            refs,
            MessageKind::Message,
            serde_json::json!({}),
        )
    }

    /// Отправить типизированное сообщение: обычное, наряд или отчёт.
    ///
    /// # Errors
    ///
    /// Те же, что у [`ChannelStore::post_message`].
    pub fn post_typed_message(
        &self,
        channel_id: &str,
        from: &str,
        body: &str,
        refs: &[String],
        kind: MessageKind,
        payload: serde_json::Value,
    ) -> Result<Message, ChannelError> {
        self.post_message_full(
            channel_id,
            MessageDraft {
                from,
                body,
                refs,
                kind,
                payload,
                reply_to: None,
                expects_reply: false,
                deadline_ms: None,
            },
        )
    }

    /// Отправить сообщение с полями запроса-ответа: `reply_to`, ожидание ответа, дедлайн.
    ///
    /// Параметры упакованы в [`MessageDraft`], чтобы сигнатура не расползалась.
    ///
    /// Если сообщение отвечает на открытый вопрос (`reply_to`), вопрос закрывается, а ответ
    /// получает приоритет вопроса — иначе ответ может застрять в очереди под болтовнёй.
    ///
    /// # Errors
    ///
    /// Те же, что у [`ChannelStore::post_message`].
    pub fn post_message_full(
        &self,
        channel_id: &str,
        draft: MessageDraft<'_>,
    ) -> Result<Message, ChannelError> {
        let MessageDraft {
            from,
            body,
            refs,
            kind,
            payload,
            reply_to,
            expects_reply,
            deadline_ms,
        } = draft;
        if body.trim().is_empty() {
            return Err(ChannelError::Rule("пустое сообщение".to_owned()));
        }
        let connection = self.lock();
        let channel = self
            .get_channel(&connection, channel_id)?
            .ok_or_else(|| ChannelError::NotFound(channel_id.to_owned()))?;
        if channel.loop_blocked {
            return Err(ChannelError::LoopDetected {
                a: channel.members.first().cloned().unwrap_or_default(),
                b: channel.members.get(1).cloned().unwrap_or_default(),
            });
        }
        if !channel.members.contains(&from.to_owned()) {
            return Err(ChannelError::Rule(
                "отправитель не участник канала".to_owned(),
            ));
        }

        self.check_limits(&connection, channel_id, from)?;

        let seq: i64 = connection.query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM messages WHERE channel_id = ?1",
            params![channel_id],
            |row| row.get(0),
        )?;
        let is_answer = reply_to.is_some();
        let message = Message {
            id: format!("msg-{}-{}", now_ms(), suffix()),
            channel_id: channel_id.to_owned(),
            from: from.to_owned(),
            body: body.to_owned(),
            refs: refs.to_vec(),
            kind,
            payload: payload.clone(),
            reply_to: reply_to.map(str::to_owned),
            expects_reply,
            deadline_ms,
            seq,
            created_at_ms: now_ms(),
        };
        connection.execute(
            "INSERT INTO messages
                (id, channel_id, seq, from_member, body, refs, kind, payload,
                 reply_to, expects_reply, deadline_ms, created_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                message.id,
                message.channel_id,
                message.seq,
                message.from,
                message.body,
                serde_json::to_string(&message.refs).unwrap_or_default(),
                message.kind.as_str(),
                serde_json::to_string(&message.payload).unwrap_or_default(),
                message.reply_to,
                i64::from(message.expects_reply),
                message.deadline_ms,
                message.created_at_ms
            ],
        )?;
        let answer_priority = if is_answer {
            if let Some(question_id) = reply_to {
                self.close_question(&connection, question_id, &message.id)?;
            }
            PRIORITY_QUESTION
        } else if expects_reply {
            PRIORITY_QUESTION
        } else {
            default_priority(kind)
        };

        for member in &channel.members {
            if member == from {
                continue;
            }
            let next_position: i64 = connection.query_row(
                "SELECT COALESCE(MAX(position), 0) + 1 FROM deliveries WHERE recipient = ?1",
                params![member],
                |row| row.get(0),
            )?;
            connection.execute(
                "INSERT OR IGNORE INTO deliveries
                    (message_id, recipient, status, priority, position, updated_at_ms)
                 VALUES (?1, ?2, 'queued', ?3, ?4, ?5)",
                params![message.id, member, answer_priority, next_position, now_ms()],
            )?;
        }
        Ok(message)
    }

    /// Входящие получателя: сообщения со статусом `queued`.
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn inbox(&self, recipient: &str) -> Result<Vec<InboxItem>, ChannelError> {
        let connection = self.lock();
        let mut statement = connection.prepare(
            "SELECT m.id, m.channel_id, m.seq, m.from_member, m.body, m.refs, m.created_at_ms,
                    d.status, m.kind, m.payload, d.priority, d.position,
                    m.reply_to, m.expects_reply, m.deadline_ms
               FROM deliveries d JOIN messages m ON m.id = d.message_id
              WHERE d.recipient = ?1 AND d.status = 'queued'
              ORDER BY d.priority DESC, d.position ASC, m.created_at_ms",
        )?;
        let items = statement
            .query_map(params![recipient], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, String>(8)?,
                    row.get::<_, String>(9)?,
                    row.get::<_, i64>(10)?,
                    row.get::<_, i64>(11)?,
                    row.get::<_, Option<String>>(12)?,
                    row.get::<_, i64>(13)?,
                    row.get::<_, Option<i64>>(14)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(items
            .into_iter()
            .map(
                |(
                    id,
                    channel_id,
                    seq,
                    from,
                    body,
                    refs,
                    created_at_ms,
                    status,
                    kind,
                    payload,
                    row_priority,
                    row_position,
                    row_reply_to,
                    row_expects_reply,
                    row_deadline,
                )| {
                    InboxItem {
                        message: Message {
                            id,
                            channel_id,
                            from,
                            body,
                            refs: serde_json::from_str(&refs).unwrap_or_default(),
                            kind: MessageKind::parse(&kind),
                            payload: serde_json::from_str(&payload)
                                .unwrap_or(serde_json::Value::Null),
                            reply_to: row_reply_to,
                            expects_reply: row_expects_reply != 0,
                            deadline_ms: row_deadline,
                            seq,
                            created_at_ms,
                        },
                        status: match status.as_str() {
                            "delivered" => DeliveryStatus::Delivered,
                            "read" => DeliveryStatus::Read,
                            _ => DeliveryStatus::Queued,
                        },
                        priority: row_priority as i32,
                        position: row_position,
                    }
                },
            )
            .collect())
    }

    /// Очередь получателя без повторного захвата блокировки.
    fn inbox_inner(
        &self,
        connection: &Connection,
        recipient: &str,
    ) -> Result<Vec<InboxItem>, ChannelError> {
        let mut statement = connection.prepare(
            "SELECT m.id, m.channel_id, m.seq, m.from_member, m.body, m.refs, m.created_at_ms,
                    d.status, m.kind, m.payload, d.priority, d.position,
                    m.reply_to, m.expects_reply, m.deadline_ms
               FROM deliveries d JOIN messages m ON m.id = d.message_id
              WHERE d.recipient = ?1 AND d.status = 'queued'
              ORDER BY d.priority DESC, d.position ASC, m.created_at_ms",
        )?;
        let items = statement
            .query_map(params![recipient], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, String>(8)?,
                    row.get::<_, String>(9)?,
                    row.get::<_, i64>(10)?,
                    row.get::<_, i64>(11)?,
                    row.get::<_, Option<String>>(12)?,
                    row.get::<_, i64>(13)?,
                    row.get::<_, Option<i64>>(14)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(items
            .into_iter()
            .map(
                |(
                    id,
                    channel_id,
                    seq,
                    from,
                    body,
                    refs,
                    created_at_ms,
                    status,
                    kind,
                    payload,
                    row_priority,
                    row_position,
                    row_reply_to,
                    row_expects_reply,
                    row_deadline,
                )| InboxItem {
                    message: Message {
                        id,
                        channel_id,
                        from,
                        body,
                        refs: serde_json::from_str(&refs).unwrap_or_default(),
                        kind: MessageKind::parse(&kind),
                        payload: serde_json::from_str(&payload).unwrap_or(serde_json::Value::Null),
                        reply_to: row_reply_to,
                        expects_reply: row_expects_reply != 0,
                        deadline_ms: row_deadline,
                        seq,
                        created_at_ms,
                    },
                    status: match status.as_str() {
                        "delivered" => DeliveryStatus::Delivered,
                        "read" => DeliveryStatus::Read,
                        _ => DeliveryStatus::Queued,
                    },
                    priority: row_priority as i32,
                    position: row_position,
                },
            )
            .collect())
    }

    /// Открыть вопрос: сообщение помечается `expects_reply`, регистрируется дедлайн.
    ///
    /// # Errors
    ///
    /// Те же, что у [`ChannelStore::post_message_full`].
    pub fn ask(
        &self,
        channel_id: &str,
        from: &str,
        to: &str,
        body: &str,
        deadline_ms: Option<i64>,
    ) -> Result<Question, ChannelError> {
        // Блокировку не держим: post_message_full сам берёт её (иначе дедлок на std::sync::Mutex).
        let message = self.post_message_full(
            channel_id,
            MessageDraft {
                from,
                body,
                refs: &[],
                kind: MessageKind::Message,
                payload: serde_json::json!({ "question": true }),
                reply_to: None,
                expects_reply: true,
                deadline_ms,
            },
        )?;
        let connection = self.lock();
        let question = Question {
            id: format!("q-{}-{}", now_ms(), suffix()),
            channel_id: channel_id.to_owned(),
            message_id: message.id.clone(),
            from: from.to_owned(),
            to: to.to_owned(),
            status: QuestionStatus::Open,
            deadline_ms,
            answer_message_id: None,
            created_at_ms: now_ms(),
        };
        connection.execute(
            "INSERT INTO questions
                (id, channel_id, message_id, from_member, to_member, status, deadline_ms,
                 answer_message_id, created_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8)",
            params![
                question.id,
                question.channel_id,
                question.message_id,
                question.from,
                question.to,
                question.status.as_str(),
                question.deadline_ms,
                question.created_at_ms
            ],
        )?;
        Ok(question)
    }

    /// Ответить на вопрос: сообщение получает `reply_to`, вопрос закрывается.
    ///
    /// # Errors
    ///
    /// [`ChannelError::NotFound`], если вопроса нет; [`ChannelError::Rule`], если он уже закрыт.
    pub fn answer(
        &self,
        question_id: &str,
        from: &str,
        body: &str,
    ) -> Result<Question, ChannelError> {
        let question = {
            let connection = self.lock();
            self.get_question(&connection, question_id)?
                .ok_or_else(|| ChannelError::NotFound(question_id.to_owned()))?
        };
        if question.status != QuestionStatus::Open {
            return Err(ChannelError::Rule(format!(
                "вопрос {question_id} уже закрыт ({:?})",
                question.status
            )));
        }
        self.post_message_full(
            &question.channel_id,
            MessageDraft {
                from,
                body,
                refs: &[],
                kind: MessageKind::Message,
                payload: serde_json::json!({ "answer_to": question_id }),
                reply_to: Some(question_id),
                expects_reply: false,
                deadline_ms: None,
            },
        )?;
        let connection = self.lock();
        self.get_question(&connection, question_id)?
            .ok_or_else(|| ChannelError::NotFound(question_id.to_owned()))
    }

    /// Вопросы сессии (по умолчанию — открытые).
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn questions(&self, session: &str, only_open: bool) -> Result<Vec<Question>, ChannelError> {
        let connection = self.lock();
        let mut statement = connection.prepare(
            "SELECT id FROM questions
              WHERE (from_member = ?1 OR to_member = ?1) AND (?2 = 0 OR status = 'open')
              ORDER BY created_at_ms DESC",
        )?;
        let ids = statement
            .query_map(params![session, i64::from(only_open)], |row| {
                row.get::<_, String>(0)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut questions = Vec::new();
        for id in ids {
            if let Some(question) = self.get_question(&connection, &id)? {
                questions.push(question);
            }
        }
        Ok(questions)
    }

    /// Просрочить вопросы с истёкшим дедлайном. Возвращает просроченные.
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn expire_questions(&self, now: i64) -> Result<Vec<Question>, ChannelError> {
        let connection = self.lock();
        let mut statement = connection.prepare(
            "SELECT id FROM questions
              WHERE status = 'open' AND deadline_ms IS NOT NULL AND deadline_ms <= ?1",
        )?;
        let ids = statement
            .query_map(params![now], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(statement);
        let mut expired = Vec::new();
        for id in ids {
            connection.execute(
                "UPDATE questions SET status = 'timeout' WHERE id = ?1",
                params![id],
            )?;
            if let Some(question) = self.get_question(&connection, &id)? {
                expired.push(question);
            }
        }
        Ok(expired)
    }

    /// Закрыть вопрос ответом (внутреннее: вызывается при отправке ответа).
    fn close_question(
        &self,
        connection: &Connection,
        question_id: &str,
        answer_message_id: &str,
    ) -> Result<(), ChannelError> {
        connection.execute(
            "UPDATE questions SET status = 'answered', answer_message_id = ?1
              WHERE id = ?2 AND status = 'open'",
            params![answer_message_id, question_id],
        )?;
        Ok(())
    }

    fn get_question(
        &self,
        connection: &Connection,
        id: &str,
    ) -> Result<Option<Question>, ChannelError> {
        let row = connection
            .query_row(
                "SELECT id, channel_id, message_id, from_member, to_member, status,
                        deadline_ms, answer_message_id, created_at_ms
                   FROM questions WHERE id = ?1",
                params![id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, Option<i64>>(6)?,
                        row.get::<_, Option<String>>(7)?,
                        row.get::<_, i64>(8)?,
                    ))
                },
            )
            .optional()?;
        Ok(row.map(
            |(id, channel_id, message_id, from, to, status, deadline_ms, answer, created_at)| {
                Question {
                    id,
                    channel_id,
                    message_id,
                    from,
                    to,
                    status: QuestionStatus::parse(&status),
                    deadline_ms,
                    answer_message_id: answer,
                    created_at_ms: created_at,
                }
            },
        ))
    }

    /// Участники канала.
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn channel_members(&self, channel_id: &str) -> Result<Vec<String>, ChannelError> {
        let connection = self.lock();
        let mut statement = connection
            .prepare("SELECT member FROM members WHERE channel_id = ?1 ORDER BY member")?;
        let members = statement
            .query_map(params![channel_id], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(members)
    }

    /// Поставить приоритет доставке: чем больше, тем раньше сообщение в очереди получателя.
    ///
    /// # Errors
    ///
    /// [`ChannelError::NotFound`], если доставки нет.
    pub fn set_priority(
        &self,
        recipient: &str,
        message_id: &str,
        priority: i64,
    ) -> Result<(), ChannelError> {
        let connection = self.lock();
        let changed = connection.execute(
            "UPDATE deliveries SET priority = ?1, updated_at_ms = ?2
              WHERE message_id = ?3 AND recipient = ?4",
            params![priority, now_ms(), message_id, recipient],
        )?;
        if changed == 0 {
            return Err(ChannelError::NotFound(format!(
                "доставка {message_id} → {recipient}"
            )));
        }
        Ok(())
    }

    /// Переставить сообщение в очереди получателя: `position = 0` — в начало.
    ///
    /// Перестановка явная и меняет только позиции внутри очереди: приоритеты остаются как были.
    ///
    /// # Errors
    ///
    /// [`ChannelError::NotFound`], если сообщения нет в очереди получателя.
    pub fn reorder(
        &self,
        recipient: &str,
        message_id: &str,
        position: usize,
    ) -> Result<Vec<String>, ChannelError> {
        let connection = self.lock();
        let queued = self.inbox_inner(&connection, recipient)?;
        let mut ids: Vec<String> = queued.iter().map(|item| item.message.id.clone()).collect();
        if !ids.iter().any(|id| id == message_id) {
            return Err(ChannelError::NotFound(format!(
                "сообщения {message_id} нет в очереди {recipient}"
            )));
        }
        ids.retain(|id| id != message_id);
        let index = position.min(ids.len());
        ids.insert(index, message_id.to_owned());
        for (index, id) in ids.iter().enumerate() {
            connection.execute(
                "UPDATE deliveries SET position = ?1, updated_at_ms = ?2
                  WHERE message_id = ?3 AND recipient = ?4",
                params![index as i64, now_ms(), id, recipient],
            )?;
        }
        Ok(ids)
    }

    /// Подтвердить доставку/прочтение сообщения.
    ///
    /// # Errors
    ///
    /// [`ChannelError::NotFound`], если доставки нет.
    pub fn acknowledge(
        &self,
        message_id: &str,
        recipient: &str,
        status: DeliveryStatus,
    ) -> Result<(), ChannelError> {
        let connection = self.lock();
        let changed = connection.execute(
            "UPDATE deliveries SET status = ?1, updated_at_ms = ?2
              WHERE message_id = ?3 AND recipient = ?4",
            params![status.as_str(), now_ms(), message_id, recipient],
        )?;
        if changed == 0 {
            return Err(ChannelError::NotFound(format!(
                "доставка {message_id} → {recipient}"
            )));
        }
        Ok(())
    }

    /// Каналы воркспейса.
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn list_channels(&self, workspace_id: &str) -> Result<Vec<Channel>, ChannelError> {
        let connection = self.lock();
        let mut statement = connection
            .prepare("SELECT id FROM channels WHERE workspace_id = ?1 ORDER BY created_at_ms")?;
        let ids = statement
            .query_map(params![workspace_id], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut channels = Vec::new();
        for id in ids {
            if let Some(channel) = self.get_channel(&connection, &id)? {
                channels.push(channel);
            }
        }
        Ok(channels)
    }

    /// Сообщения канала начиная с `since`.
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn messages(
        &self,
        channel_id: &str,
        since: i64,
        limit: usize,
    ) -> Result<Vec<Message>, ChannelError> {
        let connection = self.lock();
        let mut statement = connection.prepare(
            "SELECT id, channel_id, seq, from_member, body, refs, created_at_ms, kind, payload,
                    reply_to, expects_reply, deadline_ms
               FROM messages WHERE channel_id = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3",
        )?;
        let messages = statement
            .query_map(params![channel_id, since, limit as i64], |row| {
                Ok(Message {
                    id: row.get(0)?,
                    channel_id: row.get(1)?,
                    seq: row.get(2)?,
                    from: row.get(3)?,
                    body: row.get(4)?,
                    refs: serde_json::from_str(&row.get::<_, String>(5)?).unwrap_or_default(),
                    created_at_ms: row.get(6)?,
                    kind: MessageKind::parse(&row.get::<_, String>(7)?),
                    payload: serde_json::from_str(&row.get::<_, String>(8)?)
                        .unwrap_or(serde_json::Value::Null),
                    reply_to: row.get::<_, Option<String>>(9)?,
                    expects_reply: row.get::<_, i64>(10)? != 0,
                    deadline_ms: row.get::<_, Option<i64>>(11)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(messages)
    }

    /// Проверить лимиты отправки и детектор петель.
    fn check_limits(
        &self,
        connection: &Connection,
        channel_id: &str,
        from: &str,
    ) -> Result<(), ChannelError> {
        let since = now_ms() - 60_000;
        let recent: i64 = connection.query_row(
            "SELECT COUNT(*) FROM messages WHERE channel_id = ?1 AND from_member = ?2
              AND created_at_ms > ?3",
            params![channel_id, from, since],
            |row| row.get(0),
        )?;
        if recent as usize >= MAX_MESSAGES_PER_MINUTE {
            return Err(ChannelError::RateLimited {
                retry_after_ms: 60_000,
            });
        }

        let window_start = now_ms() - LOOP_WINDOW_MS;
        let pair_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM messages WHERE channel_id = ?1 AND created_at_ms > ?2",
            params![channel_id, window_start],
            |row| row.get(0),
        )?;
        if pair_count as usize >= LOOP_THRESHOLD {
            connection.execute(
                "UPDATE channels SET loop_blocked = 1 WHERE id = ?1",
                params![channel_id],
            )?;
            return Err(ChannelError::LoopDetected {
                a: from.to_owned(),
                b: "channel".to_owned(),
            });
        }
        Ok(())
    }

    fn find_channel(
        &self,
        connection: &Connection,
        workspace_id: &str,
        name: &str,
    ) -> Result<Option<Channel>, ChannelError> {
        let id: Option<String> = connection
            .query_row(
                "SELECT id FROM channels WHERE workspace_id = ?1 AND name = ?2",
                params![workspace_id, name],
                |row| row.get(0),
            )
            .optional()?;
        match id {
            Some(id) => self.get_channel(connection, &id),
            None => Ok(None),
        }
    }

    fn get_channel(
        &self,
        connection: &Connection,
        id: &str,
    ) -> Result<Option<Channel>, ChannelError> {
        let row = connection
            .query_row(
                "SELECT id, workspace_id, name, kind, loop_blocked, created_at_ms
                   FROM channels WHERE id = ?1",
                params![id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, i64>(4)?,
                        row.get::<_, i64>(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((id, workspace_id, name, kind, loop_blocked, created_at_ms)) = row else {
            return Ok(None);
        };
        let mut statement = connection
            .prepare("SELECT member FROM members WHERE channel_id = ?1 ORDER BY member")?;
        let members = statement
            .query_map(params![id], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(Channel {
            id,
            workspace_id,
            name,
            kind: ChannelKind::parse(&kind)?,
            members,
            loop_blocked: loop_blocked != 0,
            created_at_ms,
        }))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Приоритет вопроса и ответа на него: выше наряда, потому что от ответа зависит чужой ход.
pub const PRIORITY_QUESTION: i64 = 200;

/// Приоритет по виду сообщения: наряд важнее отчёта, отчёт — важнее обычного сообщения.
fn default_priority(kind: MessageKind) -> i64 {
    match kind {
        MessageKind::Order => 100,
        MessageKind::Report => 50,
        MessageKind::Message => 0,
    }
}

/// Случайный суффикс.
fn suffix() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    COUNTER.fetch_add(1, Ordering::Relaxed)
}

/// Текущее время в миллисекундах UNIX.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> ChannelStore {
        ChannelStore::open_in_memory().expect("база")
    }

    #[tokio::test]
    async fn direct_channel_is_idempotent_and_delivers() {
        let store = store();
        let first = store
            .direct_channel("ws-1", "analyst", "manager")
            .expect("канал");
        let second = store
            .direct_channel("ws-1", "manager", "analyst")
            .expect("тот же канал");
        assert_eq!(first.id, second.id);
        assert_eq!(first.members.len(), 2);

        store
            .post_message(
                &first.id,
                "analyst",
                "готово к ревью",
                &["card:1".to_owned()],
            )
            .expect("сообщение");

        let inbox = store.inbox("manager").expect("входящие");
        assert_eq!(inbox.len(), 1);
        assert_eq!(inbox[0].message.body, "готово к ревью");
        assert_eq!(inbox[0].message.refs, vec!["card:1".to_owned()]);

        store
            .acknowledge(&inbox[0].message.id, "manager", DeliveryStatus::Delivered)
            .expect("подтверждение");
        assert!(store.inbox("manager").expect("входящие").is_empty());
    }

    #[tokio::test]
    async fn rate_limit_stops_storm() {
        let store = store();
        let channel = store.direct_channel("ws-1", "a", "b").expect("канал");
        for index in 0..MAX_MESSAGES_PER_MINUTE {
            store
                .post_message(&channel.id, "a", &format!("сообщение {index}"), &[])
                .expect("сообщение");
        }
        let error = store
            .post_message(&channel.id, "a", "ещё одно", &[])
            .expect_err("лимит");
        assert!(matches!(error, ChannelError::RateLimited { .. }));
    }

    #[tokio::test]
    async fn loop_detector_blocks_channel() {
        let store = store();
        let channel = store.direct_channel("ws-1", "a", "b").expect("канал");
        // Обходим лимит «на отправителя», чередуя отправителей: петля A→B→A.
        let mut blocked = false;
        for index in 0..LOOP_THRESHOLD + 10 {
            let from = if index % 2 == 0 { "a" } else { "b" };
            match store.post_message(&channel.id, from, "ping", &[]) {
                Ok(_) => {}
                Err(ChannelError::LoopDetected { .. }) => {
                    blocked = true;
                    break;
                }
                Err(other) => panic!("неожиданная ошибка: {other}"),
            }
        }
        assert!(blocked, "детектор петель должен сработать");
    }

    #[tokio::test]
    async fn unknown_channel_is_not_found() {
        let store = store();
        let error = store
            .post_message("ch-nope", "a", "текст", &[])
            .expect_err("нет канала");
        assert!(matches!(error, ChannelError::NotFound(_)));
    }
}

#[cfg(test)]
mod queue_tests {
    use super::*;

    fn store() -> ChannelStore {
        ChannelStore::open_in_memory().expect("база")
    }

    fn channel(store: &ChannelStore) -> Channel {
        store.direct_channel("ws-1", "a", "b").expect("канал")
    }

    #[test]
    fn priority_orders_inbox_before_position() {
        let store = store();
        let channel = channel(&store);
        let first = store
            .post_message(&channel.id, "a", "обычное", &[])
            .expect("сообщение");
        let order = store
            .post_typed_message(
                &channel.id,
                "a",
                "наряд",
                &[],
                MessageKind::Order,
                serde_json::json!({}),
            )
            .expect("наряд");
        let last_id = store
            .post_message(&channel.id, "a", "ещё обычное", &[])
            .expect("сообщение")
            .id;

        // Наряд по умолчанию важнее обычных сообщений, хотя пришёл вторым.
        let inbox = store.inbox("b").expect("очередь");
        assert_eq!(inbox[0].message.id, order.id);
        assert_eq!(inbox[0].priority, 100);
        assert_eq!(inbox[1].message.id, first.id);
        assert_eq!(inbox[2].message.id, last_id);
    }

    #[test]
    fn reorder_moves_message_to_top() {
        let store = store();
        let channel = channel(&store);
        let one = store
            .post_message(&channel.id, "a", "первое", &[])
            .expect("1");
        let two = store
            .post_message(&channel.id, "a", "второе", &[])
            .expect("2");
        let three = store
            .post_message(&channel.id, "a", "третье", &[])
            .expect("3");

        let order = store.reorder("b", &three.id, 0).expect("перестановка");
        assert_eq!(
            order,
            vec![three.id.clone(), one.id.clone(), two.id.clone()]
        );

        let inbox = store.inbox("b").expect("очередь");
        assert_eq!(inbox[0].message.id, three.id);
        assert_eq!(inbox[2].message.id, two.id);
    }

    #[test]
    fn set_priority_moves_message_up() {
        let store = store();
        let channel = channel(&store);
        let one = store
            .post_message(&channel.id, "a", "первое", &[])
            .expect("1");
        let two = store
            .post_message(&channel.id, "a", "второе", &[])
            .expect("2");

        store.set_priority("b", &two.id, 10).expect("приоритет");
        let inbox = store.inbox("b").expect("очередь");
        assert_eq!(inbox[0].message.id, two.id);
        assert_eq!(inbox[0].priority, 10);
        assert_eq!(inbox[1].message.id, one.id);
    }

    #[test]
    fn reorder_unknown_message_is_not_found() {
        let store = store();
        let channel = channel(&store);
        store
            .post_message(&channel.id, "a", "одно", &[])
            .expect("1");
        let error = store
            .reorder("b", "msg-nope", 0)
            .expect_err("нет сообщения");
        assert!(matches!(error, ChannelError::NotFound(_)));
    }
}

#[cfg(test)]
mod question_tests {
    use super::*;

    fn store() -> ChannelStore {
        ChannelStore::open_in_memory().expect("база")
    }

    #[test]
    fn ask_and_answer_closes_question() {
        let store = store();
        let channel = store.direct_channel("ws-1", "a", "b").expect("канал");
        let question = store
            .ask(
                &channel.id,
                "a",
                "b",
                "какой порт?",
                Some(now_ms() + 60_000),
            )
            .expect("вопрос");
        assert_eq!(question.status, QuestionStatus::Open);
        assert_eq!(store.questions("a", true).expect("вопросы").len(), 1);

        let answered = store.answer(&question.id, "b", "7822").expect("ответ");
        assert_eq!(answered.status, QuestionStatus::Answered);
        assert!(answered.answer_message_id.is_some());
        assert!(store.questions("a", true).expect("вопросы").is_empty());

        // Повторный ответ на закрытый вопрос — правило.
        assert!(matches!(
            store.answer(&question.id, "b", "ещё раз"),
            Err(ChannelError::Rule(_))
        ));
    }

    #[test]
    fn question_and_answer_get_high_priority() {
        let store = store();
        let channel = store.direct_channel("ws-1", "a", "b").expect("канал");
        store
            .post_message(&channel.id, "a", "болтовня", &[])
            .expect("1");
        let question = store
            .ask(&channel.id, "a", "b", "вопрос", None)
            .expect("вопрос");

        let inbox = store.inbox("b").expect("очередь");
        assert_eq!(inbox[0].message.id, question.message_id);
        assert_eq!(i64::from(inbox[0].priority), PRIORITY_QUESTION);
        assert!(inbox[0].message.expects_reply);
    }

    #[test]
    fn expired_question_becomes_timeout() {
        let store = store();
        let channel = store.direct_channel("ws-1", "a", "b").expect("канал");
        let question = store
            .ask(&channel.id, "a", "b", "срочно?", Some(now_ms() - 1))
            .expect("вопрос");

        let expired = store.expire_questions(now_ms()).expect("просрочка");
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].status, QuestionStatus::Timeout);
        assert_eq!(expired[0].id, question.id);
        assert!(store.expire_questions(now_ms()).expect("повтор").is_empty());
    }

    #[test]
    fn cancel_by_timeout_does_not_block_later_answer_flag() {
        let store = store();
        let channel = store.direct_channel("ws-1", "a", "b").expect("канал");
        let question = store
            .ask(&channel.id, "a", "b", "вопрос", Some(now_ms() - 1))
            .expect("вопрос");
        store.expire_questions(now_ms()).expect("просрочка");
        // Ответ после таймаута закрывать нечего — правило.
        assert!(matches!(
            store.answer(&question.id, "b", "поздно"),
            Err(ChannelError::Rule(_))
        ));
    }
}
