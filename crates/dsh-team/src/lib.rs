//! Команды: лид, участники, приём заявок и статус работы (ADR-0019).
//!
//! Команда отвечает на вопрос «кто отвечает за эту работу», не смешиваясь с воркспейсом («где»).
//! Доска принадлежит команде: две команды в одном репозитории не должны драться за один WIP-лимит.
//!
//! Заявка на работу — отдельная сущность (не сообщение): у неё есть статус, дедлайн рассмотрения
//! и связь с карточкой, появившейся после `accept`.

use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use dsh_kanban::{Column, ImportCard, KanbanStore};

/// Статус заявки.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestStatus {
    /// Новая, ждёт рассмотрения лидом.
    New,
    /// Нужно уточнение у заявителя.
    Clarify,
    /// Принята: создана карточка.
    Accepted,
    /// Отклонена с причиной.
    Rejected,
}

impl RequestStatus {
    /// Строковое значение.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Clarify => "clarify",
            Self::Accepted => "accepted",
            Self::Rejected => "rejected",
        }
    }

    /// Разобрать из строки.
    #[must_use]
    pub fn parse(value: &str) -> Self {
        match value {
            "clarify" => Self::Clarify,
            "accepted" => Self::Accepted,
            "rejected" => Self::Rejected,
            _ => Self::New,
        }
    }

    /// Ждёт ли заявка решения.
    #[must_use]
    pub fn is_open(self) -> bool {
        matches!(self, Self::New | Self::Clarify)
    }
}

/// Участник команды.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMember {
    /// Сессия.
    pub session_id: String,
    /// Роль в команде (`worker`, `reviewer`, `tester`, `orchestrator`).
    pub role: String,
    /// Сколько карточек может вести одновременно (0 — по WIP доски).
    pub capacity: u32,
}

/// Команда.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Team {
    /// Идентификатор.
    pub id: String,
    /// Воркспейс, в котором работает команда.
    pub workspace_id: String,
    /// Имя.
    pub name: String,
    /// Лид — сессия с пресетом оркестратора.
    pub lead_session_id: String,
    /// Доска команды.
    pub board_id: String,
    /// WIP-лимит доски команды.
    pub wip_limit: usize,
    /// Участники.
    pub members: Vec<TeamMember>,
    /// Время создания, ms UNIX.
    pub created_at_ms: i64,
}

/// Вид встречи.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeetingKind {
    /// Ежедневная сверка.
    Daily,
    /// Разбор итогов периода.
    Review,
    /// Планирование периода.
    Planning,
    /// Ретроспектива.
    Retro,
}

impl MeetingKind {
    /// Строковое значение.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Daily => "daily",
            Self::Review => "review",
            Self::Planning => "planning",
            Self::Retro => "retro",
        }
    }

    /// Разобрать из строки.
    #[must_use]
    pub fn parse(value: &str) -> Self {
        match value {
            "review" => Self::Review,
            "planning" => Self::Planning,
            "retro" => Self::Retro,
            _ => Self::Daily,
        }
    }
}

/// Решение, принятое на встрече.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetingDecision {
    /// Вид: `decision`, `blocker_resolution`, `goal_change`, `card_create`.
    pub kind: String,
    /// Текст решения.
    pub text: String,
    /// Ссылка: карточка, блокер, цель.
    #[serde(default)]
    pub reference: Option<String>,
}

/// Встреча команды.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meeting {
    /// Идентификатор.
    pub id: String,
    /// Команда.
    pub team_id: String,
    /// Вид.
    pub kind: MeetingKind,
    /// Повестка.
    pub agenda: Vec<String>,
    /// Участники (сессии).
    pub participants: Vec<String>,
    /// Открыта ли (иначе — закрыта).
    pub open: bool,
    /// Решения.
    pub decisions: Vec<MeetingDecision>,
    /// Минутки (свободный текст).
    pub minutes: String,
    /// Время открытия, ms UNIX.
    pub started_at_ms: i64,
    /// Время закрытия, ms UNIX.
    pub closed_at_ms: Option<i64>,
}

/// Состояние периода.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeriodState {
    /// Запланирован, работа ещё не начата.
    Planned,
    /// Идёт.
    Active,
    /// Закрыт: снят план/факт.
    Closed,
}

impl PeriodState {
    /// Строковое значение.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::Active => "active",
            Self::Closed => "closed",
        }
    }

    /// Разобрать из строки.
    #[must_use]
    pub fn parse(value: &str) -> Self {
        match value {
            "active" => Self::Active,
            "closed" => Self::Closed,
            _ => Self::Planned,
        }
    }
}

/// Период работы команды (спринт).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Period {
    /// Идентификатор.
    pub id: String,
    /// Команда.
    pub team_id: String,
    /// Цель периода (по желанию).
    pub goal_id: Option<String>,
    /// Название периода.
    pub name: String,
    /// Состояние.
    pub state: PeriodState,
    /// Начало, ms UNIX.
    pub start_ms: i64,
    /// Конец, ms UNIX.
    pub end_ms: i64,
    /// Карточки, отобранные в период.
    pub cards: Vec<String>,
    /// Время создания, ms UNIX.
    pub created_at_ms: i64,
}

/// План/факт периода.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeriodReport {
    /// Период.
    pub period: Period,
    /// Запланировано карточек.
    pub planned: usize,
    /// Влито.
    pub done: usize,
    /// Ещё в работе (переносятся в следующий период).
    pub carry_over: usize,
    /// Заблокировано.
    pub blocked: usize,
    /// Карточки с состоянием.
    pub items: Vec<PeriodItem>,
}

