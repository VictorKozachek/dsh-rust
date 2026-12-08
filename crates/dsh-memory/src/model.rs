//! Модель памяти: записи, источники, запросы и результаты поиска (ADR-0003 §2).

use serde::{Deserialize, Serialize};

/// Вид записи.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    /// Документ, справка, пояснение.
    Doc,
    /// Принятое решение и его причины.
    Decision,
    /// Проверенный факт о проекте или окружении.
    Fact,
    /// Ответ на конкретный вопрос.
    Answer,
    /// Замечание о коде (почему так, а не иначе).
    CodeNote,
}

impl EntryKind {
    /// Строковое значение для хранения.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Doc => "doc",
            Self::Decision => "decision",
            Self::Fact => "fact",
            Self::Answer => "answer",
            Self::CodeNote => "code_note",
        }
    }

    /// Разобрать из строки базы.
    ///
    /// # Errors
    ///
    /// [`MemoryError::Corrupt`], если значение неизвестно.
    pub fn parse(value: &str) -> Result<Self, MemoryError> {
        match value {
            "doc" => Ok(Self::Doc),
            "decision" => Ok(Self::Decision),
            "fact" => Ok(Self::Fact),
            "answer" => Ok(Self::Answer),
            "code_note" => Ok(Self::CodeNote),
            other => Err(MemoryError::Corrupt(format!(
                "неизвестный вид записи: {other}"
            ))),
        }
    }
}

/// Статус записи.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryStatus {
    /// Черновик: пишет модель, доверять можно ограниченно.
    Draft,
    /// Подтверждена человеком, ревьюером или верификатором.
    Verified,
    /// Устарела: источник изменился или истёк TTL.
    Stale,
}

impl EntryStatus {
    /// Строковое значение для хранения.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Verified => "verified",
            Self::Stale => "stale",
        }
    }

    /// Разобрать из строки базы.
    ///
    /// # Errors
    ///
    /// [`MemoryError::Corrupt`], если значение неизвестно.
    pub fn parse(value: &str) -> Result<Self, MemoryError> {
        match value {
            "draft" => Ok(Self::Draft),
            "verified" => Ok(Self::Verified),
            "stale" => Ok(Self::Stale),
            other => Err(MemoryError::Corrupt(format!(
                "неизвестный статус записи: {other}"
            ))),
        }
    }
}

/// Класс записи (для группировки и TTL).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryClass {
    /// Знания о карточках и задачах.
    Cards,
    /// Факты об окружении и проекте.
    Facts,
    /// Решения.
    Decisions,
}

impl EntryClass {
    /// Строковое значение для хранения.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cards => "cards",
            Self::Facts => "facts",
            Self::Decisions => "decisions",
        }
    }

    /// Разобрать из строки базы.
    ///
    /// # Errors
    ///
    /// [`MemoryError::Corrupt`], если значение неизвестно.
    pub fn parse(value: &str) -> Result<Self, MemoryError> {
        match value {
            "cards" => Ok(Self::Cards),
            "facts" => Ok(Self::Facts),
            "decisions" => Ok(Self::Decisions),
            other => Err(MemoryError::Corrupt(format!(
                "неизвестный класс записи: {other}"
            ))),
        }
    }
}

/// Провенанс: откуда взялся факт.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntrySource {
    /// Путь к файлу (относительно воркспейса).
    pub path: String,
    /// Ссылка внутри источника: коммит, URL, идентификатор.
    #[serde(default)]
    pub reference: Option<String>,
}

impl EntrySource {
    /// Источник по пути без уточнения.
    #[must_use]
    pub fn path(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            reference: None,
        }
    }
}

/// Запись памяти.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryEntry {
    /// Идентификатор.
    pub id: String,
    /// Пространство имён (воркспейс или `shared`).
    pub namespace: String,
    /// Вид записи.
    pub kind: EntryKind,
    /// Заголовок.
    pub title: String,
    /// Текст.
    pub text: String,
    /// Статус.
    pub status: EntryStatus,
    /// Уверенность 0..1.
    pub confidence: f32,
    /// Класс.
    pub class: EntryClass,
    /// Кто записал: `model`, `human`, `indexer`.
    pub author: String,
    /// Кто подтвердил (обязателен для `Verified`).
    pub verified_by: Option<String>,
    /// Когда подтвердил, ms UNIX.
    pub verified_at_ms: Option<i64>,
    /// Кем вытеснена (если есть более свежая запись).
    pub superseded_by: Option<String>,
    /// Причина устаревания.
    pub stale_reason: Option<String>,
    /// Время создания, ms UNIX.
    pub created_at_ms: i64,
    /// Время обновления, ms UNIX.
    pub updated_at_ms: i64,
    /// Хеш содержимого (дедупликация).
    pub hash: String,
    /// Источники.
    pub sources: Vec<EntrySource>,
}

/// Запрос к памяти на запись.
#[derive(Debug, Clone)]
pub struct NewEntry {
    /// Пространство имён.
    pub namespace: String,
    /// Вид.
    pub kind: EntryKind,
    /// Заголовок.
    pub title: String,
    /// Текст.
    pub text: String,
    /// Класс.
    pub class: EntryClass,
    /// Автор.
    pub author: String,
    /// Уверенность.
    pub confidence: f32,
    /// Источники.
    pub sources: Vec<EntrySource>,
}

/// Параметры поиска.
#[derive(Debug, Clone, Default)]
pub struct SearchQuery {
    /// Текст запроса.
    pub query: String,
    /// Пространства имён; пусто — текущее и `shared`.
    pub namespaces: Vec<String>,
    /// Виды записей; пусто — все.
    pub kinds: Vec<EntryKind>,
    /// Сколько результатов вернуть.
    pub limit: usize,
    /// Включать черновики.
    pub include_drafts: bool,
}

/// Результат поиска.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchHit {
    /// Запись.
    pub entry: MemoryEntry,
    /// Сниппет с подсветкой.
    pub snippet: String,
    /// Оценка релевантности (больше — лучше).
    pub score: f64,
}

/// Ошибка памяти.
#[derive(Debug, thiserror::Error)]
pub enum MemoryError {
    /// Ошибка SQLite.
    #[error("ошибка базы памяти: {0}")]
    Database(#[from] rusqlite::Error),
    /// Ошибка JSON.
    #[error("ошибка JSON: {0}")]
    Serde(#[from] serde_json::Error),
    /// Данные повреждены.
    #[error("данные памяти повреждены: {0}")]
    Corrupt(String),
    /// Некорректный запрос.
    #[error("некорректная запись памяти: {0}")]
    Invalid(String),
    /// Запись не найдена.
    #[error("запись памяти не найдена: {0}")]
    NotFound(String),
    /// Ошибка ввода-вывода.
    #[error("ошибка ввода-вывода: {0}")]
    Io(#[from] std::io::Error),
}
