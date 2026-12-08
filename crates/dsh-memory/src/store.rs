//! Хранилище памяти на SQLite + FTS5 (ADR-0003 §2–4).
//!
//! Схема: `entries` (записи), `sources` (провенанс), `entries_fts` (полнотекстовый индекс,
//! синхронизируется триггерами). Дедупликация — по `UNIQUE(namespace, hash)`, где хеш считается
//! от `kind|title|text`. `stale`-записи в поиск не попадают, но остаются в базе.

use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use sha2::{Digest, Sha256};

use crate::model::{
    EntryClass, EntryKind, EntrySource, EntryStatus, MemoryEntry, MemoryError, NewEntry, SearchHit,
    SearchQuery,
};

/// Схема базы. Выполняется при открытии; идемпотентна.
const SCHEMA: &str = r#"
PRAGMA journal_mode = WAL;

CREATE TABLE IF NOT EXISTS entries (
    rowid INTEGER PRIMARY KEY,
    id TEXT UNIQUE NOT NULL,
    namespace TEXT NOT NULL,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    text TEXT NOT NULL,
    status TEXT NOT NULL,
    confidence REAL NOT NULL,
    class TEXT NOT NULL,
    author TEXT NOT NULL,
    verified_by TEXT,
    verified_at_ms INTEGER,
    superseded_by TEXT,
    stale_reason TEXT,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    hash TEXT NOT NULL,
    UNIQUE(namespace, hash)
);

CREATE TABLE IF NOT EXISTS sources (
    entry_id TEXT NOT NULL,
    path TEXT NOT NULL,
    reference TEXT,
    UNIQUE(entry_id, path, reference)
);

CREATE VIRTUAL TABLE IF NOT EXISTS entries_fts USING fts5(
    title, text,
    content='entries',
    content_rowid='rowid',
    tokenize='unicode61'
);

CREATE TRIGGER IF NOT EXISTS entries_ai AFTER INSERT ON entries BEGIN
    INSERT INTO entries_fts(rowid, title, text) VALUES (new.rowid, new.title, new.text);
END;

CREATE TRIGGER IF NOT EXISTS entries_ad AFTER DELETE ON entries BEGIN
    INSERT INTO entries_fts(entries_fts, rowid, title, text) VALUES ('delete', old.rowid, old.title, old.text);
END;

CREATE TRIGGER IF NOT EXISTS entries_au AFTER UPDATE ON entries BEGIN
    INSERT INTO entries_fts(entries_fts, rowid, title, text) VALUES ('delete', old.rowid, old.title, old.text);
    INSERT INTO entries_fts(rowid, title, text) VALUES (new.rowid, new.title, new.text);
END;
"#;

/// Сводка по памяти.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct MemoryStats {
    /// Всего записей.
    pub total: usize,
    /// Черновиков.
    pub drafts: usize,
    /// Подтверждённых.
    pub verified: usize,
    /// Устаревших.
    pub stale: usize,
}

/// Хранилище памяти.
pub struct MemoryStore {
    conn: Mutex<Connection>,
}

impl std::fmt::Debug for MemoryStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemoryStore").finish_non_exhaustive()
    }
}