/// Карточка периода.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeriodItem {
    /// Карточка.
    pub card_id: String,
    /// Заголовок.
    pub title: String,
    /// Колонка.
    pub column: String,
}

/// Заявка на работу.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    /// Идентификатор.
    pub id: String,
    /// Команда.
    pub team_id: String,
    /// Кто просит (имя сессии или человека).
    pub from: String,
    /// Заголовок.
    pub title: String,
    /// Описание.
    pub body: String,
    /// Ссылки.
    pub refs: Vec<String>,
    /// Статус.
    pub status: RequestStatus,
    /// Карточка, созданная при `accept`.
    pub card_id: Option<String>,
    /// Причина решения (для `clarify`/`reject`).
    pub decision_reason: Option<String>,
    /// К какому времени заявку надо рассмотреть, ms UNIX.
    pub sla_due_ms: Option<i64>,
    /// Время создания, ms UNIX.
    pub created_at_ms: i64,
    /// Время решения, ms UNIX.
    pub decided_at_ms: Option<i64>,
}

/// Запрос создания команды.
#[derive(Debug, Clone)]
pub struct NewTeam {
    /// Воркспейс.
    pub workspace_id: String,
    /// Имя.
    pub name: String,
    /// Лид-сессия.
    pub lead_session_id: String,
    /// Доска.
    pub board_id: String,
    /// WIP-лимит.
    pub wip_limit: usize,
}

/// Решение лида по заявке.
#[derive(Debug, Clone)]
pub enum Decision {
    /// Принять: карточка с заголовком заявки и критериями.
    Accept {
        /// Критерии приёмки.
        acceptance: Vec<String>,
        /// Роль исполнителя.
        role: Option<String>,
    },
    /// Уточнить: причина — вопрос заявителю.
    Clarify {
        /// Вопрос.
        reason: String,
    },
    /// Отклонить с причиной.
    Reject {
        /// Причина.
        reason: String,
    },
}

