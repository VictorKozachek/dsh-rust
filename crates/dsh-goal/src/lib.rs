//! Цели: версии, утверждение, план и старт работы (ADR-0017).
//!
//! Ключевое правило: **работа начинается только по утверждённой версии цели** (`start`, «ПОЕХАЛИ»).
//! Правка формулировки создаёт новую версию, но не меняет то, что уже утверждено: сессии продолжают
//! работу по той версии, которую утвердил человек, пока он явно не утвердит новую.
//!
//! Статусы: `draft → proposed → approved → started → (paused) → done`, плюс `abandoned`.

use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

/// Статус цели.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalStatus {
    /// Черновик.
    Draft,
    /// Предложена на утверждение.
    Proposed,
    /// Утверждена конкретная версия.
    Approved,
    /// Работа идёт.
    Started,
    /// Приостановлена.
    Paused,
    /// Достигнута.
    Done,
    /// Отменена.
    Abandoned,
}

impl GoalStatus {
    /// Строковое значение.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Proposed => "proposed",
            Self::Approved => "approved",
            Self::Started => "started",
            Self::Paused => "paused",
            Self::Done => "done",
            Self::Abandoned => "abandoned",
        }
    }

    /// Разобрать из строки.
    ///
    /// # Errors
    ///
    /// [`GoalError::Corrupt`] при неизвестном значении.
    pub fn parse(value: &str) -> Result<Self, GoalError> {
        match value {
            "draft" => Ok(Self::Draft),
            "proposed" => Ok(Self::Proposed),
            "approved" => Ok(Self::Approved),
            "started" => Ok(Self::Started),
            "paused" => Ok(Self::Paused),
            "done" => Ok(Self::Done),
            "abandoned" => Ok(Self::Abandoned),
            other => Err(GoalError::Corrupt(format!(
                "неизвестный статус цели: {other}"
            ))),
        }
    }
}

/// Версия формулировки цели.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoalVersion {
    /// Номер версии, с 1.
    pub version: u32,
    /// Формулировка.
    pub objective: String,
    /// Что изменилось и почему.
    #[serde(default)]
    pub note: Option<String>,
    /// Автор версии.
    pub author: String,
    /// Время создания, ms UNIX.
    pub created_at_ms: i64,
}

/// Шаг плана.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanStep {
    /// Порядковый номер.
    pub position: usize,
    /// Что делаем.
    pub title: String,
    /// Роль исполнителя.
    pub role: Option<String>,
    /// Карточка на доске, если создана.
    pub card_id: Option<String>,
    /// Выполнен.
    pub done: bool,
}

/// Цель.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Goal {
    /// Идентификатор.
    pub id: String,
    /// Воркспейс.
    pub workspace_id: String,
    /// Короткое название.
    pub title: String,
    /// Статус.
    pub status: GoalStatus,
    /// Утверждённая версия (если утверждена).
    pub approved_version: Option<u32>,
    /// Все версии (по возрастанию).
    pub versions: Vec<GoalVersion>,
    /// План.
    pub plan: Vec<PlanStep>,
    /// Время создания, ms UNIX.
    pub created_at_ms: i64,
    /// Время обновления, ms UNIX.
    pub updated_at_ms: i64,
    /// Когда начали работу, ms UNIX.
    pub started_at_ms: Option<i64>,
}

/// Ошибка целей.
#[derive(Debug, thiserror::Error)]
pub enum GoalError {
    /// Ошибка базы.
    #[error("ошибка базы целей: {0}")]
    Database(#[from] rusqlite::Error),
    /// Ошибка ввода-вывода.
    #[error("ошибка ввода-вывода: {0}")]
    Io(#[from] std::io::Error),
    /// Данные повреждены.
    #[error("данные целей повреждены: {0}")]
    Corrupt(String),
    /// Нарушено правило жизненного цикла.
    #[error("нарушено правило цели: {0}")]
    Rule(String),
    /// Цель не найдена.
    #[error("цель не найдена: {0}")]
    NotFound(String),
}

const SCHEMA: &str = r#"
PRAGMA journal_mode = WAL;

CREATE TABLE IF NOT EXISTS goals (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    title TEXT NOT NULL,
    status TEXT NOT NULL,
    approved_version INTEGER,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    started_at_ms INTEGER
);

CREATE TABLE IF NOT EXISTS goal_versions (
    goal_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    objective TEXT NOT NULL,
    note TEXT,
    author TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    PRIMARY KEY (goal_id, version)
);

CREATE TABLE IF NOT EXISTS goal_plan (
    goal_id TEXT NOT NULL,
    position INTEGER NOT NULL,
    title TEXT NOT NULL,
    role TEXT,
    card_id TEXT,
    done INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (goal_id, position)
);
"#;

/// Хранилище целей.
pub struct GoalStore {
    conn: Mutex<Connection>,
}

impl std::fmt::Debug for GoalStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GoalStore").finish_non_exhaustive()
    }
}