impl MemoryStore {
    /// Открыть базу по пути (создаёт файл и схему при необходимости).
    ///
    /// # Errors
    ///
    /// Ошибки SQLite или создания каталога.
    pub fn open(path: &Path) -> Result<Self, MemoryError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let connection = Connection::open(path)?;
        Self::from_connection(connection)
    }

    /// Открыть в памяти (для тестов).
    ///
    /// # Errors
    ///
    /// Ошибки SQLite.
    pub fn open_in_memory() -> Result<Self, MemoryError> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    /// Настроить соединение и создать схему.
    fn from_connection(connection: Connection) -> Result<Self, MemoryError> {
        connection.execute_batch(SCHEMA)?;
        Ok(Self {
            conn: Mutex::new(connection),
        })
    }

    /// Записать заметку. Повтор с тем же `(namespace, hash)` не создаёт дубль:
    /// обновляются источники и время изменения.
    ///
    /// # Errors
    ///
    /// [`MemoryError::Invalid`], если не заполнены обязательные поля.
    pub fn write(&self, entry: NewEntry) -> Result<(MemoryEntry, bool), MemoryError> {
        validate_new(&entry)?;
        let hash = content_hash(&entry.kind, &entry.title, &entry.text);
        let connection = self.lock();

        if let Some(existing) = find_by_hash(&connection, &entry.namespace, &hash)? {
            for source in &entry.sources {
                insert_source(&connection, &existing.id, source)?;
            }
            connection.execute(
                "UPDATE entries SET updated_at_ms = ?1 WHERE id = ?2",
                params![now_ms(), existing.id],
            )?;
            let refreshed = load_entry(&connection, &existing.id)?
                .ok_or_else(|| MemoryError::NotFound(existing.id.clone()))?;
            return Ok((refreshed, false));
        }

        let id = format!("mem-{}-{}", now_ms(), random_suffix());
        let created_at = now_ms();
        connection.execute(
            "INSERT INTO entries (
                id, namespace, kind, title, text, status, confidence, class, author,
                verified_by, verified_at_ms, superseded_by, stale_reason,
                created_at_ms, updated_at_ms, hash
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, NULL, NULL, NULL, ?10, ?10, ?11)",
            params![
                id,
                entry.namespace,
                entry.kind.as_str(),
                entry.title,
                entry.text,
                EntryStatus::Draft.as_str(),
                entry.confidence.clamp(0.0, 1.0),
                entry.class.as_str(),
                entry.author,
                created_at,
                hash,
            ],
        )?;
        for source in &entry.sources {
            insert_source(&connection, &id, source)?;
        }

        let stored =
            load_entry(&connection, &id)?.ok_or_else(|| MemoryError::NotFound(id.clone()))?;
        Ok((stored, true))
    }

    /// Запись по идентификатору.
    ///
    /// # Errors
    ///
    /// Ошибки SQLite.
    pub fn get(&self, id: &str) -> Result<Option<MemoryEntry>, MemoryError> {
        let connection = self.lock();
        load_entry(&connection, id)
    }

    /// Подтвердить запись. Требуется провенанс, а модель не может подтверждать сама себя.
    ///
    /// # Errors
    ///
    /// [`MemoryError::NotFound`] или [`MemoryError::Invalid`].
    pub fn verify(&self, id: &str, verified_by: &str) -> Result<MemoryEntry, MemoryError> {
        if verified_by.trim().is_empty() {
            return Err(MemoryError::Invalid(
                "нужно указать, кто верифицирует".to_owned(),
            ));
        }
        let connection = self.lock();
        let entry =
            load_entry(&connection, id)?.ok_or_else(|| MemoryError::NotFound(id.to_owned()))?;
        if entry.sources.is_empty() {
            return Err(MemoryError::Invalid(
                "запись без источников нельзя верифицировать".to_owned(),
            ));
        }
        if entry.author == "model" && verified_by.starts_with("model") {
            return Err(MemoryError::Invalid(
                "модель не может верифицировать собственные записи".to_owned(),
            ));
        }
        connection.execute(
            "UPDATE entries
                SET status = ?1, verified_by = ?2, verified_at_ms = ?3, updated_at_ms = ?3
              WHERE id = ?4",
            params![EntryStatus::Verified.as_str(), verified_by, now_ms(), id],
        )?;
        load_entry(&connection, id)?.ok_or_else(|| MemoryError::NotFound(id.to_owned()))
    }

    /// Пометить запись устаревшей.
    ///
    /// # Errors
    ///
    /// [`MemoryError::NotFound`].
    pub fn invalidate(&self, id: &str, reason: &str) -> Result<MemoryEntry, MemoryError> {
        let connection = self.lock();
        connection.execute(
            "UPDATE entries SET status = ?1, stale_reason = ?2, updated_at_ms = ?3 WHERE id = ?4",
            params![EntryStatus::Stale.as_str(), reason, now_ms(), id],
        )?;
        load_entry(&connection, id)?.ok_or_else(|| MemoryError::NotFound(id.to_owned()))
    }

    /// Поиск по FTS5 с фильтрами.
    ///
    /// # Errors
    ///
    /// Ошибки SQLite.
    pub fn search(&self, query: &SearchQuery) -> Result<Vec<SearchHit>, MemoryError> {
        let connection = self.lock();
        let limit = if query.limit == 0 {
            10
        } else {
            query.limit.min(100)
        };
        let Some(match_expression) = fts_query(&query.query) else {
            return Ok(Vec::new());
        };

        let mut sql = String::from(
            "SELECT e.id, -bm25(entries_fts) AS score, snippet(entries_fts, 1, '<b>', '</b>', '…', 16)
               FROM entries_fts
               JOIN entries e ON e.rowid = entries_fts.rowid
              WHERE entries_fts MATCH ?1
                AND e.status != 'stale'
                AND e.superseded_by IS NULL",
        );
        let mut values: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(match_expression)];

        if !query.include_drafts {
            sql.push_str(" AND e.status = 'verified'");
        }
        if !query.namespaces.is_empty() {
            let placeholders = placeholders(query.namespaces.len(), values.len() + 1);
            sql.push_str(&format!(" AND e.namespace IN ({placeholders})"));
            for namespace in &query.namespaces {
                values.push(Box::new(namespace.clone()));
            }
        }
        if !query.kinds.is_empty() {
            let placeholders = placeholders(query.kinds.len(), values.len() + 1);
            sql.push_str(&format!(" AND e.kind IN ({placeholders})"));
            for kind in &query.kinds {
                values.push(Box::new(kind.as_str().to_owned()));
            }
        }
        sql.push_str(" ORDER BY score DESC LIMIT ?");
        values.push(Box::new(limit as i64));

        let mut statement = connection.prepare(&sql)?;
        let mut rows =
            statement.query(params_from_iter(values.iter().map(|value| value.as_ref())))?;
        let mut hits = Vec::new();
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let score: f64 = row.get(1)?;
            let snippet: String = row.get(2)?;
            if let Some(entry) = load_entry(&connection, &id)? {
                hits.push(SearchHit {
                    entry,
                    snippet,
                    score,
                });
            }
        }
        Ok(hits)
    }

    /// Пометить устаревшие записи по TTL (ADR-0003 §4).
    ///
    /// Возвращает число записей, переведённых в `stale`. TTL зависит от вида записи:
    /// решения живут дольше, заметки о коде — меньше.
    ///
    /// # Errors
    ///
    /// Ошибки SQLite.
    pub fn expire_by_ttl(&self) -> Result<usize, MemoryError> {
        let connection = self.lock();
        let now = now_ms();
        let mut expired = 0usize;
        for (kind, ttl_ms) in ttl_table() {
            expired += connection.execute(
                "UPDATE entries
                    SET status = 'stale', stale_reason = 'ttl', updated_at_ms = ?1
                  WHERE kind = ?2 AND status != 'stale' AND updated_at_ms < ?3",
                params![now, kind, now - ttl_ms],
            )?;
        }
        Ok(expired)
    }

    /// Продвинуть подтверждённую запись в общий слой `shared` (ADR-0003 §3).
    ///
    /// Разрешено только для `fact`/`decision` в статусе `verified`: в общий слой не попадают
    /// черновики, документы и код.
    ///
    /// # Errors
    ///
    /// [`MemoryError::Invalid`], если запись не подходит; [`MemoryError::NotFound`].
    pub fn promote_to_shared(&self, id: &str) -> Result<MemoryEntry, MemoryError> {
        let connection = self.lock();
        let entry =
            load_entry(&connection, id)?.ok_or_else(|| MemoryError::NotFound(id.to_owned()))?;

        if entry.namespace == "shared" {
            return Ok(entry);
        }
        if entry.status != EntryStatus::Verified {
            return Err(MemoryError::Invalid(
                "в общий слой можно продвигать только подтверждённые записи".to_owned(),
            ));
        }
        if !matches!(entry.kind, EntryKind::Fact | EntryKind::Decision) {
            return Err(MemoryError::Invalid(
                "в общий слой попадают только факты и решения".to_owned(),
            ));
        }

        let hash = content_hash(&entry.kind, &entry.title, &entry.text);
        if let Some(existing) = find_by_hash(&connection, "shared", &hash)? {
            return Ok(existing);
        }

        let id = format!("mem-{}-{}", now_ms(), random_suffix());
        connection.execute(
            "INSERT INTO entries (
                id, namespace, kind, title, text, status, confidence, class, author,
                verified_by, verified_at_ms, superseded_by, stale_reason,
                created_at_ms, updated_at_ms, hash
             ) VALUES (?1, 'shared', ?2, ?3, ?4, 'verified', ?5, ?6, ?7, ?8, ?9, NULL, NULL, ?10, ?10, ?11)",
            params![
                id,
                entry.kind.as_str(),
                entry.title,
                entry.text,
                entry.confidence,
                entry.class.as_str(),
                entry.author,
                entry.verified_by,
                entry.verified_at_ms,
                now_ms(),
                hash,
            ],
        )?;
        for source in &entry.sources {
            insert_source(&connection, &id, source)?;
        }
        load_entry(&connection, &id)?.ok_or_else(|| MemoryError::NotFound(id))
    }

    /// Сводка по записям.
    ///
    /// # Errors
    ///
    /// Ошибки SQLite.
    pub fn stats(&self) -> Result<MemoryStats, MemoryError> {
        let connection = self.lock();
        let mut stats = MemoryStats::default();
        let mut statement =
            connection.prepare("SELECT status, COUNT(*) FROM entries GROUP BY status")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let status: String = row.get(0)?;
            let count: i64 = row.get(1)?;
            let count = count as usize;
            stats.total += count;
            match status.as_str() {
                "draft" => stats.drafts = count,
                "verified" => stats.verified = count,
                "stale" => stats.stale = count,
                _ => {}
            }
        }
        Ok(stats)
    }

    /// Взять блокировку соединения.
    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Проверить обязательные поля записи.
