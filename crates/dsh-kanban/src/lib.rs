//! Канбан: доски, карточки, WIP-лимит и аренда работы (ADR-0004).
//!
//! Ключевое отличие от файлового канбана из референса: правила проверяет **сервер**, а не договорённость.
//! WIP-лимит, допустимые переходы, зависимости и критерии приёмки валидируются в одной транзакции
//! SQLite (`BEGIN IMMEDIATE`), поэтому обойти их через API нельзя.
//!
//! ```text
//! backlog → ready → in-progress → review → done
//!              ↘ blocked ↙        ↘ (изменения) → in-progress
//! ```

use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

/// Сколько раз карточку можно взять в работу до dead-letter.
pub const MAX_ATTEMPTS: usize = 3;

/// Событие доски (для SSE).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardEvent {
    /// Монотонный номер события на доске.
    pub seq: i64,
    /// Карточка (если событие про карточку).
    pub card_id: Option<String>,
    /// Тип события.
    pub event_type: String,
    /// Кто инициатор.
    pub actor: String,
    /// Полезная нагрузка JSON.
    pub payload: String,
    /// Время события, ms UNIX.
    pub created_at_ms: i64,
}

/// Описание импортируемой карточки.
#[derive(Debug, Clone)]
pub struct ImportCard<'a> {
    /// Внешний идентификатор (`K-015`, `009`).
    pub external_id: &'a str,
    /// Заголовок.
    pub title: &'a str,
    /// Описание.
    pub description: &'a str,
    /// Роль-исполнитель.
    pub role: Option<&'a str>,
    /// Колонка, в которую кладём карточку.
    pub column: Column,
    /// Критерии приёмки.
    pub acceptance: &'a [String],
    /// Владелец (в формате файловой доски — id сессии или метка).
    pub owner: Option<&'a str>,
    /// Ветка.
    pub branch: Option<&'a str>,
    /// Worktree.
    pub worktree: Option<&'a str>,
    /// Спека.
    pub spec: Option<&'a str>,
    /// Заметка.
    pub note: Option<&'a str>,
    /// Потрачено токенов.
    pub tokens: i64,
    /// `updated` из файла.
    pub external_updated: Option<&'a str>,
}

/// Итог импорта одной карточки.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportOutcome {
    /// Карточки не было — создана.
    Created,
    /// Карточка была и изменилась — обновлена.
    Updated,
    /// Карточка была и не изменилась.
    Unchanged,
}

/// Ошибка канбана.
#[derive(Debug, thiserror::Error)]
pub enum KanbanError {
    /// Ошибка базы.
    #[error("ошибка базы канбана: {0}")]
    Database(#[from] rusqlite::Error),
    /// Ошибка JSON.
    #[error("ошибка JSON: {0}")]
    Serde(#[from] serde_json::Error),
    /// Ошибка ввода-вывода.
    #[error("ошибка ввода-вывода: {0}")]
    Io(#[from] std::io::Error),
    /// Нарушено правило доски.
    #[error("нарушено правило доски: {0}")]
    Rule(String),
    /// Достигнут WIP-лимит.
    #[error("достигнут WIP-лимит: {0}")]
    WipLimit(usize),
    /// Карточка или доска не найдены.
    #[error("не найдено: {0}")]
    NotFound(String),
    /// Конфликт версий: карточку изменили параллельно.
    #[error("конфликт версий карточки: ожидали {expected}, в базе {actual}")]
    VersionConflict {
        /// Ожидаемая версия.
        expected: u32,
        /// Фактическая версия.
        actual: u32,
    },
}

/// Колонка доски.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Column {
    /// Идеи, ещё не готовые к работе.
    Backlog,
    /// Готово к работе (все зависимости закрыты).
    Ready,
    /// В работе у конкретного исполнителя.
    InProgress,
    /// На ревью.
    #[serde(rename = "in-review")]
    Review,
    /// На тестировании (проверка независимым прогоном).
    Testing,
    /// Готово к слиянию.
    ReadyToMerge,
    /// Завершено (влито).
    #[serde(rename = "merged")]
    Done,
    /// Заблокировано.
    Blocked,
}

impl Column {
    /// Строковое значение для базы.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Backlog => "backlog",
            Self::Ready => "ready",
            Self::InProgress => "in-progress",
            Self::Review => "in-review",
            Self::Testing => "testing",
            Self::ReadyToMerge => "ready-to-merge",
            Self::Done => "merged",
            Self::Blocked => "blocked",
        }
    }

    /// Разобрать из строки.
    ///
    /// # Errors
    ///
    /// [`KanbanError::Rule`], если значение неизвестно.
    pub fn parse(value: &str) -> Result<Self, KanbanError> {
        match value {
            "backlog" => Ok(Self::Backlog),
            "todo" | "ready" | "нужно-сделать" => Ok(Self::Ready),
            "in-progress" | "wip" | "doing" | "в-работе" => Ok(Self::InProgress),
            "in-review" | "review" | "ревью" | "на-ревью" => Ok(Self::Review),
            "testing" | "test" | "verify" | "на-проверке" => Ok(Self::Testing),
            "ready-to-merge" | "ready_to_merge" | "ready-for-merge" => Ok(Self::ReadyToMerge),
            "merged" | "done" | "влито" | "слито" => Ok(Self::Done),
            "blocked" | "hold" | "заблокировано" => Ok(Self::Blocked),
            other => Err(KanbanError::Rule(format!("неизвестная колонка: {other}"))),
        }
    }

    /// Учитывается ли колонка в WIP-лимите.
    #[must_use]
    pub fn counts_for_wip(self) -> bool {
        matches!(
            self,
            Self::InProgress | Self::Review | Self::Testing | Self::ReadyToMerge
        )
    }

    /// Человеческая подпись для доски (как в плагине `dsh-kanban`).
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Backlog => "Бэклог",
            Self::Ready => "Нужно сделать",
            Self::InProgress => "В работе",
            Self::Review => "На ревью",
            Self::Testing => "testing",
            Self::ReadyToMerge => "Готово к слиянию",
            Self::Done => "Влито",
            Self::Blocked => "Заблокировано",
        }
    }
}

/// Критерий приёмки карточки.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Acceptance {
    /// Текст критерия.
    pub text: String,
    /// Выполнен ли.
    pub done: bool,
}

/// Доска.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Board {
    /// Идентификатор.
    pub id: String,
    /// Воркспейс.
    pub workspace_id: String,
    /// Имя.
    pub name: String,
    /// Предел одновременно идущих работ (in-progress + review).
    pub wip_limit: usize,
    /// Команда-владелец доски (ADR-0019).
    pub team_id: Option<String>,
    /// Время создания, ms UNIX.
    pub created_at_ms: i64,
}

/// Карточка.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    /// Идентификатор.
    pub id: String,
    /// Доска.
    pub board_id: String,
    /// Колонка.
    pub column: Column,
    /// Позиция внутри колонки (для сортировки).
    pub position: i64,
    /// Заголовок.
    pub title: String,
    /// Описание.
    pub description: String,
    /// Владелец (сессия/агент), None — свободна.
    pub owner: Option<String>,
    /// Роль-исполнитель.
    pub role: Option<String>,
    /// Приоритет (больше — важнее).
    pub priority: i64,
    /// Версия для оптимистичной блокировки.
    pub version: u32,
    /// Сессия, которая выполняет карточку.
    pub session_id: Option<String>,
    /// Ветка git.
    pub branch: Option<String>,
    /// Причина блокировки.
    pub blocked_reason: Option<String>,
    /// Время создания, ms UNIX.
    pub created_at_ms: i64,
    /// Время обновления, ms UNIX.
    pub updated_at_ms: i64,
    /// Сколько раз карточку брали в работу.
    pub attempts: u32,
    /// Когда взята в работу (аренда), ms UNIX.
    pub leased_at_ms: Option<i64>,
    /// Когда ушла на ревью, ms UNIX (для SLA гейта).
    pub review_started_at_ms: Option<i64>,
    /// Внешний идентификатор из файла карточки (`K-015`, `009`), если импортирована.
    pub external_id: Option<String>,
    /// Потрачено токенов (из файловой доски).
    pub tokens: i64,
    /// Заметка последнего исполнителя (из файловой доски).
    pub note: Option<String>,
    /// Рабочее дерево (worktree), если карточка велась в отдельной ветке.
    pub worktree: Option<String>,
    /// Ссылка на спеку (`005`) — чем карточка обоснована.
    pub spec: Option<String>,
    /// Поле `updated` из файла карточки: по нему видно, менялась ли карточка.
    pub external_updated: Option<String>,
    /// Критерии приёмки.
    pub acceptance: Vec<Acceptance>,
    /// Зависимости (id карточек).
    pub depends: Vec<String>,
}