impl GoalStore {
    /// Открыть базу.
    ///
    /// # Errors
    ///
    /// Ошибки SQLite или создания каталога.
    pub fn open(path: &Path) -> Result<Self, GoalError> {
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
    pub fn open_in_memory() -> Result<Self, GoalError> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    fn from_connection(connection: Connection) -> Result<Self, GoalError> {
        connection.execute_batch(SCHEMA)?;
        Ok(Self {
            conn: Mutex::new(connection),
        })
    }

    /// Создать цель: версия 1, статус `draft`.
    ///
    /// # Errors
    ///
    /// [`GoalError::Rule`] при пустой формулировке.
    pub fn create(
        &self,
        workspace_id: &str,
        title: &str,
        objective: &str,
        author: &str,
    ) -> Result<Goal, GoalError> {
        if objective.trim().is_empty() {
            return Err(GoalError::Rule("пустая формулировка цели".to_owned()));
        }
        let id = format!("goal-{}-{}", now_ms(), suffix());
        let now = now_ms();
        let connection = self.lock();
        connection.execute(
            "INSERT INTO goals (id, workspace_id, title, status, approved_version,
                                created_at_ms, updated_at_ms, started_at_ms)
             VALUES (?1, ?2, ?3, 'draft', NULL, ?4, ?4, NULL)",
            params![id, workspace_id, title, now],
        )?;
        connection.execute(
            "INSERT INTO goal_versions (goal_id, version, objective, note, author, created_at_ms)
             VALUES (?1, 1, ?2, NULL, ?3, ?4)",
            params![id, objective, author, now],
        )?;
        self.load(&connection, &id)?
            .ok_or_else(|| GoalError::NotFound(id))
    }

    /// Новая версия формулировки. Утверждённая версия остаётся в силе до нового утверждения.
    ///
    /// # Errors
    ///
    /// [`GoalError::NotFound`], [`GoalError::Rule`] если цель уже завершена.
    pub fn revise(
        &self,
        id: &str,
        objective: &str,
        note: Option<&str>,
        author: &str,
    ) -> Result<Goal, GoalError> {
        let connection = self.lock();
        let goal = self
            .load(&connection, id)?
            .ok_or_else(|| GoalError::NotFound(id.to_owned()))?;
        if matches!(goal.status, GoalStatus::Done | GoalStatus::Abandoned) {
            return Err(GoalError::Rule("завершённую цель нельзя менять".to_owned()));
        }
        if objective.trim().is_empty() {
            return Err(GoalError::Rule("пустая формулировка цели".to_owned()));
        }
        let version = goal.versions.iter().map(|v| v.version).max().unwrap_or(0) + 1;
        connection.execute(
            "INSERT INTO goal_versions (goal_id, version, objective, note, author, created_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, version, objective, note, author, now_ms()],
        )?;
        connection.execute(
            "UPDATE goals SET status = 'proposed', updated_at_ms = ?1 WHERE id = ?2",
            params![now_ms(), id],
        )?;
        self.load(&connection, id)?
            .ok_or_else(|| GoalError::NotFound(id.to_owned()))
    }