fn validate_new(entry: &NewEntry) -> Result<(), MemoryError> {
    if entry.namespace.trim().is_empty() {
        return Err(MemoryError::Invalid("пустое пространство имён".to_owned()));
    }
    if entry.title.trim().is_empty() {
        return Err(MemoryError::Invalid("пустой заголовок".to_owned()));
    }
    if entry.text.trim().is_empty() {
        return Err(MemoryError::Invalid("пустой текст".to_owned()));
    }
    if !(0.0..=1.0).contains(&entry.confidence) {
        return Err(MemoryError::Invalid(format!(
            "уверенность {} вне диапазона 0..1",
            entry.confidence
        )));
    }
    if entry.author == "model" && entry.confidence > 0.6 {
        return Err(MemoryError::Invalid(
            "модель не может заявлять уверенность выше 0.6".to_owned(),
        ));
    }
    Ok(())
}

/// Хеш содержимого записи.
fn content_hash(kind: &EntryKind, title: &str, text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(kind.as_str().as_bytes());
    hasher.update(b"|");
    hasher.update(title.trim().as_bytes());
    hasher.update(b"|");
    hasher.update(text.trim().as_bytes());
    hex::encode(hasher.finalize())
}

/// Найти запись по хешу в пространстве имён.
fn find_by_hash(
    connection: &Connection,
    namespace: &str,
    hash: &str,
) -> Result<Option<MemoryEntry>, MemoryError> {
    let id: Option<String> = connection
        .query_row(
            "SELECT id FROM entries WHERE namespace = ?1 AND hash = ?2",
            params![namespace, hash],
            |row| row.get(0),
        )
        .optional()?;
    match id {
        Some(id) => load_entry(connection, &id),
        None => Ok(None),
    }
}