/// Внешний блокер: карточка ждёт карточку другой команды (другая доска).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardBlocker {
    /// Карточка, которая ждёт.
    pub card_id: String,
    /// Карточка-блокер (может быть на другой доске).
    pub blocker_card_id: String,
    /// Доска блокера.
    pub blocker_board_id: String,
    /// Когда поставлен, ms UNIX.
    pub created_at_ms: i64,
    /// Когда снят, ms UNIX.
    pub resolved_at_ms: Option<i64>,
}

/// Запрос создания карточки.
#[derive(Debug, Clone)]
pub struct NewCard {
    /// Доска.
    pub board_id: String,
    /// Заголовок.
    pub title: String,
    /// Описание.
    pub description: String,
    /// Роль.
    pub role: Option<String>,
    /// Приоритет.
    pub priority: i64,
    /// Критерии приёмки.
    pub acceptance: Vec<String>,
    /// Зависимости.
    pub depends: Vec<String>,
    /// Сессия-исполнитель.
    pub session_id: Option<String>,
    /// Ветка.
    pub branch: Option<String>,
}

const SCHEMA: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS boards (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    name TEXT NOT NULL,
    wip_limit INTEGER NOT NULL,
    team_id TEXT,
    created_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS cards (
    id TEXT PRIMARY KEY,
    board_id TEXT NOT NULL REFERENCES boards(id),
    column_key TEXT NOT NULL,
    position INTEGER NOT NULL DEFAULT 0,
    title TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    owner TEXT,
    role TEXT,
    priority INTEGER NOT NULL DEFAULT 0,
    version INTEGER NOT NULL DEFAULT 1,
    session_id TEXT,
    branch TEXT,
    blocked_reason TEXT,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    leased_at_ms INTEGER,
    review_started_at_ms INTEGER,
    external_id TEXT,
    tokens INTEGER NOT NULL DEFAULT 0,
    note TEXT,
    worktree TEXT,
    spec TEXT,
    external_updated TEXT
);

CREATE TABLE IF NOT EXISTS card_acceptance (
    card_id TEXT NOT NULL,
    position INTEGER NOT NULL,
    text TEXT NOT NULL,
    done INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (card_id, position)
);

CREATE TABLE IF NOT EXISTS card_deps (
    card_id TEXT NOT NULL,
    depends_on TEXT NOT NULL,
    PRIMARY KEY (card_id, depends_on)
);

CREATE TABLE IF NOT EXISTS card_blockers (
    card_id TEXT NOT NULL,
    blocker_card_id TEXT NOT NULL,
    blocker_board_id TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    resolved_at_ms INTEGER,
    PRIMARY KEY (card_id, blocker_card_id)
);

CREATE TABLE IF NOT EXISTS card_events (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    board_id TEXT NOT NULL,
    card_id TEXT,
    type TEXT NOT NULL,
    actor TEXT NOT NULL,
    payload TEXT NOT NULL DEFAULT '{}',
    created_at_ms INTEGER NOT NULL
);
"#;

/// Хранилище канбана.
pub struct KanbanStore {
    conn: Mutex<Connection>,
}

impl std::fmt::Debug for KanbanStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KanbanStore").finish_non_exhaustive()
    }
}