/// Ошибка команд.
#[derive(Debug, thiserror::Error)]
pub enum TeamError {
    /// Ошибка базы.
    #[error("ошибка базы команд: {0}")]
    Database(#[from] rusqlite::Error),
    /// Ошибка канбана.
    #[error("ошибка канбана: {0}")]
    Kanban(#[from] dsh_kanban::KanbanError),
    /// Ошибка ввода-вывода.
    #[error("ошибка ввода-вывода: {0}")]
    Io(#[from] std::io::Error),
    /// Нарушено правило.
    #[error("нарушено правило команды: {0}")]
    Rule(String),
    /// Не найдено.
    #[error("не найдено: {0}")]
    NotFound(String),
}

const SCHEMA: &str = r#"
PRAGMA journal_mode = WAL;

CREATE TABLE IF NOT EXISTS teams (
    id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    name TEXT NOT NULL,
    lead_session_id TEXT NOT NULL,
    board_id TEXT NOT NULL,
    wip_limit INTEGER NOT NULL DEFAULT 3,
    created_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS team_members (
    team_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    role TEXT NOT NULL,
    capacity INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (team_id, session_id)
);

CREATE TABLE IF NOT EXISTS periods (
    id TEXT PRIMARY KEY,
    team_id TEXT NOT NULL,
    goal_id TEXT,
    name TEXT NOT NULL,
    state TEXT NOT NULL,
    start_ms INTEGER NOT NULL,
    end_ms INTEGER NOT NULL,
    created_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS period_cards (
    period_id TEXT NOT NULL,
    card_id TEXT NOT NULL,
    PRIMARY KEY (period_id, card_id)
);

CREATE TABLE IF NOT EXISTS meetings (
    id TEXT PRIMARY KEY,
    team_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    agenda TEXT NOT NULL DEFAULT '[]',
    participants TEXT NOT NULL DEFAULT '[]',
    open INTEGER NOT NULL DEFAULT 1,
    decisions TEXT NOT NULL DEFAULT '[]',
    minutes TEXT NOT NULL DEFAULT '',
    started_at_ms INTEGER NOT NULL,
    closed_at_ms INTEGER
);

CREATE TABLE IF NOT EXISTS requests (
    id TEXT PRIMARY KEY,
    team_id TEXT NOT NULL,
    from_member TEXT NOT NULL,
    title TEXT NOT NULL,
    body TEXT NOT NULL DEFAULT '',
    refs TEXT NOT NULL DEFAULT '[]',
    status TEXT NOT NULL,
    card_id TEXT,
    decision_reason TEXT,
    sla_due_ms INTEGER,
    created_at_ms INTEGER NOT NULL,
    decided_at_ms INTEGER
);
"#;

/// Хранилище команд.
pub struct TeamStore {
    conn: Mutex<Connection>,
}

impl std::fmt::Debug for TeamStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TeamStore").finish_non_exhaustive()
    }
}

impl TeamStore {
    /// Открыть базу.
    ///
    /// # Errors
    ///
    /// Ошибки SQLite или создания каталога.
    pub fn open(path: &Path) -> Result<Self, TeamError> {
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
    pub fn open_in_memory() -> Result<Self, TeamError> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    fn from_connection(connection: Connection) -> Result<Self, TeamError> {
        connection.execute_batch(SCHEMA)?;
        Ok(Self {
            conn: Mutex::new(connection),
        })
    }

    /// Создать команду.
    ///
    /// # Errors
    ///
    /// [`TeamError::Rule`] при пустом имени или нулевом WIP.
    pub fn create(&self, team: NewTeam) -> Result<Team, TeamError> {
        if team.name.trim().is_empty() {
            return Err(TeamError::Rule("пустое имя команды".to_owned()));
        }
        if team.wip_limit == 0 {
            return Err(TeamError::Rule(
                "WIP-лимит должен быть положительным".to_owned(),
            ));
        }
        let id = format!("team-{}-{}", now_ms(), suffix());
        let connection = self.lock();
        connection.execute(
            "INSERT INTO teams (id, workspace_id, name, lead_session_id, board_id, wip_limit, created_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id,
                team.workspace_id,
                team.name,
                team.lead_session_id,
                team.board_id,
                team.wip_limit as i64,
                now_ms()
            ],
        )?;
        self.load(&connection, &id)?
            .ok_or_else(|| TeamError::NotFound(id))
    }

    /// Команда по идентификатору.
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn get(&self, id: &str) -> Result<Option<Team>, TeamError> {
        let connection = self.lock();
        self.load(&connection, id)
    }

    /// Команды воркспейса.
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn list(&self, workspace_id: Option<&str>) -> Result<Vec<Team>, TeamError> {
        let connection = self.lock();
        let mut statement = connection.prepare(
            "SELECT id FROM teams WHERE (?1 IS NULL OR workspace_id = ?1) ORDER BY created_at_ms",
        )?;
        let ids = statement
            .query_map(params![workspace_id], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut teams = Vec::new();
        for id in ids {
            if let Some(team) = self.load(&connection, &id)? {
                teams.push(team);
            }
        }
        Ok(teams)
    }

    /// Добавить участника (идемпотентно по паре команда-сессия).
    ///
    /// # Errors
    ///
    /// [`TeamError::NotFound`], если команды нет.
    pub fn add_member(
        &self,
        team_id: &str,
        session_id: &str,
        role: &str,
        capacity: u32,
    ) -> Result<Team, TeamError> {
        if self.get(team_id)?.is_none() {
            return Err(TeamError::NotFound(team_id.to_owned()));
        }
        let connection = self.lock();
        connection.execute(
            "INSERT INTO team_members (team_id, session_id, role, capacity)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(team_id, session_id) DO UPDATE SET role = excluded.role,
                                                            capacity = excluded.capacity",
            params![team_id, session_id, role, capacity as i64],
        )?;
        self.load(&connection, team_id)?
            .ok_or_else(|| TeamError::NotFound(team_id.to_owned()))
    }

    /// Создать период (спринт) команды.
    ///
    /// # Errors
    ///
    /// [`TeamError::NotFound`], [`TeamError::Rule`] при пустом имени или неверном сроке.
    pub fn create_period(
        &self,
        team_id: &str,
        goal_id: Option<&str>,
        name: &str,
        start_ms: i64,
        end_ms: i64,
    ) -> Result<Period, TeamError> {
        if name.trim().is_empty() {
            return Err(TeamError::Rule("пустое имя периода".to_owned()));
        }
        if end_ms <= start_ms {
            return Err(TeamError::Rule(
                "конец периода должен быть позже начала".to_owned(),
            ));
        }
        if self.get(team_id)?.is_none() {
            return Err(TeamError::NotFound(team_id.to_owned()));
        }
        let period = Period {
            id: format!("per-{}-{}", now_ms(), suffix()),
            team_id: team_id.to_owned(),
            goal_id: goal_id.map(str::to_owned),
            name: name.to_owned(),
            state: PeriodState::Planned,
            start_ms,
            end_ms,
            cards: Vec::new(),
            created_at_ms: now_ms(),
        };
        let connection = self.lock();
        connection.execute(
            "INSERT INTO periods (id, team_id, goal_id, name, state, start_ms, end_ms, created_at_ms)
             VALUES (?1, ?2, ?3, ?4, 'planned', ?5, ?6, ?7)",
            params![
                period.id,
                period.team_id,
                period.goal_id,
                period.name,
                period.start_ms,
                period.end_ms,
                period.created_at_ms
            ],
        )?;
        Ok(period)
    }

    /// Отобрать карточки бэклога в период: они переходят в `ready` и попадают в план периода.
    ///
    /// # Errors
    ///
    /// [`TeamError::NotFound`], [`TeamError::Rule`], [`TeamError::Kanban`] (зависимости, WIP).
    pub fn plan_period(
        &self,
        kanban: &KanbanStore,
        period_id: &str,
        card_ids: &[String],
    ) -> Result<Period, TeamError> {
        let period = {
            let connection = self.lock();
            self.load_period(&connection, period_id)?
                .ok_or_else(|| TeamError::NotFound(period_id.to_owned()))?
        };
        if period.state == PeriodState::Closed {
            return Err(TeamError::Rule("период уже закрыт".to_owned()));
        }
        let team = self
            .get(&period.team_id)?
            .ok_or_else(|| TeamError::NotFound(period.team_id.clone()))?;

        for card_id in card_ids {
            let card = kanban
                .get_card(card_id)?
                .ok_or_else(|| TeamError::NotFound(card_id.clone()))?;
            if card.board_id != team.board_id {
                return Err(TeamError::Rule(format!(
                    "карточка {card_id} не с доски команды"
                )));
            }
            if card.column != Column::Backlog && card.column != Column::Ready {
                return Err(TeamError::Rule(format!(
                    "карточка {card_id} уже в работе ({})",
                    card.column.as_str()
                )));
            }
            if card.column == Column::Backlog {
                kanban.move_card(card_id, Column::Ready, "period", None)?;
            }
            let connection = self.lock();
            connection.execute(
                "INSERT OR IGNORE INTO period_cards (period_id, card_id) VALUES (?1, ?2)",
                params![period_id, card_id],
            )?;
            connection.execute(
                "UPDATE periods SET state = 'active' WHERE id = ?1 AND state = 'planned'",
                params![period_id],
            )?;
        }

        let connection = self.lock();
        self.load_period(&connection, period_id)?
            .ok_or_else(|| TeamError::NotFound(period_id.to_owned()))
    }

    /// Закрыть период и снять план/факт.
    ///
    /// # Errors
    ///
    /// [`TeamError::NotFound`], [`TeamError::Rule`] если уже закрыт.
    pub fn close_period(
        &self,
        kanban: &KanbanStore,
        period_id: &str,
    ) -> Result<PeriodReport, TeamError> {
        let period = {
            let connection = self.lock();
            self.load_period(&connection, period_id)?
                .ok_or_else(|| TeamError::NotFound(period_id.to_owned()))?
        };
        if period.state == PeriodState::Closed {
            return Err(TeamError::Rule("период уже закрыт".to_owned()));
        }

        let mut items = Vec::new();
        let (mut done, mut carry, mut blocked) = (0, 0, 0);
        for card_id in &period.cards {
            let Some(card) = kanban.get_card(card_id)? else {
                continue;
            };
            match card.column {
                Column::Done => done += 1,
                Column::Blocked => blocked += 1,
                _ => carry += 1,
            }
            items.push(PeriodItem {
                card_id: card.id,
                title: card.title,
                column: card.column.as_str().to_owned(),
            });
        }

        let connection = self.lock();
        connection.execute(
            "UPDATE periods SET state = 'closed' WHERE id = ?1",
            params![period_id],
        )?;
        let closed = self
            .load_period(&connection, period_id)?
            .ok_or_else(|| TeamError::NotFound(period_id.to_owned()))?;
        Ok(PeriodReport {
            period: closed,
            planned: items.len(),
            done,
            carry_over: carry,
            blocked,
            items,
        })
    }

    /// Периоды команды.
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn periods(&self, team_id: &str) -> Result<Vec<Period>, TeamError> {
        let connection = self.lock();
        let mut statement = connection
            .prepare("SELECT id FROM periods WHERE team_id = ?1 ORDER BY created_at_ms DESC")?;
        let ids = statement
            .query_map(params![team_id], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut periods = Vec::new();
        for id in ids {
            if let Some(period) = self.load_period(&connection, &id)? {
                periods.push(period);
            }
        }
        Ok(periods)
    }

    /// Период по идентификатору.
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn get_period(&self, id: &str) -> Result<Option<Period>, TeamError> {
        let connection = self.lock();
        self.load_period(&connection, id)
    }

    fn load_period(&self, connection: &Connection, id: &str) -> Result<Option<Period>, TeamError> {
        let row = connection
            .query_row(
                "SELECT id, team_id, goal_id, name, state, start_ms, end_ms, created_at_ms
                   FROM periods WHERE id = ?1",
                params![id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, i64>(6)?,
                        row.get::<_, i64>(7)?,
                    ))
                },
            )
            .optional()?;
        let Some((id, team_id, goal_id, name, state, start, end, created)) = row else {
            return Ok(None);
        };
        let mut statement =
            connection.prepare("SELECT card_id FROM period_cards WHERE period_id = ?1")?;
        let cards = statement
            .query_map(params![id], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(Period {
            id,
            team_id,
            goal_id,
            name,
            state: PeriodState::parse(&state),
            start_ms: start,
            end_ms: end,
            cards,
            created_at_ms: created,
        }))
    }

    /// Открыть встречу команды.
    ///
    /// # Errors
    ///
    /// [`TeamError::NotFound`], если команды нет.
    pub fn open_meeting(
        &self,
        team_id: &str,
        kind: MeetingKind,
        agenda: &[String],
        participants: &[String],
    ) -> Result<Meeting, TeamError> {
        if self.get(team_id)?.is_none() {
            return Err(TeamError::NotFound(team_id.to_owned()));
        }
        let meeting = Meeting {
            id: format!("mtg-{}-{}", now_ms(), suffix()),
            team_id: team_id.to_owned(),
            kind,
            agenda: agenda.to_vec(),
            participants: participants.to_vec(),
            open: true,
            decisions: Vec::new(),
            minutes: String::new(),
            started_at_ms: now_ms(),
            closed_at_ms: None,
        };
        let connection = self.lock();
        connection.execute(
            "INSERT INTO meetings
                (id, team_id, kind, agenda, participants, open, decisions, minutes,
                 started_at_ms, closed_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, 1, '[]', '', ?6, NULL)",
            params![
                meeting.id,
                meeting.team_id,
                meeting.kind.as_str(),
                serde_json::to_string(&meeting.agenda).unwrap_or_default(),
                serde_json::to_string(&meeting.participants).unwrap_or_default(),
                meeting.started_at_ms
            ],
        )?;
        Ok(meeting)
    }

    /// Закрыть встречу. Встреча без решений закрывается только с явной причиной.
    ///
    /// # Errors
    ///
    /// [`TeamError::NotFound`], [`TeamError::Rule`] если решений нет и причина не указана.
    pub fn close_meeting(
        &self,
        meeting_id: &str,
        decisions: &[MeetingDecision],
        minutes: &str,
        no_decisions_reason: Option<&str>,
    ) -> Result<Meeting, TeamError> {
        let meeting = {
            let connection = self.lock();
            self.load_meeting(&connection, meeting_id)?
                .ok_or_else(|| TeamError::NotFound(meeting_id.to_owned()))?
        };
        if !meeting.open {
            return Err(TeamError::Rule(format!("встреча {meeting_id} уже закрыта")));
        }
        if decisions.is_empty() && no_decisions_reason.unwrap_or("").trim().is_empty() {
            return Err(TeamError::Rule(
                "встреча без решений: укажи хотя бы одно решение или причину, почему их нет"
                    .to_owned(),
            ));
        }
        let connection = self.lock();
        connection.execute(
            "UPDATE meetings SET open = 0, decisions = ?1, minutes = ?2, closed_at_ms = ?3
              WHERE id = ?4",
            params![
                serde_json::to_string(decisions).unwrap_or_default(),
                minutes,
                now_ms(),
                meeting_id
            ],
        )?;
        self.load_meeting(&connection, meeting_id)?
            .ok_or_else(|| TeamError::NotFound(meeting_id.to_owned()))
    }

    /// Встречи команды (свежие первыми).
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn meetings(&self, team_id: &str, open_only: bool) -> Result<Vec<Meeting>, TeamError> {
        let connection = self.lock();
        let mut statement = connection.prepare(
            "SELECT id FROM meetings WHERE team_id = ?1 AND (?2 = 0 OR open = 1)
              ORDER BY started_at_ms DESC",
        )?;
        let ids = statement
            .query_map(params![team_id, i64::from(open_only)], |row| {
                row.get::<_, String>(0)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut meetings = Vec::new();
        for id in ids {
            if let Some(meeting) = self.load_meeting(&connection, &id)? {
                meetings.push(meeting);
            }
        }
        Ok(meetings)
    }

    /// Встреча по идентификатору.
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn get_meeting(&self, id: &str) -> Result<Option<Meeting>, TeamError> {
        let connection = self.lock();
        self.load_meeting(&connection, id)
    }

    fn load_meeting(
        &self,
        connection: &Connection,
        id: &str,
    ) -> Result<Option<Meeting>, TeamError> {
        let row = connection
            .query_row(
                "SELECT id, team_id, kind, agenda, participants, open, decisions, minutes,
                        started_at_ms, closed_at_ms
                   FROM meetings WHERE id = ?1",
                params![id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, String>(7)?,
                        row.get::<_, i64>(8)?,
                        row.get::<_, Option<i64>>(9)?,
                    ))
                },
            )
            .optional()?;
        Ok(row.map(
            |(
                id,
                team_id,
                kind,
                agenda,
                participants,
                open,
                decisions,
                minutes,
                started,
                closed,
            )| {
                Meeting {
                    id,
                    team_id,
                    kind: MeetingKind::parse(&kind),
                    agenda: serde_json::from_str(&agenda).unwrap_or_default(),
                    participants: serde_json::from_str(&participants).unwrap_or_default(),
                    open: open != 0,
                    decisions: serde_json::from_str(&decisions).unwrap_or_default(),
                    minutes,
                    started_at_ms: started,
                    closed_at_ms: closed,
                }
            },
        ))
    }

    /// Создать заявку на работу.
    ///
    /// # Errors
    ///
    /// [`TeamError::NotFound`], [`TeamError::Rule`] при пустом заголовке.
    pub fn submit_request(
        &self,
        team_id: &str,
        from: &str,
        title: &str,
        body: &str,
        refs: &[String],
        sla_ms: Option<i64>,
    ) -> Result<Request, TeamError> {
        if title.trim().is_empty() {
            return Err(TeamError::Rule("пустой заголовок заявки".to_owned()));
        }
        if self.get(team_id)?.is_none() {
            return Err(TeamError::NotFound(team_id.to_owned()));
        }
        let connection = self.lock();
        let request = Request {
            id: format!("req-{}-{}", now_ms(), suffix()),
            team_id: team_id.to_owned(),
            from: from.to_owned(),
            title: title.to_owned(),
            body: body.to_owned(),
            refs: refs.to_vec(),
            status: RequestStatus::New,
            card_id: None,
            decision_reason: None,
            sla_due_ms: sla_ms.map(|ms| now_ms() + ms),
            created_at_ms: now_ms(),
            decided_at_ms: None,
        };
        connection.execute(
            "INSERT INTO requests
                (id, team_id, from_member, title, body, refs, status, card_id,
                 decision_reason, sla_due_ms, created_at_ms, decided_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'new', NULL, NULL, ?7, ?8, NULL)",
            params![
                request.id,
                request.team_id,
                request.from,
                request.title,
                request.body,
                serde_json::to_string(&request.refs).unwrap_or_default(),
                request.sla_due_ms,
                request.created_at_ms
            ],
        )?;
        Ok(request)
    }

    /// Заявки команды (по умолчанию только открытые).
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn requests(&self, team_id: &str, open_only: bool) -> Result<Vec<Request>, TeamError> {
        let connection = self.lock();
        let mut statement = connection.prepare(
            "SELECT id FROM requests WHERE team_id = ?1
              AND (?2 = 0 OR status IN ('new', 'clarify'))
              ORDER BY created_at_ms",
        )?;
        let ids = statement
            .query_map(params![team_id, i64::from(open_only)], |row| {
                row.get::<_, String>(0)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut requests = Vec::new();
        for id in ids {
            if let Some(request) = self.get_request(&connection, &id)? {
                requests.push(request);
            }
        }
        Ok(requests)
    }

    /// Решение лида по заявке. При `accept` создаёт карточку на доске команды.
    ///
    /// # Errors
    ///
    /// [`TeamError::NotFound`], [`TeamError::Rule`] если заявка уже закрыта или доски нет.
    pub fn decide(
        &self,
        kanban: &KanbanStore,
        request_id: &str,
        decision: Decision,
    ) -> Result<Request, TeamError> {
        let request = {
            let connection = self.lock();
            self.get_request(&connection, request_id)?
                .ok_or_else(|| TeamError::NotFound(request_id.to_owned()))?
        };
        if !request.status.is_open() {
            return Err(TeamError::Rule(format!(
                "заявка {request_id} уже рассмотрена ({:?})",
                request.status
            )));
        }
        let team = self
            .get(&request.team_id)?
            .ok_or_else(|| TeamError::NotFound(request.team_id.clone()))?;
        let connection = self.lock();

        let (status, card_id, reason) = match decision {
            Decision::Accept { acceptance, role } => {
                let acceptance = if acceptance.is_empty() {
                    vec!["работа выполнена и проверена".to_owned()]
                } else {
                    acceptance
                };
                let (card, _) = kanban.import_card(
                    &team.board_id,
                    ImportCard {
                        external_id: &request.id,
                        title: &request.title,
                        description: &request.body,
                        role: role.as_deref(),
                        column: Column::Backlog,
                        acceptance: &acceptance,
                        owner: None,
                        branch: None,
                        worktree: None,
                        spec: None,
                        note: None,
                        tokens: 0,
                        external_updated: None,
                    },
                )?;
                (RequestStatus::Accepted, Some(card.id), None)
            }
            Decision::Clarify { reason } => (RequestStatus::Clarify, None, Some(reason)),
            Decision::Reject { reason } => (RequestStatus::Rejected, None, Some(reason)),
        };

        connection.execute(
            "UPDATE requests SET status = ?1, card_id = ?2, decision_reason = ?3, decided_at_ms = ?4
              WHERE id = ?5",
            params![
                status.as_str(),
                card_id,
                reason,
                now_ms(),
                request_id
            ],
        )?;
        self.get_request(&connection, request_id)?
            .ok_or_else(|| TeamError::NotFound(request_id.to_owned()))
    }

    /// Заявки, у которых истёк срок рассмотрения.
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn overdue_requests(&self, now: i64) -> Result<Vec<Request>, TeamError> {
        let connection = self.lock();
        let mut statement = connection.prepare(
            "SELECT id FROM requests
              WHERE status IN ('new', 'clarify') AND sla_due_ms IS NOT NULL AND sla_due_ms <= ?1",
        )?;
        let ids = statement
            .query_map(params![now], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut overdue = Vec::new();
        for id in ids {
            if let Some(request) = self.get_request(&connection, &id)? {
                overdue.push(request);
            }
        }
        Ok(overdue)
    }

    fn load(&self, connection: &Connection, id: &str) -> Result<Option<Team>, TeamError> {
        let row = connection
            .query_row(
                "SELECT id, workspace_id, name, lead_session_id, board_id, wip_limit, created_at_ms
                   FROM teams WHERE id = ?1",
                params![id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, i64>(6)?,
                    ))
                },
            )
            .optional()?;
        let Some((id, workspace_id, name, lead, board_id, wip_limit, created_at)) = row else {
            return Ok(None);
        };
        let mut statement = connection.prepare(
            "SELECT session_id, role, capacity FROM team_members WHERE team_id = ?1 ORDER BY session_id",
        )?;
        let members = statement
            .query_map(params![id], |row| {
                Ok(TeamMember {
                    session_id: row.get(0)?,
                    role: row.get(1)?,
                    capacity: row.get::<_, i64>(2)? as u32,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(Team {
            id,
            workspace_id,
            name,
            lead_session_id: lead,
            board_id,
            wip_limit: wip_limit as usize,
            members,
            created_at_ms: created_at,
        }))
    }

    fn get_request(&self, connection: &Connection, id: &str) -> Result<Option<Request>, TeamError> {
        let row = connection
            .query_row(
                "SELECT id, team_id, from_member, title, body, refs, status, card_id,
                        decision_reason, sla_due_ms, created_at_ms, decided_at_ms
                   FROM requests WHERE id = ?1",
                params![id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, Option<String>>(7)?,
                        row.get::<_, Option<String>>(8)?,
                        row.get::<_, Option<i64>>(9)?,
                        row.get::<_, i64>(10)?,
                        row.get::<_, Option<i64>>(11)?,
                    ))
                },
            )
            .optional()?;
        Ok(row.map(
            |(
                id,
                team_id,
                from,
                title,
                body,
                refs,
                status,
                card,
                reason,
                sla,
                created,
                decided,
            )| {
                Request {
                    id,
                    team_id,
                    from,
                    title,
                    body,
                    refs: serde_json::from_str(&refs).unwrap_or_default(),
                    status: RequestStatus::parse(&status),
                    card_id: card,
                    decision_reason: reason,
                    sla_due_ms: sla,
                    created_at_ms: created,
                    decided_at_ms: decided,
                }
            },
        ))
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

    fn setup() -> (TeamStore, KanbanStore, Team, String) {
        let teams = TeamStore::open_in_memory().expect("команды");
        let kanban = KanbanStore::open_in_memory().expect("канбан");
        let board = kanban.create_board("ws-1", "команда", 3).expect("доска");
        let team = teams
            .create(NewTeam {
                workspace_id: "ws-1".to_owned(),
                name: "backend".to_owned(),
                lead_session_id: "session-orch".to_owned(),
                board_id: board.id.clone(),
                wip_limit: 3,
            })
            .expect("команда");
        (teams, kanban, team, board.id)
    }

    #[test]
    fn request_accept_creates_card() {
        let (teams, kanban, team, board_id) = setup();
        let request = teams
            .submit_request(&team.id, "manager", "Сделать API", "описание", &[], None)
            .expect("заявка");
        assert_eq!(request.status, RequestStatus::New);

        let decided = teams
            .decide(
                &kanban,
                &request.id,
                Decision::Accept {
                    acceptance: vec!["эндпоинт отвечает 200".to_owned()],
                    role: Some("worker".to_owned()),
                },
            )
            .expect("принято");
        assert_eq!(decided.status, RequestStatus::Accepted);
        assert!(decided.card_id.is_some());

        let cards = kanban.list_cards(&board_id, None).expect("карточки");
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].title, "Сделать API");
        assert_eq!(cards[0].role.as_deref(), Some("worker"));
        assert_eq!(cards[0].external_id.as_deref(), Some(request.id.as_str()));
    }

    #[test]
    fn reject_and_clarify_do_not_create_cards() {
        let (teams, kanban, team, board_id) = setup();
        let first = teams
            .submit_request(&team.id, "manager", "Идея 1", "", &[], None)
            .expect("1");
        let second = teams
            .submit_request(&team.id, "manager", "Идея 2", "", &[], None)
            .expect("2");

        let rejected = teams
            .decide(
                &kanban,
                &first.id,
                Decision::Reject {
                    reason: "вне скоупа".to_owned(),
                },
            )
            .expect("отклонено");
        assert_eq!(rejected.status, RequestStatus::Rejected);
        assert!(rejected.card_id.is_none());

        let clarified = teams
            .decide(
                &kanban,
                &second.id,
                Decision::Clarify {
                    reason: "какой SLA?".to_owned(),
                },
            )
            .expect("уточнение");
        assert_eq!(clarified.status, RequestStatus::Clarify);
        assert_eq!(clarified.decision_reason.as_deref(), Some("какой SLA?"));
        assert!(
            kanban
                .list_cards(&board_id, None)
                .expect("карточки")
                .is_empty()
        );
    }

    #[test]
    fn decided_request_cannot_be_decided_again() {
        let (teams, kanban, team, _) = setup();
        let request = teams
            .submit_request(&team.id, "manager", "Задача", "", &[], None)
            .expect("заявка");
        teams
            .decide(
                &kanban,
                &request.id,
                Decision::Reject {
                    reason: "нет".to_owned(),
                },
            )
            .expect("решение");
        assert!(matches!(
            teams.decide(
                &kanban,
                &request.id,
                Decision::Accept {
                    acceptance: Vec::new(),
                    role: None
                }
            ),
            Err(TeamError::Rule(_))
        ));
    }

    #[test]
    fn overdue_requests_are_listed() {
        let (teams, _, team, _) = setup();
        teams
            .submit_request(&team.id, "manager", "Просроченная", "", &[], Some(-1000))
            .expect("заявка");
        let overdue = teams.overdue_requests(now_ms()).expect("просрочка");
        assert_eq!(overdue.len(), 1);
    }

    #[test]
    fn members_are_idempotent() {
        let (teams, _, team, _) = setup();
        teams
            .add_member(&team.id, "session-w1", "worker", 1)
            .expect("участник");
        let updated = teams
            .add_member(&team.id, "session-w1", "worker", 2)
            .expect("обновление");
        assert_eq!(updated.members.len(), 1);
        assert_eq!(updated.members[0].capacity, 2);
    }
}

#[cfg(test)]
mod meeting_tests {
    use super::*;

    fn setup() -> (TeamStore, KanbanStore, Team) {
        let teams = TeamStore::open_in_memory().expect("команды");
        let kanban = KanbanStore::open_in_memory().expect("канбан");
        let board = kanban.create_board("ws-1", "команда", 3).expect("доска");
        let team = teams
            .create(NewTeam {
                workspace_id: "ws-1".to_owned(),
                name: "backend".to_owned(),
                lead_session_id: "session-orch".to_owned(),
                board_id: board.id,
                wip_limit: 3,
            })
            .expect("команда");
        (teams, kanban, team)
    }

    #[test]
    fn meeting_requires_decision_to_close() {
        let (teams, _, team) = setup();
        let meeting = teams
            .open_meeting(
                &team.id,
                MeetingKind::Daily,
                &["блокеры".to_owned(), "прогресс".to_owned()],
                &["session-orch".to_owned(), "session-w1".to_owned()],
            )
            .expect("встреча");
        assert!(meeting.open);

        let error = teams
            .close_meeting(&meeting.id, &[], "", None)
            .expect_err("без решений нельзя");
        assert!(matches!(error, TeamError::Rule(_)));

        let closed = teams
            .close_meeting(
                &meeting.id,
                &[MeetingDecision {
                    kind: "blocker_resolution".to_owned(),
                    text: "снимаем блокер по доступу".to_owned(),
                    reference: Some("card-1".to_owned()),
                }],
                "разобрали два блокера",
                None,
            )
            .expect("закрыта");
        assert!(!closed.open);
        assert_eq!(closed.decisions.len(), 1);
        assert!(
            teams
                .close_meeting(&meeting.id, &[], "", Some("уже закрыта"))
                .is_err()
        );
    }

    #[test]
    fn meeting_can_close_with_explicit_no_decisions() {
        let (teams, _, team) = setup();
        let meeting = teams
            .open_meeting(&team.id, MeetingKind::Retro, &[], &[])
            .expect("встреча");
        let closed = teams
            .close_meeting(&meeting.id, &[], "", Some("обсудили, решений не требуется"))
            .expect("закрыта");
        assert!(!closed.open);
        assert!(closed.decisions.is_empty());
    }

    #[test]
    fn meetings_listed_by_team() {
        let (teams, _, team) = setup();
        teams
            .open_meeting(&team.id, MeetingKind::Daily, &[], &[])
            .expect("1");
        teams
            .open_meeting(&team.id, MeetingKind::Planning, &[], &[])
            .expect("2");
        assert_eq!(teams.meetings(&team.id, true).expect("список").len(), 2);
        assert!(teams.meetings(&team.id, true).expect("список")[0].open);
    }
}

#[cfg(test)]
mod period_tests {
    use super::*;

    fn setup() -> (TeamStore, KanbanStore, Team, String) {
        let teams = TeamStore::open_in_memory().expect("команды");
        let kanban = KanbanStore::open_in_memory().expect("канбан");
        let board = kanban.create_board("ws-1", "команда", 3).expect("доска");
        let team = teams
            .create(NewTeam {
                workspace_id: "ws-1".to_owned(),
                name: "backend".to_owned(),
                lead_session_id: "session-orch".to_owned(),
                board_id: board.id.clone(),
                wip_limit: 3,
            })
            .expect("команда");
        (teams, kanban, team, board.id)
    }

    fn card(kanban: &KanbanStore, board_id: &str, title: &str) -> String {
        kanban
            .create_card(dsh_kanban::NewCard {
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
            .id
    }

    #[test]
    fn period_plan_moves_cards_to_ready() {
        let (teams, kanban, team, board_id) = setup();
        let first = card(&kanban, &board_id, "первая");
        let second = card(&kanban, &board_id, "вторая");
        let period = teams
            .create_period(&team.id, Some("goal-1"), "спринт 1", 0, 1_000_000)
            .expect("период");

        let planned = teams
            .plan_period(&kanban, &period.id, &[first.clone(), second.clone()])
            .expect("план");
        assert_eq!(planned.state, PeriodState::Active);
        assert_eq!(planned.cards.len(), 2);
        assert_eq!(
            kanban
                .get_card(&first)
                .expect("чтение")
                .expect("есть")
                .column,
            Column::Ready
        );
    }

    #[test]
    fn period_plan_rejects_foreign_or_busy_cards() {
        let (teams, kanban, team, board_id) = setup();
        let own = card(&kanban, &board_id, "своя");
        kanban
            .move_card(&own, Column::Ready, "lead", None)
            .expect("ready");
        kanban
            .move_card(&own, Column::InProgress, "worker", None)
            .expect("в работу");

        let period = teams
            .create_period(&team.id, None, "спринт", 0, 1_000_000)
            .expect("период");
        assert!(matches!(
            teams.plan_period(&kanban, &period.id, std::slice::from_ref(&own)),
            Err(TeamError::Rule(_))
        ));

        let other_board = kanban.create_board("ws-2", "чужая", 3).expect("доска");
        let foreign = card(&kanban, &other_board.id, "чужая карточка");
        assert!(matches!(
            teams.plan_period(&kanban, &period.id, &[foreign]),
            Err(TeamError::Rule(_))
        ));
    }

    #[test]
    fn closing_period_reports_plan_and_actual() {
        let (teams, kanban, team, board_id) = setup();
        let done_card = card(&kanban, &board_id, "готова");
        let carry_card = card(&kanban, &board_id, "в работе");
        let period = teams
            .create_period(&team.id, None, "спринт", 0, 1_000_000)
            .expect("период");
        teams
            .plan_period(
                &kanban,
                &period.id,
                &[done_card.clone(), carry_card.clone()],
            )
            .expect("план");

        // Одну доводим до merged, вторую оставляем в работе.
        for to in [
            Column::InProgress,
            Column::Review,
            Column::Testing,
            Column::ReadyToMerge,
        ] {
            kanban
                .move_card(&done_card, to, "worker", None)
                .expect("шаг");
        }
        kanban.complete_acceptance(&done_card, 0).expect("критерий");
        kanban
            .move_card(&done_card, Column::Done, "lead", None)
            .expect("merge");
        kanban
            .move_card(&carry_card, Column::InProgress, "worker", None)
            .expect("в работу");

        let report = teams.close_period(&kanban, &period.id).expect("закрытие");
        assert_eq!(report.planned, 2);
        assert_eq!(report.done, 1);
        assert_eq!(report.carry_over, 1);
        assert_eq!(report.period.state, PeriodState::Closed);
        assert!(teams.close_period(&kanban, &period.id).is_err());
    }
}

impl TeamStore {
    /// Команда, работающая в воркспейсе (первая найденная).
    ///
    /// # Errors
    ///
    /// Ошибки базы.
    pub fn by_workspace(&self, workspace_id: &str) -> Result<Option<Team>, TeamError> {
        Ok(self.list(Some(workspace_id))?.into_iter().next())
    }
}