    /// Утвердить версию («да, работаем по этой формулировке»).
    ///
    /// # Errors
    ///
    /// [`GoalError::NotFound`], [`GoalError::Rule`] если версии нет.
    pub fn approve(&self, id: &str, version: u32, actor: &str) -> Result<Goal, GoalError> {
        let connection = self.lock();
        let goal = self
            .load(&connection, id)?
            .ok_or_else(|| GoalError::NotFound(id.to_owned()))?;
        if !goal.versions.iter().any(|item| item.version == version) {
            return Err(GoalError::Rule(format!("версии {version} нет")));
        }
        let _ = actor;
        connection.execute(
            "UPDATE goals SET status = 'approved', approved_version = ?1, updated_at_ms = ?2
              WHERE id = ?3",
            params![version, now_ms(), id],
        )?;
        self.load(&connection, id)?
            .ok_or_else(|| GoalError::NotFound(id.to_owned()))
    }

    /// Начать работу («ПОЕХАЛИ»). Только по утверждённой версии.
    ///
    /// # Errors
    ///
    /// [`GoalError::Rule`], если версия не утверждена.
    pub fn start(&self, id: &str) -> Result<Goal, GoalError> {
        let connection = self.lock();
        let goal = self
            .load(&connection, id)?
            .ok_or_else(|| GoalError::NotFound(id.to_owned()))?;
        if goal.approved_version.is_none() {
            return Err(GoalError::Rule(
                "нельзя начать работу по неутверждённой цели".to_owned(),
            ));
        }
        let now = now_ms();
        connection.execute(
            "UPDATE goals SET status = 'started', started_at_ms = ?1, updated_at_ms = ?1 WHERE id = ?2",
            params![now, id],
        )?;
        self.load(&connection, id)?
            .ok_or_else(|| GoalError::NotFound(id.to_owned()))
    }

    /// Приостановить работу.
    ///
    /// # Errors
    ///
    /// [`GoalError::Rule`], если работа не идёт.
    pub fn pause(&self, id: &str, reason: &str) -> Result<Goal, GoalError> {
        self.transition(id, GoalStatus::Paused, reason)
    }

    /// Завершить цель.
    ///
    /// # Errors
    ///
    /// [`GoalError::Rule`], если цель не в работе.
    pub fn complete(&self, id: &str) -> Result<Goal, GoalError> {
        let connection = self.lock();
        let goal = self
            .load(&connection, id)?
            .ok_or_else(|| GoalError::NotFound(id.to_owned()))?;
        if !matches!(goal.status, GoalStatus::Started | GoalStatus::Paused) {
            return Err(GoalError::Rule(
                "завершить можно только идущую или приостановленную цель".to_owned(),
            ));
        }
        connection.execute(
            "UPDATE goals SET status = 'done', updated_at_ms = ?1 WHERE id = ?2",
            params![now_ms(), id],
        )?;
        self.load(&connection, id)?
            .ok_or_else(|| GoalError::NotFound(id.to_owned()))
    }

    /// Задать план (заменяет прежний).
    ///
    /// # Errors
    ///
    /// [`GoalError::NotFound`], [`GoalError::Rule`] для завершённой цели.
    pub fn set_plan(
        &self,
        id: &str,
        steps: &[(String, Option<String>)],
    ) -> Result<Goal, GoalError> {
        let connection = self.lock();
        let goal = self
            .load(&connection, id)?
            .ok_or_else(|| GoalError::NotFound(id.to_owned()))?;
        if matches!(goal.status, GoalStatus::Done | GoalStatus::Abandoned) {
            return Err(GoalError::Rule(
                "план завершённой цели не меняется".to_owned(),
            ));
        }
        connection.execute("DELETE FROM goal_plan WHERE goal_id = ?1", params![id])?;
        for (position, (title, role)) in steps.iter().enumerate() {
            connection.execute(
                "INSERT INTO goal_plan (goal_id, position, title, role, card_id, done)
                 VALUES (?1, ?2, ?3, ?4, NULL, 0)",
                params![id, position as i64, title, role],
            )?;
        }
        connection.execute(
            "UPDATE goals SET updated_at_ms = ?1 WHERE id = ?2",
            params![now_ms(), id],
        )?;
        self.load(&connection, id)?
            .ok_or_else(|| GoalError::NotFound(id.to_owned()))
    }