impl KanbanStore {
    /// Открыть базу по пути.
    ///
    /// # Errors
    ///
    /// Ошибки SQLite или создания каталога.
    pub fn open(path: &Path) -> Result<Self, KanbanError> {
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
    pub fn open_in_memory() -> Result<Self, KanbanError> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    fn from_connection(connection: Connection) -> Result<Self, KanbanError> {
        connection.execute_batch(SCHEMA)?;
        // Миграции старых баз: добавляем колонки, если их ещё нет.
        for statement in [
            "ALTER TABLE boards ADD COLUMN team_id TEXT",
            "ALTER TABLE cards ADD COLUMN attempts INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE cards ADD COLUMN leased_at_ms INTEGER",
            "ALTER TABLE cards ADD COLUMN review_started_at_ms INTEGER",
            "ALTER TABLE cards ADD COLUMN external_id TEXT",
            "ALTER TABLE cards ADD COLUMN tokens INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE cards ADD COLUMN note TEXT",
            "ALTER TABLE cards ADD COLUMN worktree TEXT",
            "ALTER TABLE cards ADD COLUMN spec TEXT",
            "ALTER TABLE cards ADD COLUMN external_updated TEXT",
        ] {
            let _ = connection.execute(statement, []);
        }
        Ok(Self {
            conn: Mutex::new(connection),
        })
    }

    /// Создать доску.
    ///
    /// # Errors
    ///
    /// Ошибки SQLite.
    pub fn create_board(
        &self,
        workspace_id: &str,
        name: &str,
        wip_limit: usize,
    ) -> Result<Board, KanbanError> {
        if wip_limit == 0 {
            return Err(KanbanError::Rule(
                "WIP-лимит должен быть положительным".to_owned(),
            ));
        }
        let board = Board {
            id: format!("board-{}-{}", now_ms(), suffix()),
            workspace_id: workspace_id.to_owned(),
            name: name.to_owned(),
            wip_limit,
            team_id: None,
            created_at_ms: now_ms(),
        };
        let connection = self.lock();
        connection.execute(
            "INSERT INTO boards (id, workspace_id, name, wip_limit, team_id, created_at_ms)
             VALUES (?1, ?2, ?3, ?4, NULL, ?5)",
            params![
                board.id,
                board.workspace_id,
                board.name,
                board.wip_limit as i64,
                board.created_at_ms
            ],
        )?;
        Ok(board)
    }

    /// Доски воркспейса.
    ///
    /// # Errors
    ///
    /// Ошибки SQLite.
    pub fn list_boards(&self, workspace_id: Option<&str>) -> Result<Vec<Board>, KanbanError> {
        let connection = self.lock();
        let mut statement = connection.prepare(
            "SELECT id, workspace_id, name, wip_limit, team_id, created_at_ms FROM boards
              WHERE (?1 IS NULL OR workspace_id = ?1) ORDER BY created_at_ms",
        )?;
        let boards = statement
            .query_map(params![workspace_id], |row| {
                Ok(Board {
                    id: row.get(0)?,
                    workspace_id: row.get(1)?,
                    name: row.get(2)?,
                    wip_limit: row.get::<_, i64>(3)? as usize,
                    team_id: row.get(4)?,
                    created_at_ms: row.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(boards)
    }

    /// Доска по идентификатору.
    ///
    /// # Errors
    ///
    /// Ошибки SQLite.
    pub fn get_board(&self, id: &str) -> Result<Option<Board>, KanbanError> {
        let connection = self.lock();
        let board = connection
            .query_row(
                "SELECT id, workspace_id, name, wip_limit, team_id, created_at_ms FROM boards WHERE id = ?1",
                params![id],
                |row| {
                    Ok(Board {
                        id: row.get(0)?,
                        workspace_id: row.get(1)?,
                        name: row.get(2)?,
                        wip_limit: row.get::<_, i64>(3)? as usize,
                        team_id: row.get(4)?,
                        created_at_ms: row.get(5)?,
                    })
                },
            )
            .optional()?;
        Ok(board)
    }

    /// Привязать доску к команде (ADR-0019).
    ///
    /// # Errors
    ///
    /// [`KanbanError::NotFound`], если доски нет.
    pub fn set_board_team(&self, board_id: &str, team_id: &str) -> Result<Board, KanbanError> {
        let connection = self.lock();
        let changed = connection.execute(
            "UPDATE boards SET team_id = ?1 WHERE id = ?2",
            params![team_id, board_id],
        )?;
        if changed == 0 {
            return Err(KanbanError::NotFound(board_id.to_owned()));
        }
        self.board_ref(&connection, board_id)?
            .ok_or_else(|| KanbanError::NotFound(board_id.to_owned()))
    }

    /// Создать карточку в `backlog`.
    ///
    /// # Errors
    ///
    /// [`KanbanError::NotFound`], если доски нет; [`KanbanError::Rule`] при некорректных зависимостях.
    pub fn create_card(&self, card: NewCard) -> Result<Card, KanbanError> {
        if card.title.trim().is_empty() {
            return Err(KanbanError::Rule("пустой заголовок карточки".to_owned()));
        }
        let connection = self.lock();
        if self.board_ref(&connection, &card.board_id)?.is_none() {
            return Err(KanbanError::NotFound(card.board_id));
        }
        for dependency in &card.depends {
            let exists: Option<String> = connection
                .query_row(
                    "SELECT id FROM cards WHERE id = ?1 AND board_id = ?2",
                    params![dependency, card.board_id],
                    |row| row.get(0),
                )
                .optional()?;
            if exists.is_none() {
                return Err(KanbanError::Rule(format!(
                    "зависимость {dependency} не найдена на этой доске"
                )));
            }
        }

        let id = format!("card-{}-{}", now_ms(), suffix());
        connection.execute(
            "INSERT INTO cards (
                id, board_id, column_key, position, title, description, owner, role, priority,
                version, session_id, branch, blocked_reason, created_at_ms, updated_at_ms
             ) VALUES (?1, ?2, 'backlog', 0, ?3, ?4, NULL, ?5, ?6, 1, ?7, ?8, NULL, ?9, ?9)",
            params![
                id,
                card.board_id,
                card.title,
                card.description,
                card.role,
                card.priority,
                card.session_id,
                card.branch,
                now_ms()
            ],
        )?;
        for (position, text) in card.acceptance.iter().enumerate() {
            connection.execute(
                "INSERT INTO card_acceptance (card_id, position, text, done) VALUES (?1, ?2, ?3, 0)",
                params![id, position as i64, text],
            )?;
        }
        for dependency in &card.depends {
            connection.execute(
                "INSERT INTO card_deps (card_id, depends_on) VALUES (?1, ?2)",
                params![id, dependency],
            )?;
        }
        self.record_event(
            &connection,
            &card.board_id,
            Some(&id),
            "card.created",
            "api",
            "{}",
        )?;
        self.load_card(&connection, &id)?
            .ok_or_else(|| KanbanError::NotFound(id))
    }

    /// Импортировать карточку из файла доски в указанную колонку (идемпотентно по `external_id`).
    ///
    /// Импорт нужен для перехода с файловой доски плагина `dsh-kanban` (`.kanban/tasks/*.md`)
    /// на сервис: карточка переносится вместе со статусом, ролью и критериями.
    ///
    /// # Errors
    ///
    /// [`KanbanError::NotFound`] если доски нет; [`KanbanError::Rule`] при пустом заголовке.
    pub fn import_card(
        &self,
        board_id: &str,
        spec: ImportCard<'_>,
    ) -> Result<(Card, ImportOutcome), KanbanError> {
        let ImportCard {
            external_id,
            title,
            description,
            role,
            column,
            acceptance,
            owner,
            branch,
            worktree,
            spec,
            note,
            tokens,
            external_updated,
        } = spec;
        if title.trim().is_empty() {
            return Err(KanbanError::Rule("пустой заголовок карточки".to_owned()));
        }
        let connection = self.lock();
        if self.board_ref(&connection, board_id)?.is_none() {
            return Err(KanbanError::NotFound(board_id.to_owned()));
        }
        let existing: Option<String> = connection
            .query_row(
                "SELECT id FROM cards WHERE board_id = ?1 AND external_id = ?2",
                params![board_id, external_id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(id) = existing {
            let card = self
                .load_card(&connection, &id)?
                .ok_or_else(|| KanbanError::NotFound(id.clone()))?;
            // Обновляем, только если файл изменился: сравнение по полям, а не по времени импорта.
            let changed = card.column != column
                || card.role.as_deref() != role
                || card.owner.as_deref() != owner
                || card.spec.as_deref() != spec
                || card.branch.as_deref() != branch
                || card.worktree.as_deref() != worktree
                || card.note.as_deref() != note
                || card.tokens != tokens
                || card.title != title
                || card.external_updated.as_deref() != external_updated;
            if !changed {
                return Ok((card, ImportOutcome::Unchanged));
            }
            connection.execute(
                "UPDATE cards SET column_key = ?1, title = ?2, description = ?3, owner = ?4,
                                  role = ?5, branch = ?6, worktree = ?7, spec = ?8, note = ?9,
                                  tokens = ?10, external_updated = ?11, version = version + 1,
                                  updated_at_ms = ?12
                  WHERE id = ?13",
                params![
                    column.as_str(),
                    title,
                    description,
                    owner,
                    role,
                    branch,
                    worktree,
                    spec,
                    note,
                    tokens,
                    external_updated,
                    now_ms(),
                    id
                ],
            )?;
            self.record_event(
                &connection,
                board_id,
                Some(&id),
                "card.synced",
                "importer",
                "{}",
            )?;
            let card = self
                .load_card(&connection, &id)?
                .ok_or_else(|| KanbanError::NotFound(id))?;
            return Ok((card, ImportOutcome::Updated));
        }

        let id = format!("card-{}-{}", now_ms(), suffix());
        connection.execute(
            "INSERT INTO cards (
                id, board_id, column_key, position, title, description, owner, role, priority,
                version, session_id, branch, blocked_reason, created_at_ms, updated_at_ms,
                external_id, tokens, note, worktree, spec, external_updated
             ) VALUES (?1, ?2, ?3, 0, ?4, ?5, ?6, ?7, 0, 1, NULL, ?8, NULL, ?9, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                id,
                board_id,
                column.as_str(),
                title,
                description,
                owner,
                role,
                branch,
                now_ms(),
                external_id,
                tokens,
                note,
                worktree,
                spec,
                external_updated
            ],
        )?;
        for (position, text) in acceptance.iter().enumerate() {
            connection.execute(
                "INSERT OR IGNORE INTO card_acceptance (card_id, position, text, done)
                 VALUES (?1, ?2, ?3, 0)",
                params![id, position as i64, text],
            )?;
        }
        self.record_event(
            &connection,
            board_id,
            Some(&id),
            "card.imported",
            "importer",
            "{}",
        )?;
        let card = self
            .load_card(&connection, &id)?
            .ok_or_else(|| KanbanError::NotFound(id))?;
        Ok((card, ImportOutcome::Created))
    }

    /// Карточки доски (опционально — только указанной колонки).
    ///
    /// # Errors
    ///
    /// Ошибки SQLite.
    pub fn list_cards(
        &self,
        board_id: &str,
        column: Option<Column>,
    ) -> Result<Vec<Card>, KanbanError> {
        let connection = self.lock();
        let mut statement = connection.prepare(
            "SELECT id FROM cards WHERE board_id = ?1 AND (?2 IS NULL OR column_key = ?2)
              ORDER BY position, created_at_ms",
        )?;
        let ids = statement
            .query_map(params![board_id, column.map(Column::as_str)], |row| {
                row.get::<_, String>(0)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut cards = Vec::new();
        for id in ids {
            if let Some(card) = self.load_card(&connection, &id)? {
                cards.push(card);
            }
        }
        Ok(cards)
    }

    /// Карточка по идентификатору.
    ///
    /// # Errors
    ///
    /// Ошибки SQLite.
    pub fn get_card(&self, id: &str) -> Result<Option<Card>, KanbanError> {
        let connection = self.lock();
        self.load_card(&connection, id)
    }

    /// Переместить карточку с проверкой правил доски.
    ///
    /// # Errors
    ///
    /// [`KanbanError::WipLimit`], [`KanbanError::Rule`], [`KanbanError::VersionConflict`].
    pub fn move_card(
        &self,
        id: &str,
        to: Column,
        actor: &str,
        expected_version: Option<u32>,
    ) -> Result<Card, KanbanError> {
        let connection = self.lock();
        connection.execute_batch("BEGIN IMMEDIATE")?;
        let result = (|| -> Result<Card, KanbanError> {
            let card = self
                .load_card(&connection, id)?
                .ok_or_else(|| KanbanError::NotFound(id.to_owned()))?;
            if let Some(expected) = expected_version
                && expected != card.version
            {
                return Err(KanbanError::VersionConflict {
                    expected,
                    actual: card.version,
                });
            }
            self.validate_transition(&connection, &card, to)?;

            let owner = if to == Column::InProgress && card.owner.is_none() {
                Some(actor.to_owned())
            } else {
                card.owner.clone()
            };
            connection.execute(
                "UPDATE cards
                    SET column_key = ?1, owner = ?2, version = version + 1, updated_at_ms = ?3,
                        blocked_reason = CASE WHEN ?1 = 'blocked' THEN blocked_reason ELSE NULL END,
                        leased_at_ms = CASE WHEN ?1 = 'in-progress' THEN ?3 ELSE NULL END,
                        review_started_at_ms = CASE WHEN ?1 = 'in-review' THEN ?3 ELSE NULL END
                  WHERE id = ?4",
                params![to.as_str(), owner, now_ms(), id],
            )?;
            self.record_event(
                &connection,
                &card.board_id,
                Some(id),
                &format!("card.moved.{}", to.as_str()),
                actor,
                "{}",
            )?;
            // Влитая карточка снимает внешние блокеры: зависимые карточки возвращаются в очередь.
            if to == Column::Done {
                self.release_blocked_by_conn(&connection, id)?;
            }
            self.load_card(&connection, id)?
                .ok_or_else(|| KanbanError::NotFound(id.to_owned()))
        })();
        finish_transaction(&connection, result)
    }

    /// Поставить карточку в ожидание внешнего блокера (другая доска/команда).
    ///
    /// Сама карточка уходит в `blocked` с причиной, но исполнитель не ждёт: он берёт другую работу
    /// из очереди. Когда блокер будет влит, карточка вернётся в `ready` автоматически.
    ///
    /// # Errors
    ///
    /// [`KanbanError::NotFound`], [`KanbanError::Rule`] при блокировке в саму себя.
    pub fn add_blocker(
        &self,
        card_id: &str,
        blocker_card_id: &str,
        blocker_board_id: &str,
    ) -> Result<Card, KanbanError> {
        if card_id == blocker_card_id {
            return Err(KanbanError::Rule(
                "карточка не может блокировать саму себя".to_owned(),
            ));
        }
        let connection = self.lock();
        let card = self
            .load_card(&connection, card_id)?
            .ok_or_else(|| KanbanError::NotFound(card_id.to_owned()))?;
        connection.execute(
            "INSERT OR IGNORE INTO card_blockers
                (card_id, blocker_card_id, blocker_board_id, created_at_ms, resolved_at_ms)
             VALUES (?1, ?2, ?3, ?4, NULL)",
            params![card_id, blocker_card_id, blocker_board_id, now_ms()],
        )?;
        if card.column != Column::Blocked && card.column != Column::Done {
            connection.execute(
                "UPDATE cards SET column_key = 'blocked', owner = NULL,
                                  blocked_reason = ?1, version = version + 1, updated_at_ms = ?2
                  WHERE id = ?3",
                params![
                    format!("ждём карточку {blocker_card_id} (доска {blocker_board_id})"),
                    now_ms(),
                    card_id
                ],
            )?;
        }
        self.record_event(
            &connection,
            &card.board_id,
            Some(card_id),
            "card.blocked_by_external",
            "api",
            &serde_json::json!({
                "blocker_card_id": blocker_card_id,
                "blocker_board_id": blocker_board_id
            })
            .to_string(),
        )?;
        self.load_card(&connection, card_id)?
            .ok_or_else(|| KanbanError::NotFound(card_id.to_owned()))
    }

    /// Блокеры карточки (включая снятые).
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn blockers(&self, card_id: &str) -> Result<Vec<CardBlocker>, KanbanError> {
        let connection = self.lock();
        let mut statement = connection.prepare(
            "SELECT card_id, blocker_card_id, blocker_board_id, created_at_ms, resolved_at_ms
               FROM card_blockers WHERE card_id = ?1 ORDER BY created_at_ms",
        )?;
        let blockers = statement
            .query_map(params![card_id], |row| {
                Ok(CardBlocker {
                    card_id: row.get(0)?,
                    blocker_card_id: row.get(1)?,
                    blocker_board_id: row.get(2)?,
                    created_at_ms: row.get(3)?,
                    resolved_at_ms: row.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(blockers)
    }

    /// Снять блокеры, закрытые этой карточкой, и вернуть в очередь освободившиеся карточки.
    ///
    /// Вызывается при переводе карточки в `merged`: карточка, у которой больше нет открытых
    /// блокеров, возвращается в `ready` и снова доступна для claim.
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn release_blocked_by(&self, blocker_card_id: &str) -> Result<Vec<Card>, KanbanError> {
        let connection = self.lock();
        self.release_blocked_by_conn(&connection, blocker_card_id)
    }

    /// То же без повторного захвата блокировки (вызывается из `move_card`).
    fn release_blocked_by_conn(
        &self,
        connection: &Connection,
        blocker_card_id: &str,
    ) -> Result<Vec<Card>, KanbanError> {
        let now = now_ms();
        connection.execute(
            "UPDATE card_blockers SET resolved_at_ms = ?1
              WHERE blocker_card_id = ?2 AND resolved_at_ms IS NULL",
            params![now, blocker_card_id],
        )?;
        let mut statement = connection
            .prepare("SELECT DISTINCT card_id FROM card_blockers WHERE blocker_card_id = ?1")?;
        let candidates = statement
            .query_map(params![blocker_card_id], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(statement);

        let mut released = Vec::new();
        for card_id in candidates {
            let open: i64 = connection.query_row(
                "SELECT COUNT(*) FROM card_blockers WHERE card_id = ?1 AND resolved_at_ms IS NULL",
                params![card_id],
                |row| row.get(0),
            )?;
            if open > 0 {
                continue;
            }
            let card = match self.load_card(connection, &card_id)? {
                Some(card) => card,
                None => continue,
            };
            if card.column != Column::Blocked {
                continue;
            }
            connection.execute(
                "UPDATE cards SET column_key = 'ready', blocked_reason = NULL, owner = NULL,
                                  version = version + 1, updated_at_ms = ?1
                  WHERE id = ?2",
                params![now, card_id],
            )?;
            self.record_event(
                connection,
                &card.board_id,
                Some(&card_id),
                "card.unblocked",
                "scheduler",
                &serde_json::json!({ "by_card": blocker_card_id }).to_string(),
            )?;
            if let Some(updated) = self.load_card(connection, &card_id)? {
                released.push(updated);
            }
        }
        Ok(released)
    }

    /// Взять следующую работу для роли: атомарный claim с проверкой WIP.
    ///
    /// Выбирает `ready`-карточку без незакрытых зависимостей (сначала приоритет, затем возраст),
    /// переводит её в `in-progress` и назначает владельцем `owner`.
    ///
    /// # Errors
    ///
    /// [`KanbanError::WipLimit`], если свободных слотов нет; ошибки базы.
    pub fn claim_next(
        &self,
        board_id: &str,
        role: &str,
        owner: &str,
    ) -> Result<Option<Card>, KanbanError> {
        let connection = self.lock();
        connection.execute_batch("BEGIN IMMEDIATE")?;
        let result = (|| -> Result<Option<Card>, KanbanError> {
            let board = self
                .board_ref(&connection, board_id)?
                .ok_or_else(|| KanbanError::NotFound(board_id.to_owned()))?;
            let busy = self.wip_used_inner(&connection, board_id)?;
            if busy >= board.wip_limit {
                return Err(KanbanError::WipLimit(board.wip_limit));
            }

            let candidate: Option<String> = connection
                .query_row(
                    "SELECT c.id FROM cards c
                      WHERE c.board_id = ?1 AND c.column_key = 'ready'
                        AND (c.role = ?2 OR c.role IS NULL)
                        AND NOT EXISTS (
                              SELECT 1 FROM card_deps d
                                JOIN cards dep ON dep.id = d.depends_on
                               WHERE d.card_id = c.id AND dep.column_key != 'merged')
                      ORDER BY c.priority DESC, c.created_at_ms
                      LIMIT 1",
                    params![board_id, role],
                    |row| row.get(0),
                )
                .optional()?;

            let Some(card_id) = candidate else {
                return Ok(None);
            };
            connection.execute(
                "UPDATE cards
                    SET column_key = 'in-progress', owner = ?1, version = version + 1,
                        updated_at_ms = ?2, leased_at_ms = ?2, attempts = attempts + 1,
                        review_started_at_ms = NULL
                  WHERE id = ?3",
                params![owner, now_ms(), card_id],
            )?;
            self.record_event(
                &connection,
                board_id,
                Some(&card_id),
                "card.claimed",
                owner,
                "{}",
            )?;
            self.load_card(&connection, &card_id)
        })();
        finish_transaction(&connection, result)
    }

    /// Вернуть карточку в `ready` (NACK) с причиной.
    ///
    /// # Errors
    ///
    /// [`KanbanError::Rule`], если карточка не в работе.
    pub fn nack(&self, id: &str, reason: &str, actor: &str) -> Result<Card, KanbanError> {
        let connection = self.lock();
        let card = self
            .load_card(&connection, id)?
            .ok_or_else(|| KanbanError::NotFound(id.to_owned()))?;
        if card.column != Column::InProgress {
            return Err(KanbanError::Rule(
                "вернуть в ready можно только карточку из in-progress".to_owned(),
            ));
        }
        connection.execute(
            "UPDATE cards SET column_key = 'ready', owner = NULL, version = version + 1,
                              updated_at_ms = ?1 WHERE id = ?2",
            params![now_ms(), id],
        )?;
        self.record_event(
            &connection,
            &card.board_id,
            Some(id),
            "card.nacked",
            actor,
            &serde_json::json!({ "reason": reason }).to_string(),
        )?;
        self.load_card(&connection, id)?
            .ok_or_else(|| KanbanError::NotFound(id.to_owned()))
    }

    /// Отметить критерий приёмки выполненным.
    ///
    /// # Errors
    ///
    /// [`KanbanError::Rule`], если критерия нет.
    pub fn complete_acceptance(&self, card_id: &str, position: usize) -> Result<Card, KanbanError> {
        let connection = self.lock();
        let changed = connection.execute(
            "UPDATE card_acceptance SET done = 1 WHERE card_id = ?1 AND position = ?2",
            params![card_id, position as i64],
        )?;
        if changed == 0 {
            return Err(KanbanError::Rule(format!(
                "у карточки нет критерия приёмки #{position}"
            )));
        }
        connection.execute(
            "UPDATE cards SET version = version + 1, updated_at_ms = ?1 WHERE id = ?2",
            params![now_ms(), card_id],
        )?;
        self.load_card(&connection, card_id)?
            .ok_or_else(|| KanbanError::NotFound(card_id.to_owned()))
    }

    /// Продлить аренду карточки, которая в работе.
    ///
    /// # Errors
    ///
    /// [`KanbanError::Rule`], если карточка не в работе.
    pub fn renew_lease(&self, id: &str) -> Result<Card, KanbanError> {
        let connection = self.lock();
        let card = self
            .load_card(&connection, id)?
            .ok_or_else(|| KanbanError::NotFound(id.to_owned()))?;
        if card.column != Column::InProgress {
            return Err(KanbanError::Rule(
                "продлить аренду можно только у карточки в работе".to_owned(),
            ));
        }
        connection.execute(
            "UPDATE cards SET leased_at_ms = ?1, updated_at_ms = ?1 WHERE id = ?2",
            params![now_ms(), id],
        )?;
        self.record_event(
            &connection,
            &card.board_id,
            Some(id),
            "card.lease_renewed",
            "api",
            "{}",
        )?;
        self.load_card(&connection, id)?
            .ok_or_else(|| KanbanError::NotFound(id.to_owned()))
    }

    /// Освободить карточки с истёкшей арендой.
    ///
    /// Карточка возвращается в `ready`, `attempts` уже увеличен при клейме. После
    /// [`MAX_ATTEMPTS`] попыток карточка уходит в `blocked` (dead-letter): автоматика её больше не берёт.
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn expire_leases(
        &self,
        board_id: &str,
        lease_ttl_ms: i64,
    ) -> Result<Vec<Card>, KanbanError> {
        let connection = self.lock();
        connection.execute_batch("BEGIN IMMEDIATE")?;
        let result = (|| -> Result<Vec<Card>, KanbanError> {
            let now = now_ms();
            let mut released = Vec::new();
            let mut statement = connection.prepare(
                "SELECT id FROM cards
                  WHERE board_id = ?1 AND column_key = 'in-progress'
                    AND leased_at_ms IS NOT NULL AND leased_at_ms <= ?2",
            )?;
            let ids = statement
                .query_map(params![board_id, now - lease_ttl_ms], |row| {
                    row.get::<_, String>(0)
                })?
                .collect::<Result<Vec<_>, _>>()?;
            drop(statement);

            for id in ids {
                let card = self
                    .load_card(&connection, &id)?
                    .ok_or_else(|| KanbanError::NotFound(id.clone()))?;
                if card.attempts as usize > MAX_ATTEMPTS {
                    connection.execute(
                        "UPDATE cards SET column_key = 'blocked', owner = NULL, leased_at_ms = NULL,
                                          blocked_reason = 'превышено число попыток',
                                          version = version + 1, updated_at_ms = ?1
                          WHERE id = ?2",
                        params![now, id],
                    )?;
                    self.record_event(
                        &connection,
                        board_id,
                        Some(&id),
                        "card.dead_letter",
                        "scheduler",
                        &serde_json::json!({ "attempts": card.attempts }).to_string(),
                    )?;
                } else {
                    connection.execute(
                        "UPDATE cards SET column_key = 'ready', owner = NULL, leased_at_ms = NULL,
                                          version = version + 1, updated_at_ms = ?1
                          WHERE id = ?2",
                        params![now, id],
                    )?;
                    self.record_event(
                        &connection,
                        board_id,
                        Some(&id),
                        "card.lease_expired",
                        "scheduler",
                        &serde_json::json!({ "attempts": card.attempts }).to_string(),
                    )?;
                }
                if let Some(card) = self.load_card(&connection, &id)? {
                    released.push(card);
                }
            }
            Ok(released)
        })();
        finish_transaction(&connection, result)
    }

    /// Возраст карточек на ревью: кандидаты на эскалацию (ADR-0004 §SLA).
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn gate_aging(&self, board_id: &str) -> Result<Vec<(String, i64)>, KanbanError> {
        let connection = self.lock();
        self.gate_aging_inner(&connection, board_id)
    }

    /// Возраст карточек на ревью без повторного захвата блокировки.
    fn gate_aging_inner(
        &self,
        connection: &Connection,
        board_id: &str,
    ) -> Result<Vec<(String, i64)>, KanbanError> {
        let now = now_ms();
        let mut statement = connection.prepare(
            "SELECT id, review_started_at_ms FROM cards
              WHERE board_id = ?1 AND column_key = 'in-review' AND review_started_at_ms IS NOT NULL
              ORDER BY review_started_at_ms",
        )?;
        let rows = statement
            .query_map(params![board_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .map(|(id, started)| (id, now - started))
            .collect())
    }

    /// Создать события SLA по старению гейтов: пинг, передача, инцидент.
    ///
    /// Пороговые значения передаются явно, чтобы поведение было тестируемым без ожидания часов.
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn check_sla(
        &self,
        board_id: &str,
        ping_ms: i64,
        reassign_ms: i64,
        incident_ms: i64,
    ) -> Result<Vec<(String, &'static str)>, KanbanError> {
        let connection = self.lock();
        let mut produced = Vec::new();
        for (card_id, age) in self.gate_aging_inner(&connection, board_id)? {
            let level = if age >= incident_ms {
                "gate.incident"
            } else if age >= reassign_ms {
                "gate.reassign"
            } else if age >= ping_ms {
                "gate.ping"
            } else {
                continue;
            };
            // Не дублируем событие того же уровня: проверяем последнее событие карточки.
            let last: Option<String> = connection
                .query_row(
                    "SELECT type FROM card_events WHERE card_id = ?1 AND type LIKE 'gate.%'
                      ORDER BY seq DESC LIMIT 1",
                    params![card_id],
                    |row| row.get(0),
                )
                .optional()?;
            if last.as_deref() == Some(level) {
                continue;
            }
            self.record_event(
                &connection,
                board_id,
                Some(&card_id),
                level,
                "scheduler",
                &serde_json::json!({ "age_ms": age }).to_string(),
            )?;
            produced.push((card_id.clone(), level));
        }
        Ok(produced)
    }

    /// События доски начиная с `since` (для SSE).
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn events(
        &self,
        board_id: &str,
        since: i64,
        limit: usize,
    ) -> Result<Vec<CardEvent>, KanbanError> {
        let connection = self.lock();
        let mut statement = connection.prepare(
            "SELECT seq, card_id, type, actor, payload, created_at_ms FROM card_events
              WHERE board_id = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3",
        )?;
        let events = statement
            .query_map(params![board_id, since, limit as i64], |row| {
                Ok(CardEvent {
                    seq: row.get(0)?,
                    card_id: row.get(1)?,
                    event_type: row.get(2)?,
                    actor: row.get(3)?,
                    payload: row.get(4)?,
                    created_at_ms: row.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(events)
    }

    /// Сколько карточек занимают WIP-слоты.
    ///
    /// # Errors
    ///
    /// Ошибки SQLite.
    pub fn wip_used(&self, board_id: &str) -> Result<usize, KanbanError> {
        let connection = self.lock();
        self.wip_used_inner(&connection, board_id)
    }

    fn wip_used_inner(
        &self,
        connection: &Connection,
        board_id: &str,
    ) -> Result<usize, KanbanError> {
        let count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM cards WHERE board_id = ?1 AND column_key IN ('in-progress', 'in-review', 'testing', 'ready-to-merge')",
            params![board_id],
            |row| row.get(0),
        )?;
        Ok(count as usize)
    }

    /// Проверить допустимость перехода.
    fn validate_transition(
        &self,
        connection: &Connection,
        card: &Card,
        to: Column,
    ) -> Result<(), KanbanError> {
        let allowed = match (card.column, to) {
            (Column::Backlog, Column::Ready) => true,
            (Column::Ready, Column::InProgress) => true,
            (Column::InProgress, Column::Review) => true,
            (Column::Review, Column::InProgress) => true,
            (Column::Review, Column::Testing) => true,
            (Column::Review, Column::Done) => true,
            (Column::Testing, Column::ReadyToMerge) => true,
            (Column::Testing, Column::InProgress) => true,
            (Column::ReadyToMerge, Column::Done) => true,
            (Column::ReadyToMerge, Column::InProgress) => true,
            (Column::InProgress, Column::Ready) => true,
            (Column::Blocked, Column::Ready) => true,
            (_, Column::Blocked) => card.column != Column::Done && card.column != Column::Backlog,
            _ => false,
        };
        if !allowed {
            return Err(KanbanError::Rule(format!(
                "переход {} → {} не разрешён",
                card.column.as_str(),
                to.as_str()
            )));
        }

        if to.counts_for_wip() && !card.column.counts_for_wip() {
            let board = self
                .board_ref(connection, &card.board_id)?
                .ok_or_else(|| KanbanError::NotFound(card.board_id.clone()))?;
            let used = self.wip_used_inner(connection, &card.board_id)?;
            if used >= board.wip_limit {
                return Err(KanbanError::WipLimit(board.wip_limit));
            }
        }

        if to == Column::InProgress && !card.depends.is_empty() {
            for dependency in &card.depends {
                let column: Option<String> = connection
                    .query_row(
                        "SELECT column_key FROM cards WHERE id = ?1",
                        params![dependency],
                        |row| row.get(0),
                    )
                    .optional()?;
                if column.as_deref() != Some("done") {
                    return Err(KanbanError::Rule(format!(
                        "зависимость {dependency} ещё не закрыта"
                    )));
                }
            }
        }

        if to == Column::Review {
            if card.acceptance.is_empty() {
                return Err(KanbanError::Rule(
                    "карточка без критериев приёмки не может уйти на ревью".to_owned(),
                ));
            }
            if card.owner.is_none() {
                return Err(KanbanError::Rule("у карточки нет владельца".to_owned()));
            }
        }

        if to == Column::Done && !card.acceptance.iter().all(|item| item.done) {
            return Err(KanbanError::Rule(
                "не все критерии приёмки закрыты".to_owned(),
            ));
        }
        Ok(())
    }

    fn board_ref(
        &self,
        connection: &Connection,
        board_id: &str,
    ) -> Result<Option<Board>, KanbanError> {
        Ok(connection
            .query_row(
                "SELECT id, workspace_id, name, wip_limit, team_id, created_at_ms FROM boards WHERE id = ?1",
                params![board_id],
                |row| {
                    Ok(Board {
                        id: row.get(0)?,
                        workspace_id: row.get(1)?,
                        name: row.get(2)?,
                        wip_limit: row.get::<_, i64>(3)? as usize,
                        team_id: row.get(4)?,
                        created_at_ms: row.get(5)?,
                    })
                },
            )
            .optional()?)
    }

    fn load_card(&self, connection: &Connection, id: &str) -> Result<Option<Card>, KanbanError> {
        let row = connection
            .query_row(
                "SELECT id, board_id, column_key, position, title, description, owner, role,
                        priority, version, session_id, branch, blocked_reason,
                        created_at_ms, updated_at_ms, attempts, leased_at_ms,
                        review_started_at_ms, external_id, tokens, note, worktree, spec,
                        external_updated
                   FROM cards WHERE id = ?1",
                params![id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, Option<String>>(6)?,
                        row.get::<_, Option<String>>(7)?,
                        row.get::<_, i64>(8)?,
                        row.get::<_, i64>(9)?,
                        row.get::<_, Option<String>>(10)?,
                        row.get::<_, Option<String>>(11)?,
                        row.get::<_, Option<String>>(12)?,
                        row.get::<_, i64>(13)?,
                        row.get::<_, i64>(14)?,
                        row.get::<_, i64>(15)?,
                        row.get::<_, Option<i64>>(16)?,
                        row.get::<_, Option<i64>>(17)?,
                        row.get::<_, Option<String>>(18)?,
                        row.get::<_, i64>(19)?,
                        row.get::<_, Option<String>>(20)?,
                        row.get::<_, Option<String>>(21)?,
                        row.get::<_, Option<String>>(22)?,
                        row.get::<_, Option<String>>(23)?,
                    ))
                },
            )
            .optional()?;
        let Some((
            id,
            board_id,
            column,
            position,
            title,
            description,
            owner,
            role,
            priority,
            version,
            session_id,
            branch,
            blocked_reason,
            created_at_ms,
            updated_at_ms,
            attempts,
            leased_at_ms,
            review_started_at_ms,
            external_id,
            tokens,
            note,
            worktree,
            spec,
            external_updated,
        )) = row
        else {
            return Ok(None);
        };

        let mut statement = connection.prepare(
            "SELECT text, done FROM card_acceptance WHERE card_id = ?1 ORDER BY position",
        )?;
        let acceptance = statement
            .query_map(params![id], |row| {
                Ok(Acceptance {
                    text: row.get(0)?,
                    done: row.get::<_, i64>(1)? != 0,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let mut statement = connection
            .prepare("SELECT depends_on FROM card_deps WHERE card_id = ?1 ORDER BY depends_on")?;
        let depends = statement
            .query_map(params![id], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(Some(Card {
            id,
            board_id,
            column: Column::parse(&column)?,
            position,
            title,
            description,
            owner,
            role,
            priority,
            version: version as u32,
            session_id,
            branch,
            blocked_reason,
            created_at_ms,
            updated_at_ms,
            attempts: attempts as u32,
            leased_at_ms,
            review_started_at_ms,
            external_id,
            tokens,
            note,
            worktree,
            spec,
            external_updated,
            acceptance,
            depends,
        }))
    }

    fn record_event(
        &self,
        connection: &Connection,
        board_id: &str,
        card_id: Option<&str>,
        event_type: &str,
        actor: &str,
        payload: &str,
    ) -> Result<(), KanbanError> {
        connection.execute(
            "INSERT INTO card_events (board_id, card_id, type, actor, payload, created_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![board_id, card_id, event_type, actor, payload, now_ms()],
        )?;
        Ok(())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Завершить транзакцию: commit при успехе, rollback при ошибке.
fn finish_transaction<T>(
    connection: &Connection,
    result: Result<T, KanbanError>,
) -> Result<T, KanbanError> {
    match result {
        Ok(value) => {
            connection.execute_batch("COMMIT")?;
            Ok(value)
        }
        Err(error) => {
            let _ = connection.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}

/// Случайный суффикс идентификатора.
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

    fn board(store: &KanbanStore, wip: usize) -> Board {
        store.create_board("ws-1", "проект", wip).expect("доска")
    }

    fn card(store: &KanbanStore, board_id: &str, title: &str) -> Card {
        store
            .create_card(NewCard {
                board_id: board_id.to_owned(),
                title: title.to_owned(),
                description: String::new(),
                role: Some("worker".to_owned()),
                priority: 0,
                acceptance: vec!["готово".to_owned()],
                depends: Vec::new(),
                session_id: None,
                branch: None,
            })
            .expect("карточка")
    }

    fn to_ready(store: &KanbanStore, id: &str) {
        store
            .move_card(id, Column::Ready, "manager", None)
            .expect("ready");
    }

    #[tokio::test]
    async fn wip_limit_is_enforced_on_server() {
        let store = KanbanStore::open_in_memory().expect("база");
        let board = board(&store, 1);
        let first = card(&store, &board.id, "первая");
        let second = card(&store, &board.id, "вторая");
        to_ready(&store, &first.id);
        to_ready(&store, &second.id);

        let claimed = store
            .claim_next(&board.id, "worker", "worker-1")
            .expect("claim")
            .expect("карточка есть");
        assert_eq!(claimed.id, first.id);
        assert_eq!(claimed.column, Column::InProgress);
        assert_eq!(claimed.owner.as_deref(), Some("worker-1"));

        // Второй слот занят — claim и прямой переход отклоняются.
        let error = store
            .claim_next(&board.id, "worker", "worker-2")
            .expect_err("WIP");
        assert!(matches!(error, KanbanError::WipLimit(1)));

        let error = store
            .move_card(&second.id, Column::InProgress, "worker-2", None)
            .expect_err("WIP");
        assert!(matches!(error, KanbanError::WipLimit(1)));
    }

    #[tokio::test]
    async fn dependencies_block_ready_work() {
        let store = KanbanStore::open_in_memory().expect("база");
        let board = board(&store, 3);
        let dependency = card(&store, &board.id, "зависимость");
        let dependent = store
            .create_card(NewCard {
                board_id: board.id.clone(),
                title: "зависимая".to_owned(),
                description: String::new(),
                role: Some("worker".to_owned()),
                priority: 10,
                acceptance: vec!["готово".to_owned()],
                depends: vec![dependency.id.clone()],
                session_id: None,
                branch: None,
            })
            .expect("карточка");

        to_ready(&store, &dependency.id);
        to_ready(&store, &dependent.id);

        // Приоритет выше, но зависимость не закрыта — claim берёт зависимость.
        let claimed = store
            .claim_next(&board.id, "worker", "worker-1")
            .expect("claim")
            .expect("карточка");
        assert_eq!(claimed.id, dependency.id);

        // Прямой переход зависимой в работу запрещён.
        let error = store
            .move_card(&dependent.id, Column::InProgress, "worker-1", None)
            .expect_err("зависимость");
        assert!(matches!(error, KanbanError::Rule(_)));
    }

    #[tokio::test]
    async fn review_requires_acceptance_and_owner() {
        let store = KanbanStore::open_in_memory().expect("база");
        let board = board(&store, 3);
        let no_acceptance = store
            .create_card(NewCard {
                board_id: board.id.clone(),
                title: "без критериев".to_owned(),
                description: String::new(),
                role: None,
                priority: 0,
                acceptance: Vec::new(),
                depends: Vec::new(),
                session_id: None,
                branch: None,
            })
            .expect("карточка");
        to_ready(&store, &no_acceptance.id);
        store
            .claim_next(&board.id, "worker", "worker-1")
            .expect("claim");

        let error = store
            .move_card(&no_acceptance.id, Column::Review, "worker-1", None)
            .expect_err("нет критериев");
        assert!(matches!(error, KanbanError::Rule(_)));
    }

    #[tokio::test]
    async fn done_requires_all_acceptance_done() {
        let store = KanbanStore::open_in_memory().expect("база");
        let board = board(&store, 3);
        let card = card(&store, &board.id, "работа");
        to_ready(&store, &card.id);
        store
            .claim_next(&board.id, "worker", "worker-1")
            .expect("claim");
        store
            .move_card(&card.id, Column::Review, "worker-1", None)
            .expect("review");

        let error = store
            .move_card(&card.id, Column::Done, "reviewer", None)
            .expect_err("критерий не закрыт");
        assert!(matches!(error, KanbanError::Rule(_)));

        store.complete_acceptance(&card.id, 0).expect("критерий");
        let done = store
            .move_card(&card.id, Column::Done, "reviewer", None)
            .expect("done");
        assert_eq!(done.column, Column::Done);
    }

    #[tokio::test]
    async fn version_conflict_is_reported() {
        let store = KanbanStore::open_in_memory().expect("база");
        let board = board(&store, 3);
        let card = card(&store, &board.id, "версия");
        let updated = store
            .move_card(&card.id, Column::Ready, "manager", Some(1))
            .expect("ready");
        assert_eq!(updated.version, 2);

        let error = store
            .move_card(&card.id, Column::InProgress, "worker", Some(1))
            .expect_err("устаревшая версия");
        assert!(matches!(error, KanbanError::VersionConflict { .. }));
    }

    #[tokio::test]
    async fn nack_returns_card_to_ready() {
        let store = KanbanStore::open_in_memory().expect("база");
        let board = board(&store, 1);
        let card = card(&store, &board.id, "возврат");
        to_ready(&store, &card.id);
        store
            .claim_next(&board.id, "worker", "worker-1")
            .expect("claim");

        let nacked = store
            .nack(&card.id, "не хватает доступа", "worker-1")
            .expect("nack");
        assert_eq!(nacked.column, Column::Ready);
        assert!(nacked.owner.is_none());
        assert_eq!(store.wip_used(&board.id).expect("wip"), 0);
    }
}

#[cfg(test)]
mod lease_tests {
    use super::*;

    fn setup() -> (KanbanStore, Board) {
        let store = KanbanStore::open_in_memory().expect("база");
        let board = store.create_board("ws-1", "проект", 3).expect("доска");
        (store, board)
    }

    fn ready_card(store: &KanbanStore, board_id: &str, title: &str) -> Card {
        let card = store
            .create_card(NewCard {
                board_id: board_id.to_owned(),
                title: title.to_owned(),
                description: String::new(),
                role: Some("worker".to_owned()),
                priority: 0,
                acceptance: vec!["готово".to_owned()],
                depends: Vec::new(),
                session_id: None,
                branch: None,
            })
            .expect("карточка");
        store
            .move_card(&card.id, Column::Ready, "manager", None)
            .expect("ready")
    }

    #[test]
    fn expired_lease_returns_card_to_ready() {
        let (store, board) = setup();
        let card = ready_card(&store, &board.id, "работа");
        let claimed = store
            .claim_next(&board.id, "worker", "worker-1")
            .expect("claim")
            .expect("карточка");
        assert_eq!(claimed.attempts, 1);

        // Аренда «истекла»: TTL = 0.
        let released = store.expire_leases(&board.id, 0).expect("истечение");
        assert_eq!(released.len(), 1);
        assert_eq!(released[0].column, Column::Ready);
        assert!(released[0].owner.is_none());

        // Сигнатура в БД подтверждает.
        let fresh = store.get_card(&card.id).expect("чтение").expect("есть");
        assert_eq!(fresh.column, Column::Ready);
    }

    #[test]
    fn attempts_above_limit_go_to_dead_letter() {
        let (store, board) = setup();
        let card = ready_card(&store, &board.id, "проблемная");

        for _ in 0..=MAX_ATTEMPTS {
            let claimed = store
                .claim_next(&board.id, "worker", "worker-1")
                .expect("claim")
                .expect("карточка");
            assert_eq!(claimed.id, card.id);
            store.expire_leases(&board.id, 0).expect("истечение");
        }

        let stored = store.get_card(&card.id).expect("чтение").expect("есть");
        assert_eq!(stored.column, Column::Blocked);
        assert_eq!(
            stored.blocked_reason.as_deref(),
            Some("превышено число попыток")
        );
    }

    #[test]
    fn sla_events_are_emitted_once_per_level() {
        let (store, board) = setup();
        let card = ready_card(&store, &board.id, "на ревью");
        store
            .claim_next(&board.id, "worker", "worker-1")
            .expect("claim");
        store
            .move_card(&card.id, Column::Review, "worker-1", None)
            .expect("review");

        // Порог пина — 0: сразу срабатывает.
        let produced = store
            .check_sla(&board.id, 0, 10_000_000, 20_000_000)
            .expect("sla");
        assert_eq!(produced.len(), 1);
        assert_eq!(produced[0].1, "gate.ping");

        // Повтор не дублирует событие того же уровня.
        let again = store
            .check_sla(&board.id, 0, 10_000_000, 20_000_000)
            .expect("sla");
        assert!(again.is_empty());
    }

    #[test]
    fn events_are_streamed_by_seq() {
        let (store, board) = setup();
        let card = ready_card(&store, &board.id, "события");
        let first_batch = store.events(&board.id, 0, 100).expect("события");
        assert!(
            first_batch
                .iter()
                .any(|event| event.event_type == "card.created")
        );

        let last_seq = first_batch.last().expect("событие").seq;
        store
            .move_card(&card.id, Column::InProgress, "worker-1", None)
            .expect("в работу");
        let fresh = store.events(&board.id, last_seq, 100).expect("события");
        assert_eq!(fresh.len(), 1);
        assert!(fresh[0].event_type.contains("moved"));
    }
}

#[cfg(test)]
mod blocker_tests {
    use super::*;

    fn store() -> KanbanStore {
        KanbanStore::open_in_memory().expect("база")
    }

    fn card(store: &KanbanStore, board_id: &str, title: &str) -> Card {
        let card = store
            .create_card(NewCard {
                board_id: board_id.to_owned(),
                title: title.to_owned(),
                description: String::new(),
                role: Some("worker".to_owned()),
                priority: 0,
                acceptance: vec!["готово".to_owned()],
                depends: Vec::new(),
                session_id: None,
                branch: None,
            })
            .expect("карточка");
        store
            .move_card(&card.id, Column::Ready, "manager", None)
            .expect("ready")
    }

    #[test]
    fn external_blocker_moves_card_to_blocked() {
        let store = store();
        let backend = store.create_board("ws-backend", "backend", 3).expect("1");
        let frontend = store.create_board("ws-frontend", "frontend", 3).expect("2");
        let api = card(&store, &backend.id, "ручка");
        let view = card(&store, &frontend.id, "экран");

        let blocked = store
            .add_blocker(&view.id, &api.id, &backend.id)
            .expect("блокер");
        assert_eq!(blocked.column, Column::Blocked);
        assert!(blocked.blocked_reason.unwrap_or_default().contains(&api.id));

        let blockers = store.blockers(&view.id).expect("блокеры");
        assert_eq!(blockers.len(), 1);
        assert_eq!(blockers[0].blocker_board_id, backend.id);
        assert!(blockers[0].resolved_at_ms.is_none());
    }

    #[test]
    fn merging_blocker_releases_dependent_card() {
        let store = store();
        let backend = store.create_board("ws-backend", "backend", 3).expect("1");
        let frontend = store.create_board("ws-frontend", "frontend", 3).expect("2");
        let api = card(&store, &backend.id, "ручка");
        let view = card(&store, &frontend.id, "экран");
        store
            .add_blocker(&view.id, &api.id, &backend.id)
            .expect("блокер");

        // Ведём блокер до merged.
        for to in [
            Column::InProgress,
            Column::Review,
            Column::Testing,
            Column::ReadyToMerge,
        ] {
            store.move_card(&api.id, to, "worker", None).expect("шаг");
        }
        store.complete_acceptance(&api.id, 0).expect("критерий");
        store
            .move_card(&api.id, Column::Done, "manager", None)
            .expect("merge");

        let released_card = store.get_card(&view.id).expect("чтение").expect("есть");
        assert_eq!(
            released_card.column,
            Column::Ready,
            "зависимая вернулась в очередь"
        );
        assert!(released_card.blocked_reason.is_none());
        let blockers = store.blockers(&view.id).expect("блокеры");
        assert!(blockers[0].resolved_at_ms.is_some());
    }

    #[test]
    fn two_blockers_require_both_to_release() {
        let store = store();
        let backend = store.create_board("ws-backend", "backend", 3).expect("1");
        let frontend = store.create_board("ws-frontend", "frontend", 3).expect("2");
        let first = card(&store, &backend.id, "ручка 1");
        let second = card(&store, &backend.id, "ручка 2");
        let view = card(&store, &frontend.id, "экран");
        store
            .add_blocker(&view.id, &first.id, &backend.id)
            .expect("1");
        store
            .add_blocker(&view.id, &second.id, &backend.id)
            .expect("2");

        let released = store.release_blocked_by(&first.id).expect("освобождение");
        assert!(released.is_empty(), "второй блокер ещё открыт");
        let still = store.get_card(&view.id).expect("чтение").expect("есть");
        assert_eq!(still.column, Column::Blocked);

        let released = store.release_blocked_by(&second.id).expect("освобождение");
        assert_eq!(released.len(), 1);
        assert_eq!(released[0].id, view.id);
    }
}