/// Добавить источник (идемпотентно).
fn insert_source(
    connection: &Connection,
    entry_id: &str,
    source: &EntrySource,
) -> Result<(), MemoryError> {
    // Пустая строка вместо NULL: SQLite считает NULL-ы различными в UNIQUE-индексе,
    // и повторный источник без ссылки превратился бы в дубль.
    let reference = source.reference.clone().unwrap_or_default();
    connection.execute(
        "INSERT OR IGNORE INTO sources (entry_id, path, reference) VALUES (?1, ?2, ?3)",
        params![entry_id, source.path, reference],
    )?;
    Ok(())
}

/// Загрузить запись с источниками.
fn load_entry(connection: &Connection, id: &str) -> Result<Option<MemoryEntry>, MemoryError> {
    let row = connection
        .query_row(
            "SELECT id, namespace, kind, title, text, status, confidence, class, author,
                    verified_by, verified_at_ms, superseded_by, stale_reason,
                    created_at_ms, updated_at_ms, hash
               FROM entries WHERE id = ?1",
            params![id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, f64>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, String>(8)?,
                    row.get::<_, Option<String>>(9)?,
                    row.get::<_, Option<i64>>(10)?,
                    row.get::<_, Option<String>>(11)?,
                    row.get::<_, Option<String>>(12)?,
                    row.get::<_, i64>(13)?,
                    row.get::<_, i64>(14)?,
                    row.get::<_, String>(15)?,
                ))
            },
        )
        .optional()?;

    let Some((
        id,
        namespace,
        kind,
        title,
        text,
        status,
        confidence,
        class,
        author,
        verified_by,
        verified_at_ms,
        superseded_by,
        stale_reason,
        created_at_ms,
        updated_at_ms,
        hash,
    )) = row
    else {
        return Ok(None);
    };

    let mut statement = connection
        .prepare("SELECT path, reference FROM sources WHERE entry_id = ?1 ORDER BY path")?;
    let sources = statement
        .query_map(params![id], |row| {
            let reference: String = row.get(1)?;
            Ok(EntrySource {
                path: row.get(0)?,
                reference: if reference.is_empty() {
                    None
                } else {
                    Some(reference)
                },
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(Some(MemoryEntry {
        id,
        namespace,
        kind: EntryKind::parse(&kind)?,
        title,
        text,
        status: EntryStatus::parse(&status)?,
        confidence: confidence as f32,
        class: EntryClass::parse(&class)?,
        author,
        verified_by,
        verified_at_ms,
        superseded_by,
        stale_reason,
        created_at_ms,
        updated_at_ms,
        hash,
        sources,
    }))
}

/// Срок жизни записей по видам (в миллисекундах).
fn ttl_table() -> [(&'static str, i64); 5] {
    const DAY: i64 = 24 * 60 * 60 * 1000;
    [
        ("decision", 180 * DAY),
        ("fact", 60 * DAY),
        ("answer", 30 * DAY),
        ("code_note", 21 * DAY),
        ("doc", 21 * DAY),
    ]
}

/// Построить FTS-запрос из пользовательского текста: только буквы и цифры, по OR.
fn fts_query(input: &str) -> Option<String> {
    let tokens: Vec<String> = input
        .split(|character: char| !character.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(|token| format!("\"{token}\""))
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" OR "))
    }
}

/// Список placeholders `?N, ?N+1, …` для IN-списка.
fn placeholders(count: usize, start: usize) -> String {
    (0..count)
        .map(|offset| format!("?{}", start + offset))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Случайный суффикс идентификатора (время + счётчик процесса).
fn random_suffix() -> u64 {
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

    fn new_entry(kind: EntryKind, title: &str, text: &str) -> NewEntry {
        NewEntry {
            namespace: "ws-1".to_owned(),
            kind,
            title: title.to_owned(),
            text: text.to_owned(),
            class: EntryClass::Facts,
            author: "model".to_owned(),
            confidence: 0.5,
            sources: vec![EntrySource::path("docs/README.md")],
        }
    }

    #[test]
    fn write_search_and_dedupe() {
        let store = MemoryStore::open_in_memory().expect("база");
        let (entry, created) = store
            .write(new_entry(
                EntryKind::Fact,
                "Порт демона",
                "Демон слушает 7822 по умолчанию",
            ))
            .expect("запись");
        assert!(created);
        assert_eq!(entry.status, EntryStatus::Draft);

        // Тот же текст — дубль не создаётся, источники дополняются.
        let mut duplicate = new_entry(
            EntryKind::Fact,
            "Порт демона",
            "Демон слушает 7822 по умолчанию",
        );
        duplicate
            .sources
            .push(EntrySource::path("docs/architecture.md"));
        let (again, created_again) = store.write(duplicate).expect("повтор");
        assert!(!created_again);
        assert_eq!(again.id, entry.id);
        assert_eq!(again.sources.len(), 2);

        let hits = store
            .search(&SearchQuery {
                query: "демон порт".to_owned(),
                include_drafts: true,
                ..SearchQuery::default()
            })
            .expect("поиск");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].entry.id, entry.id);
    }

    #[test]
    fn verified_entries_are_found_by_default() {
        let store = MemoryStore::open_in_memory().expect("база");
        let (entry, _) = store
            .write(new_entry(
                EntryKind::Decision,
                "Выбор хранилища",
                "Используем SQLite с FTS5",
            ))
            .expect("запись");

        // Черновик по умолчанию не находится.
        let drafts_off = store
            .search(&SearchQuery {
                query: "SQLite".to_owned(),
                ..SearchQuery::default()
            })
            .expect("поиск");
        assert!(drafts_off.is_empty());

        store.verify(&entry.id, "human:owner").expect("верификация");
        let found = store
            .search(&SearchQuery {
                query: "SQLite".to_owned(),
                ..SearchQuery::default()
            })
            .expect("поиск");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].entry.status, EntryStatus::Verified);
        assert_eq!(found[0].entry.verified_by.as_deref(), Some("human:owner"));
    }

    #[test]
    fn verify_requires_sources_and_stores_audit() {
        let store = MemoryStore::open_in_memory().expect("база");
        let mut no_sources = new_entry(EntryKind::Fact, "Без источника", "пустота");
        no_sources.sources.clear();
        let (entry, _) = store.write(no_sources).expect("запись");

        let error = store
            .verify(&entry.id, "reviewer:alice")
            .expect_err("без источников нельзя");
        assert!(matches!(error, MemoryError::Invalid(_)));

        let mut with_sources = new_entry(EntryKind::Fact, "С источником", "факт");
        with_sources.sources = vec![EntrySource::path("a.rs")];
        let (entry, _) = store.write(with_sources).expect("запись");
        let verified = store.verify(&entry.id, "reviewer:alice").expect("verify");
        assert_eq!(verified.verified_by.as_deref(), Some("reviewer:alice"));
        assert!(verified.verified_at_ms.is_some());
    }

    #[test]
    fn stale_entries_disappear_from_search() {
        let store = MemoryStore::open_in_memory().expect("база");
        let (entry, _) = store
            .write(new_entry(
                EntryKind::Fact,
                "Устаревший факт",
                "старое значение",
            ))
            .expect("запись");
        store.verify(&entry.id, "human:owner").expect("verify");
        store
            .invalidate(&entry.id, "источник изменился")
            .expect("инвалидация");

        let hits = store
            .search(&SearchQuery {
                query: "старое".to_owned(),
                include_drafts: true,
                ..SearchQuery::default()
            })
            .expect("поиск");
        assert!(hits.is_empty());

        let stats = store.stats().expect("статистика");
        assert_eq!(stats.stale, 1);
    }

    #[test]
    fn model_confidence_is_capped() {
        let store = MemoryStore::open_in_memory().expect("база");
        let mut entry = new_entry(EntryKind::Fact, "Слишком уверенно", "текст");
        entry.confidence = 0.95;
        assert!(matches!(store.write(entry), Err(MemoryError::Invalid(_))));
    }

    #[test]
    fn namespace_filter_is_applied() {
        let store = MemoryStore::open_in_memory().expect("база");
        let mut first = new_entry(EntryKind::Fact, "Первый", "общий текст");
        first.namespace = "ws-1".to_owned();
        let mut second = new_entry(EntryKind::Fact, "Второй", "общий текст");
        second.namespace = "ws-2".to_owned();
        store.write(first).expect("первый");
        store.write(second).expect("второй");

        let hits = store
            .search(&SearchQuery {
                query: "общий".to_owned(),
                namespaces: vec!["ws-2".to_owned()],
                include_drafts: true,
                ..SearchQuery::default()
            })
            .expect("поиск");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].entry.namespace, "ws-2");
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;
    use crate::model::{EntryClass, EntryKind, EntrySource, NewEntry};

    fn new_entry_row(namespace: &str, kind: EntryKind, title: &str) -> NewEntry {
        NewEntry {
            namespace: namespace.to_owned(),
            kind,
            title: title.to_owned(),
            text: format!("текст {title}"),
            class: EntryClass::Facts,
            author: "model".to_owned(),
            confidence: 0.5,
            sources: vec![EntrySource::path("docs/a.md")],
        }
    }

    #[test]
    fn expire_by_ttl_marks_old_entries_stale() {
        let store = MemoryStore::open_in_memory().expect("база");
        let (entry, _) = store
            .write(new_entry_row("ws-1", EntryKind::CodeNote, "заметка"))
            .expect("запись");

        // Свежая запись не истекает.
        assert_eq!(store.expire_by_ttl().expect("ttl"), 0);

        // Состарим запись на 30 дней (TTL заметки к коду — 21 день).
        let old = now_ms() - 30 * 24 * 60 * 60 * 1000;
        store
            .lock()
            .execute(
                "UPDATE entries SET updated_at_ms = ?1 WHERE id = ?2",
                params![old, entry.id],
            )
            .expect("состаривание");

        assert_eq!(store.expire_by_ttl().expect("ttl"), 1);
        let stored = store.get(&entry.id).expect("чтение").expect("есть");
        assert_eq!(stored.status, EntryStatus::Stale);
        assert_eq!(stored.stale_reason.as_deref(), Some("ttl"));
    }

    #[test]
    fn promote_moves_verified_fact_to_shared() {
        let store = MemoryStore::open_in_memory().expect("база");
        let (entry, _) = store
            .write(new_entry_row("ws-1", EntryKind::Fact, "факт"))
            .expect("запись");

        // Черновик продвигать нельзя.
        assert!(matches!(
            store.promote_to_shared(&entry.id),
            Err(MemoryError::Invalid(_))
        ));

        store.verify(&entry.id, "human:owner").expect("verify");
        let promoted = store.promote_to_shared(&entry.id).expect("продвижение");
        assert_eq!(promoted.namespace, "shared");
        assert_eq!(promoted.status, EntryStatus::Verified);
        assert_eq!(promoted.verified_by.as_deref(), Some("human:owner"));

        // Повтор не создаёт дубль.
        let again = store.promote_to_shared(&entry.id).expect("повтор");
        assert_eq!(again.id, promoted.id);

        // Заметка о коде в общий слой не попадает.
        let (note, _) = store
            .write(new_entry_row("ws-1", EntryKind::CodeNote, "заметка"))
            .expect("запись");
        store.verify(&note.id, "human:owner").expect("verify");
        assert!(matches!(
            store.promote_to_shared(&note.id),
            Err(MemoryError::Invalid(_))
        ));
    }
}