    /// Привязать карточку доски к шагу плана (после материализации плана).
    ///
    /// # Errors
    ///
    /// [`GoalError::Rule`], если шага нет.
    pub fn set_step_card(
        &self,
        id: &str,
        position: usize,
        card_id: &str,
    ) -> Result<Goal, GoalError> {
        let connection = self.lock();
        let changed = connection.execute(
            "UPDATE goal_plan SET card_id = ?1 WHERE goal_id = ?2 AND position = ?3",
            params![card_id, id, position as i64],
        )?;
        if changed == 0 {
            return Err(GoalError::Rule(format!("шага {position} нет в плане")));
        }
        connection.execute(
            "UPDATE goals SET updated_at_ms = ?1 WHERE id = ?2",
            params![now_ms(), id],
        )?;
        self.load(&connection, id)?
            .ok_or_else(|| GoalError::NotFound(id.to_owned()))
    }

    /// Отметить шаг плана выполненным.
    ///
    /// # Errors
    ///
    /// [`GoalError::Rule`], если шага нет.
    pub fn complete_step(&self, id: &str, position: usize) -> Result<Goal, GoalError> {
        let connection = self.lock();
        let changed = connection.execute(
            "UPDATE goal_plan SET done = 1 WHERE goal_id = ?1 AND position = ?2",
            params![id, position as i64],
        )?;
        if changed == 0 {
            return Err(GoalError::Rule(format!("шага {position} нет в плане")));
        }
        connection.execute(
            "UPDATE goals SET updated_at_ms = ?1 WHERE id = ?2",
            params![now_ms(), id],
        )?;
        self.load(&connection, id)?
            .ok_or_else(|| GoalError::NotFound(id.to_owned()))
    }

    /// Цель по идентификатору.
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn get(&self, id: &str) -> Result<Option<Goal>, GoalError> {
        let connection = self.lock();
        self.load(&connection, id)
    }

    /// Цели воркспейса.
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn list(&self, workspace_id: &str) -> Result<Vec<Goal>, GoalError> {
        let connection = self.lock();
        let mut statement = connection
            .prepare("SELECT id FROM goals WHERE workspace_id = ?1 ORDER BY created_at_ms DESC")?;
        let ids = statement
            .query_map(params![workspace_id], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut goals = Vec::new();
        for id in ids {
            if let Some(goal) = self.load(&connection, &id)? {
                goals.push(goal);
            }
        }
        Ok(goals)
    }

    fn transition(&self, id: &str, status: GoalStatus, _reason: &str) -> Result<Goal, GoalError> {
        let connection = self.lock();
        let goal = self
            .load(&connection, id)?
            .ok_or_else(|| GoalError::NotFound(id.to_owned()))?;
        if !matches!(goal.status, GoalStatus::Started) {
            return Err(GoalError::Rule(
                "приостановить можно только идущую цель".to_owned(),
            ));
        }
        connection.execute(
            "UPDATE goals SET status = ?1, updated_at_ms = ?2 WHERE id = ?3",
            params![status.as_str(), now_ms(), id],
        )?;
        self.load(&connection, id)?
            .ok_or_else(|| GoalError::NotFound(id.to_owned()))
    }

    fn load(&self, connection: &Connection, id: &str) -> Result<Option<Goal>, GoalError> {
        let row = connection
            .query_row(
                "SELECT id, workspace_id, title, status, approved_version,
                        created_at_ms, updated_at_ms, started_at_ms
                   FROM goals WHERE id = ?1",
                params![id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, Option<i64>>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, i64>(6)?,
                        row.get::<_, Option<i64>>(7)?,
                    ))
                },
            )
            .optional()?;
        let Some((id, workspace_id, title, status, approved, created_at, updated_at, started_at)) =
            row
        else {
            return Ok(None);
        };

        let mut statement = connection.prepare(
            "SELECT version, objective, note, author, created_at_ms
               FROM goal_versions WHERE goal_id = ?1 ORDER BY version",
        )?;
        let versions = statement
            .query_map(params![id], |row| {
                Ok(GoalVersion {
                    version: row.get::<_, i64>(0)? as u32,
                    objective: row.get(1)?,
                    note: row.get(2)?,
                    author: row.get(3)?,
                    created_at_ms: row.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let mut statement = connection.prepare(
            "SELECT position, title, role, card_id, done
               FROM goal_plan WHERE goal_id = ?1 ORDER BY position",
        )?;
        let plan = statement
            .query_map(params![id], |row| {
                Ok(PlanStep {
                    position: row.get::<_, i64>(0)? as usize,
                    title: row.get(1)?,
                    role: row.get(2)?,
                    card_id: row.get(3)?,
                    done: row.get::<_, i64>(4)? != 0,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(Some(Goal {
            id,
            workspace_id,
            title,
            status: GoalStatus::parse(&status)?,
            approved_version: approved.map(|value| value as u32),
            versions,
            plan,
            created_at_ms: created_at,
            updated_at_ms: updated_at,
            started_at_ms: started_at,
        }))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Случайный суффикс.
fn suffix() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    COUNTER.fetch_add(1, Ordering::Relaxed)
}

/// Текущее время, ms UNIX.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> GoalStore {
        GoalStore::open_in_memory().expect("база")
    }

    #[test]
    fn goal_starts_only_after_approval() {
        let store = store();
        let goal = store
            .create("ws-1", "FSD", "Научить сервис вести работу", "human:owner")
            .expect("цель");
        assert_eq!(goal.status, GoalStatus::Draft);
        assert_eq!(goal.versions.len(), 1);

        // Без утверждения старт запрещён.
        assert!(matches!(store.start(&goal.id), Err(GoalError::Rule(_))));

        let approved = store
            .approve(&goal.id, 1, "human:owner")
            .expect("утверждение");
        assert_eq!(approved.status, GoalStatus::Approved);
        assert_eq!(approved.approved_version, Some(1));

        let started = store.start(&goal.id).expect("старт");
        assert_eq!(started.status, GoalStatus::Started);
        assert!(started.started_at_ms.is_some());
    }

    #[test]
    fn revision_pins_approved_version() {
        let store = store();
        let goal = store
            .create("ws-1", "FSD", "первая формулировка", "model")
            .expect("цель");
        store
            .approve(&goal.id, 1, "human:owner")
            .expect("утверждение");
        store.start(&goal.id).expect("старт");

        // Правка создаёт версию 2, но утверждённой остаётся 1.
        let revised = store
            .revise(
                &goal.id,
                "уточнённая формулировка",
                Some("уточнили"),
                "model",
            )
            .expect("новая версия");
        assert_eq!(revised.versions.len(), 2);
        assert_eq!(revised.approved_version, Some(1));
        assert_eq!(revised.status, GoalStatus::Proposed);

        store
            .approve(&goal.id, 2, "human:owner")
            .expect("утверждение 2");
        let after = store.get(&goal.id).expect("чтение").expect("есть");
        assert_eq!(after.approved_version, Some(2));
    }

    #[test]
    fn plan_and_completion() {
        let store = store();
        let goal = store.create("ws-1", "FSD", "цель", "human").expect("цель");
        store.approve(&goal.id, 1, "human").expect("утверждение");
        store.start(&goal.id).expect("старт");

        let planned = store
            .set_plan(
                &goal.id,
                &[
                    ("Спроектировать".to_owned(), Some("architect".to_owned())),
                    ("Реализовать".to_owned(), Some("worker".to_owned())),
                ],
            )
            .expect("план");
        assert_eq!(planned.plan.len(), 2);
        assert!(!planned.plan[0].done);

        let step = store.complete_step(&goal.id, 0).expect("шаг");
        assert!(step.plan[0].done);
        assert!(matches!(
            store.complete_step(&goal.id, 5),
            Err(GoalError::Rule(_))
        ));

        store.pause(&goal.id, "ждём доступ").expect("пауза");
        let done = store.complete(&goal.id).expect("завершение");
        assert_eq!(done.status, GoalStatus::Done);
    }

    #[test]
    fn list_by_workspace() {
        let store = store();
        store.create("ws-1", "a", "цель 1", "human").expect("цель");
        store.create("ws-2", "b", "цель 2", "human").expect("цель");
        assert_eq!(store.list("ws-1").expect("список").len(), 1);
        assert_eq!(store.list("ws-2").expect("список").len(), 1);
    }
}
