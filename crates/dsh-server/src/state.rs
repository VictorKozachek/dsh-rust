//! Состояние демона: конфигурация, токен, реестр живых сессий.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dsh_channel::ChannelStore;
use dsh_config::Config;
use dsh_core::LlmProvider;
use dsh_goal::GoalStore;
use dsh_kanban::KanbanStore;
use dsh_memory::MemoryStore;
use dsh_preset::PresetStore;
use dsh_sre::Sre;
use dsh_team::TeamStore;
use dsh_tools::ToolRegistry;
use dsh_workspace::WorkspaceStore;
use tokio::sync::{Mutex, Semaphore, broadcast};
use tokio_util::sync::CancellationToken;

/// Окно, в течение которого завершённый ход показывается как «завершил».
pub const DONE_WINDOW: Duration = Duration::from_secs(10 * 60);

/// Что сессия делает прямо сейчас (ADR-0014).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Activity {
    /// Модель думает / стримит ответ.
    Thinking,
    /// Выполняется инструмент.
    Running,
    /// Пишутся файлы (код, конфиги, документы).
    Editing,
    /// Ход недавно завершён, ждёт следующего задания.
    Done,
    /// Работы нет.
    Idle,
}

/// Жизненный цикл сессии (ADR-0012/0013).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Lifecycle {
    /// Идёт ход.
    Working,
    /// Жива, ждёт работы.
    Idle,
}

/// Состояние одной сессии в рантайме.
#[derive(Debug, Clone)]
pub struct SessionRuntime {
    /// Жизненный цикл.
    pub lifecycle: Lifecycle,
    /// Активность.
    pub activity: Activity,
    /// Последняя активность.
    pub last_activity: SystemTime,
    /// Текущий ход.
    pub current_turn: Option<String>,
    /// Время завершения последнего хода.
    pub finished_at: Option<SystemTime>,
    /// Успешно ли завершился последний ход (None — ходов ещё не было).
    pub last_turn_ok: Option<bool>,
    /// Ошибка последнего хода, если он не удался.
    pub last_turn_error: Option<String>,
}

impl Default for SessionRuntime {
    fn default() -> Self {
        Self {
            lifecycle: Lifecycle::Idle,
            activity: Activity::Idle,
            last_activity: SystemTime::now(),
            current_turn: None,
            finished_at: None,
            last_turn_ok: None,
            last_turn_error: None,
        }
    }
}

impl SessionRuntime {
    /// Активность с учётом окна «завершил недавно».
    #[must_use]
    pub fn effective_activity(&self) -> Activity {
        match self.activity {
            Activity::Done => {
                let fresh = self
                    .finished_at
                    .and_then(|at| SystemTime::now().duration_since(at).ok())
                    .is_some_and(|elapsed| elapsed < DONE_WINDOW);
                if fresh {
                    Activity::Done
                } else {
                    Activity::Idle
                }
            }
            other => other,
        }
    }
}

/// Живое событие хода (не попадает в журнал: дельты текста).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveEvent {
    /// Фрагмент текста ответа.
    TextDelta(String),
    /// Фрагмент «рассуждения» модели.
    ReasoningDelta(String),
}

/// Шина живых событий по сессиям.
#[derive(Debug, Default)]
pub struct EventBus {
    channels: Mutex<HashMap<String, broadcast::Sender<LiveEvent>>>,
}

impl EventBus {
    /// Подписаться на живые события сессии.
    pub async fn subscribe(&self, session_id: &str) -> broadcast::Receiver<LiveEvent> {
        let mut channels = self.channels.lock().await;
        channels
            .entry(session_id.to_owned())
            .or_insert_with(|| broadcast::channel(256).0)
            .subscribe()
    }

    /// Опубликовать живое событие (если подписчиков нет — событие отбрасывается).
    pub async fn publish(&self, session_id: &str, event: LiveEvent) {
        let channels = self.channels.lock().await;
        if let Some(sender) = channels.get(session_id) {
            let _ = sender.send(event);
        }
    }
}

/// Ключ идемпотентности: результат первого запроса с таким ключом.
#[derive(Debug, Clone)]
pub struct IdempotentTurn {
    /// Сессия.
    pub session_id: String,
    /// Идентификатор хода.
    pub turn_id: String,
    /// Когда запомнили (для TTL).
    pub at: SystemTime,
}

/// Выданный capability: доступ к чужим корням с TTL (ADR-0015 §4).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Capability {
    /// Идентификатор (для отзыва).
    pub id: String,
    /// Кому выдан (воркспейс-получатель).
    pub workspace_id: String,
    /// Разрешённые корни.
    pub paths: Vec<PathBuf>,
    /// Режим: read или write.
    pub mode: String,
    /// Истекает, ms UNIX.
    pub expires_at_ms: i64,
    /// Кто выдал.
    pub granted_by: String,
}

impl Capability {
    /// Живой ли грант на момент `now_ms`.
    #[must_use]
    pub fn is_active(&self, now: i64) -> bool {
        self.expires_at_ms > now
    }
}

/// Реестр capability в памяти: гранты живут часами, диск им не нужен.
#[derive(Debug, Default)]
pub struct Capabilities {
    grants: Mutex<HashMap<String, Capability>>,
}

impl Capabilities {
    /// Выдать грант.
    pub async fn grant(
        &self,
        workspace_id: &str,
        paths: Vec<PathBuf>,
        mode: &str,
        ttl_ms: i64,
        granted_by: &str,
    ) -> Capability {
        let capability = Capability {
            id: format!("cap-{}-{}", now_ms(), random_id()),
            workspace_id: workspace_id.to_owned(),
            paths,
            mode: mode.to_owned(),
            expires_at_ms: now_ms() + ttl_ms.max(1),
            granted_by: granted_by.to_owned(),
        };
        self.grants
            .lock()
            .await
            .insert(capability.id.clone(), capability.clone());
        capability
    }

    /// Отозвать грант.
    pub async fn revoke(&self, id: &str) -> bool {
        self.grants.lock().await.remove(id).is_some()
    }

    /// Все гранты (включая истёкшие).
    pub async fn list(&self) -> Vec<Capability> {
        self.grants.lock().await.values().cloned().collect()
    }

    /// Активные корни для воркспейса.
    pub async fn active_paths(&self, workspace_id: &str) -> Vec<PathBuf> {
        let now = now_ms();
        self.grants
            .lock()
            .await
            .values()
            .filter(|capability| {
                capability.workspace_id == workspace_id && capability.is_active(now)
            })
            .flat_map(|capability| capability.paths.clone())
            .collect()
    }
}

/// Случайный суффикс идентификатора.
fn random_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    COUNTER.fetch_add(1, Ordering::Relaxed)
}

/// Автопилот: идёт ли цикл, как часто и что было в последнем проходе.
#[derive(Debug, Default)]
pub struct Autopilot {
    enabled: AtomicBool,
    interval_secs: AtomicU64,
    last_run_ms: AtomicI64,
    last_report: std::sync::Mutex<Option<serde_json::Value>>,
}

impl Autopilot {
    /// Автопилот выключен по умолчанию: включается только явной командой человека.
    #[must_use]
    pub fn new() -> Self {
        Self {
            enabled: AtomicBool::new(false),
            interval_secs: AtomicU64::new(60),
            last_run_ms: AtomicI64::new(0),
            last_report: std::sync::Mutex::new(None),
        }
    }

    /// Включён ли цикл.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    /// Включить/выключить цикл.
    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
    }

    /// Интервал проходов, секунды.
    #[must_use]
    pub fn interval_secs(&self) -> u64 {
        self.interval_secs.load(Ordering::Relaxed).max(5)
    }

    /// Задать интервал.
    pub fn set_interval_secs(&self, secs: u64) {
        self.interval_secs.store(secs.max(5), Ordering::Relaxed);
    }

    /// Пора ли делать проход.
    #[must_use]
    pub fn due(&self, now_ms: i64) -> bool {
        self.enabled()
            && now_ms - self.last_run_ms.load(Ordering::Relaxed)
                >= self.interval_secs() as i64 * 1000
    }

    /// Отметить проход и сохранить отчёт.
    pub fn record(&self, now_ms: i64, report: serde_json::Value) {
        self.last_run_ms.store(now_ms, Ordering::Relaxed);
        *self
            .last_report
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(report);
    }

    /// Последний отчёт.
    #[must_use]
    pub fn last_report(&self) -> Option<serde_json::Value> {
        self.last_report
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// Ступень бюджета по ADR-0016 §3: пороги 70% и 90% — предупреждения, 100% — жёсткий стоп.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetLevel {
    /// Ниже мягкого порога.
    Ok,
    /// Мягкий порог (70%): пора предупредить.
    Soft,
    /// Жёсткое предупреждение (90%): троттлинг фона.
    Warn,
    /// Лимит исчерпан: новые ходы не начинаются.
    Hard,
}

impl BudgetLevel {
    /// Имя для API.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Soft => "soft",
            Self::Warn => "warn",
            Self::Hard => "hard",
        }
    }
}

/// Бюджет токенов: сколько израсходовано и сколько разрешено.
///
/// Считается по факту (`TurnFinished.usage`), а не по оценке модели. Лимит 0 — без ограничения.
/// День фиксируется по UTC: при смене суток счётчик обнуляется.
#[derive(Debug, Default)]
pub struct Budget {
    limit_tokens: AtomicI64,
    used_tokens: AtomicI64,
    day: AtomicI64,
}

impl Budget {
    /// Новый бюджет без ограничения.
    #[must_use]
    pub fn new() -> Self {
        Self {
            limit_tokens: AtomicI64::new(0),
            used_tokens: AtomicI64::new(0),
            day: AtomicI64::new(utc_day()),
        }
    }

    /// Задать суточный лимит (0 — без ограничения).
    pub fn set_limit(&self, tokens: i64) {
        self.rollover();
        self.limit_tokens.store(tokens.max(0), Ordering::Relaxed);
    }

    /// Текущий лимит.
    #[must_use]
    pub fn limit(&self) -> i64 {
        self.limit_tokens.load(Ordering::Relaxed)
    }

    /// Израсходовано за сутки.
    #[must_use]
    pub fn used(&self) -> i64 {
        self.rollover();
        self.used_tokens.load(Ordering::Relaxed)
    }

    /// Учесть расход хода.
    pub fn add(&self, tokens: i64) {
        self.rollover();
        if tokens > 0 {
            self.used_tokens.fetch_add(tokens, Ordering::Relaxed);
        }
    }

    /// Исчерпан ли бюджет.
    #[must_use]
    pub fn exhausted(&self) -> bool {
        let limit = self.limit();
        limit > 0 && self.used() >= limit
    }

    /// Ступень бюджета по порогам ADR-0016 (70% / 90% / 100%).
    #[must_use]
    pub fn level(&self) -> BudgetLevel {
        let limit = self.limit();
        if limit <= 0 {
            return BudgetLevel::Ok;
        }
        let used = self.used();
        if used >= limit {
            BudgetLevel::Hard
        } else if used * 100 >= limit * 90 {
            BudgetLevel::Warn
        } else if used * 100 >= limit * 70 {
            BudgetLevel::Soft
        } else {
            BudgetLevel::Ok
        }
    }

    /// Обнулить счётчик при смене суток (UTC).
    fn rollover(&self) {
        let today = utc_day();
        let stored = self.day.load(Ordering::Relaxed);
        if stored != today
            && self
                .day
                .compare_exchange(stored, today, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        {
            self.used_tokens.store(0, Ordering::Relaxed);
        }
    }
}

/// Номер суток по UTC (для суточного бюджета).
fn utc_day() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| (value.as_secs() / 86_400) as i64)
        .unwrap_or_default()
}

/// Общее состояние демона.
pub struct AppState {
    /// Конфигурация.
    pub config: Config,
    /// Токен доступа (Bearer).
    pub token: String,
    /// Провайдер модели.
    pub provider: Arc<dyn LlmProvider>,
    /// Реестр инструментов.
    pub tools: Arc<ToolRegistry>,
    /// Время старта.
    pub started_at: Instant,
    /// Живые сессии.
    pub sessions: Mutex<HashMap<String, SessionRuntime>>,
    /// Токены отмены текущих ходов.
    pub cancels: Mutex<HashMap<String, CancellationToken>>,
    /// Шина живых событий (дельты стрима).
    pub bus: EventBus,
    /// Слоты одновременных ходов (ADR-0007 §4).
    pub slots: Arc<Semaphore>,
    /// Запомненные результаты по `Idempotency-Key`.
    pub idempotency: Mutex<HashMap<String, IdempotentTurn>>,
    /// Дерево воркспейсов.
    pub workspaces: WorkspaceStore,
    /// Версионируемые пресеты.
    pub presets: PresetStore,
    /// Память (SQLite + FTS5).
    pub memory: Arc<MemoryStore>,
    /// Канбан (SQLite с транзакциями).
    pub kanban: Arc<KanbanStore>,
    /// Каналы между сессиями.
    pub channels: Arc<ChannelStore>,
    /// Выданные capability.
    pub capabilities: Capabilities,
    /// SRE-контур: метрики и инциденты.
    pub sre: Arc<Sre>,
    /// Цели с версиями и планом.
    pub goals: Arc<GoalStore>,
    /// Команды: лид, участники, заявки.
    pub teams: Arc<TeamStore>,
    /// Каналы уведомлений и журнал доставок (ADR-0016).
    pub notify: Arc<crate::notify::NotifyHub>,
    /// Бюджет токенов: останавливает автопилот, когда деньги кончились.
    pub budget: Arc<Budget>,
    /// Автопилот: цикл выдачи и сбора по таймеру.
    pub autopilot: Arc<Autopilot>,
    /// Корни для автосинхронизации досок (только явный `DSH_PROJECTS_ROOT`; по умолчанию пусто).
    pub sync_roots: Vec<PathBuf>,
}

impl AppState {
    /// Создать состояние.
    #[must_use]
    pub fn new(
        config: Config,
        token: String,
        provider: Arc<dyn LlmProvider>,
        tools: Arc<ToolRegistry>,
    ) -> Self {
        let memory = Self::open_memory(&config);
        Self::with_memory(config, token, provider, tools, memory)
    }

    /// Состояние с готовым хранилищем памяти (нужно, чтобы инструменты памяти попали в реестр).
    #[must_use]
    pub fn with_memory(
        config: Config,
        token: String,
        provider: Arc<dyn LlmProvider>,
        tools: Arc<ToolRegistry>,
        memory: Arc<MemoryStore>,
    ) -> Self {
        let data_dir = config.paths.data_dir.clone();
        Self {
            config,
            token,
            provider,
            tools,
            started_at: Instant::now(),
            sessions: Mutex::new(HashMap::new()),
            cancels: Mutex::new(HashMap::new()),
            bus: EventBus::default(),
            slots: Arc::new(Semaphore::new(4)),
            idempotency: Mutex::new(HashMap::new()),
            memory,
            capabilities: Capabilities::default(),
            sre: Arc::new(Sre::new(dsh_sre::Thresholds::default())),
            teams: Arc::new(
                TeamStore::open(&data_dir.join("teams.db")).unwrap_or_else(|error| {
                    eprintln!("dsh-server: команды недоступны, работаю в памяти: {error}");
                    TeamStore::open_in_memory().expect("команды в ОЗУ должны открываться")
                }),
            ),
            notify: Arc::new(crate::notify::hub_with_env()),
            budget: Arc::new(Budget::new()),
            autopilot: Arc::new(Autopilot::new()),
            sync_roots: Self::default_sync_roots(),
            goals: Arc::new(
                GoalStore::open(&data_dir.join("goals.db")).unwrap_or_else(|error| {
                    eprintln!("dsh-server: цели недоступны, работаю в памяти: {error}");
                    GoalStore::open_in_memory().expect("цели в ОЗУ должны открываться")
                }),
            ),
            channels: Arc::new(
                ChannelStore::open(&data_dir.join("channels.db")).unwrap_or_else(|error| {
                    eprintln!("dsh-server: каналы недоступны, работаю в памяти: {error}");
                    ChannelStore::open_in_memory().expect("каналы в ОЗУ должны открываться")
                }),
            ),
            kanban: Arc::new(
                KanbanStore::open(&data_dir.join("kanban.db")).unwrap_or_else(|error| {
                    eprintln!("dsh-server: канбан недоступен, работаю в памяти: {error}");
                    KanbanStore::open_in_memory().expect("канбан в ОЗУ должен открываться")
                }),
            ),
            workspaces: WorkspaceStore::new(data_dir.clone()),
            presets: PresetStore::new(data_dir.join("presets")),
        }
    }

    /// Открыть хранилище памяти; при недоступном каталоге — в ОЗУ (сервис не падает из-за хранилища).
    #[must_use]
    pub fn open_memory(config: &Config) -> Arc<MemoryStore> {
        let memory_path = config.paths.memory_dir.join("memory.db");
        Arc::new(MemoryStore::open(&memory_path).unwrap_or_else(|error| {
            eprintln!(
                "dsh-server: память недоступна ({}), работаю в памяти: {error}",
                memory_path.display()
            );
            MemoryStore::open_in_memory().expect("память в ОЗУ должна открываться всегда")
        }))
    }

    /// Каталог сессий на диске.
    #[must_use]
    pub fn sessions_dir(&self) -> &Path {
        &self.config.paths.sessions_dir
    }

    /// Каталог конкретной сессии.
    #[must_use]
    pub fn session_dir(&self, id: &str) -> PathBuf {
        self.config.paths.sessions_dir.join(id)
    }

    /// Зарегистрировать сессию в рантайме (если её там нет).
    pub async fn ensure_runtime(&self, id: &str) -> SessionRuntime {
        let mut sessions = self.sessions.lock().await;
        sessions.entry(id.to_owned()).or_default().clone()
    }

    /// Найти живую сессию роли в воркспейсе (ADR-0012: переиспользование по умолчанию).
    ///
    /// Сканирует заголовки сессий на диске: живых сессий десятки, а не тысячи, потому что
    /// сессии-роли переиспользуются, а архивные в поиск не попадают.
    pub async fn find_session_by_role(
        &self,
        workspace_id: &str,
        role: &str,
    ) -> Option<dsh_session::SessionMeta> {
        let mut entries = tokio::fs::read_dir(self.sessions_dir()).await.ok()?;
        let mut found: Option<dsh_session::SessionMeta> = None;
        while let Ok(Some(entry)) = entries.next_entry().await {
            if !entry.path().is_dir() {
                continue;
            }
            let paths = dsh_session::SessionPaths::new(entry.path());
            let Ok(meta) = paths.read_meta().await else {
                continue;
            };
            if meta.archived_at_ms.is_some()
                || meta.workspace_id.as_deref() != Some(workspace_id)
                || meta.role.as_deref() != Some(role)
            {
                continue;
            }
            // Берём самую свежую сессию роли.
            let newer = found
                .as_ref()
                .is_none_or(|current| meta.created_at_ms > current.created_at_ms);
            if newer {
                found = Some(meta);
            }
        }
        found
    }

    /// Найти сессию по имени в воркспейсе (ADR-0008).
    pub async fn find_session_by_name(
        &self,
        workspace_id: &str,
        name: &str,
    ) -> Option<dsh_session::SessionMeta> {
        let mut entries = tokio::fs::read_dir(self.sessions_dir()).await.ok()?;
        while let Ok(Some(entry)) = entries.next_entry().await {
            if !entry.path().is_dir() {
                continue;
            }
            let paths = dsh_session::SessionPaths::new(entry.path());
            let Ok(meta) = paths.read_meta().await else {
                continue;
            };
            if meta.archived_at_ms.is_none()
                && meta.workspace_id.as_deref() == Some(workspace_id)
                && meta.name.as_deref() == Some(name)
            {
                return Some(meta);
            }
        }
        None
    }

    /// Число живых (не архивных) сессий: всего и в указанном воркспейсе.
    pub async fn count_sessions(&self, workspace_id: Option<&str>) -> (usize, usize) {
        let mut total = 0usize;
        let mut in_workspace = 0usize;
        let Ok(mut entries) = tokio::fs::read_dir(self.sessions_dir()).await else {
            return (0, 0);
        };
        while let Ok(Some(entry)) = entries.next_entry().await {
            if !entry.path().is_dir() {
                continue;
            }
            let Ok(meta) = dsh_session::SessionPaths::new(entry.path())
                .read_meta()
                .await
            else {
                continue;
            };
            if meta.archived_at_ms.is_some() {
                continue;
            }
            total += 1;
            if let Some(workspace_id) = workspace_id
                && meta.workspace_id.as_deref() == Some(workspace_id)
            {
                in_workspace += 1;
            }
        }
        (total, in_workspace)
    }

    /// Заголовок сессии по идентификатору.
    pub async fn session_meta(&self, id: &str) -> Option<dsh_session::SessionMeta> {
        dsh_session::SessionPaths::new(self.session_dir(id))
            .read_meta()
            .await
            .ok()
    }

    /// Корни, под которыми ищем проекты с досками `.kanban`.
    ///
    /// `DSH_PROJECTS_ROOT` — список через `:`; без него автопоиск выключен.
    #[must_use]
    pub fn sync_roots(&self) -> Vec<PathBuf> {
        self.sync_roots.clone()
    }

    /// Значение корней по умолчанию — **пусто**: автопоиск досок выключен.
    ///
    /// Сканировать домашний каталог пользователя по умолчанию неправильно: демон не должен сам
    /// залезать в реальные проекты. Корни задаются явно: `DSH_PROJECTS_ROOT=/путь1:/путь2`.
    #[must_use]
    pub fn default_sync_roots() -> Vec<PathBuf> {
        let Ok(value) = std::env::var("DSH_PROJECTS_ROOT") else {
            return Vec::new();
        };
        value
            .split(':')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(PathBuf::from)
            .collect()
    }

    /// Текущее состояние сессии.
    pub async fn runtime(&self, id: &str) -> Option<SessionRuntime> {
        self.sessions.lock().await.get(id).cloned()
    }

    /// Начать ход: атомарно проверить занятость и занять сессию.
    ///
    /// # Errors
    ///
    /// Возвращает `Err(retry_after_ms)`, если ход уже идёт.
    pub async fn begin_turn(
        &self,
        id: &str,
        turn_id: &str,
        cancel: CancellationToken,
    ) -> Result<(), u64> {
        let mut sessions = self.sessions.lock().await;
        let runtime = sessions.entry(id.to_owned()).or_default();
        if runtime.lifecycle == Lifecycle::Working {
            return Err(1_000);
        }
        runtime.lifecycle = Lifecycle::Working;
        runtime.activity = Activity::Thinking;
        runtime.current_turn = Some(turn_id.to_owned());
        runtime.last_activity = SystemTime::now();
        runtime.finished_at = None;
        drop(sessions);

        self.cancels.lock().await.insert(id.to_owned(), cancel);
        Ok(())
    }

    /// Обновить активность сессии.
    pub async fn set_activity(&self, id: &str, activity: Activity) {
        let mut sessions = self.sessions.lock().await;
        if let Some(runtime) = sessions.get_mut(id) {
            runtime.activity = activity;
            runtime.last_activity = SystemTime::now();
        }
    }

    /// Записать итог последнего хода: успех или ошибку (для сбора результата доской).
    pub async fn record_turn_outcome(&self, id: &str, ok: bool, error: Option<String>) {
        let mut sessions = self.sessions.lock().await;
        if let Some(runtime) = sessions.get_mut(id) {
            runtime.last_turn_ok = Some(ok);
            runtime.last_turn_error = error;
        }
    }

    /// Итог последнего хода сессии: `None` — ходов не было, `Some(true/false)` — успех/ошибка.
    pub async fn turn_outcome(&self, id: &str) -> Option<(bool, Option<String>)> {
        let sessions = self.sessions.lock().await;
        sessions.get(id).and_then(|runtime| {
            runtime
                .last_turn_ok
                .map(|ok| (ok, runtime.last_turn_error.clone()))
        })
    }

    /// Завершить ход.
    pub async fn finish_turn(&self, id: &str) {
        let mut sessions = self.sessions.lock().await;
        if let Some(runtime) = sessions.get_mut(id) {
            runtime.lifecycle = Lifecycle::Idle;
            runtime.activity = Activity::Done;
            runtime.current_turn = None;
            runtime.last_activity = SystemTime::now();
            runtime.finished_at = Some(SystemTime::now());
        }
        self.cancels.lock().await.remove(id);
    }

    /// Отменить текущий ход сессии.
    ///
    /// Возвращает `true`, если было что отменять.
    pub async fn cancel_turn(&self, id: &str) -> bool {
        let cancels = self.cancels.lock().await;
        match cancels.get(id) {
            Some(token) => {
                token.cancel();
                true
            }
            None => false,
        }
    }
}

/// Сгенерировать токен доступа (32 случайных байта, hex).
///
/// # Errors
///
/// Ошибка системного генератора случайных чисел.
pub fn generate_token() -> Result<String, getrandom::Error> {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes)?;
    Ok(hex::encode(bytes))
}

/// Прочитать токен из файла или создать его.
///
/// # Errors
///
/// Ошибка ввода-вывода или генератора случайных чисел.
pub async fn load_or_create_token(path: &Path) -> std::io::Result<String> {
    match tokio::fs::read_to_string(path).await {
        Ok(token) if !token.trim().is_empty() => Ok(token.trim().to_owned()),
        Ok(_) | Err(_) => {
            let token = generate_token().map_err(|error| {
                std::io::Error::other(format!("генератор случайных чисел: {error}"))
            })?;
            if let Some(parent) = path.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            tokio::fs::write(path, &token).await?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ =
                    tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).await;
            }
            Ok(token)
        }
    }
}

/// Встроенные ролевые пресеты (ADR-0015 §2): имя → (персона, разрешённые инструменты).
pub const ROLE_PRESETS: &[(&str, &str, &[&str])] = &[
    (
        "analyst",
        "Аналитик: разбирает концепт, задаёт вопросы, пишет документы и выводы. Ничего не ломает.",
        &["read_file", "list_dir", "write_file"],
    ),
    (
        "manager",
        "Менеджер: держит цель и доску, нарезает карточки, следит за сроками и блокерами.",
        &["read_file", "list_dir", "write_file"],
    ),
    (
        "orchestrator",
        "Оркестратор: распределяет работу внутри воркспейса, следит за слотами и зависимостями.",
        &["read_file", "list_dir"],
    ),
    (
        "worker",
        "Исполнитель: пишет код и конфиги в воркспейсе, запускает проверки, не пушит и не мержит.",
        &["read_file", "write_file", "list_dir"],
    ),
    (
        "reviewer",
        "Ревьюер: читает диффы и файлы, ищет дефекты и нарушения контрактов. Только чтение.",
        &["read_file", "list_dir"],
    ),
    (
        "tester",
        "Тестер: проверяет поведение по критериям приёмки, фиксирует воспроизводимые сценарии. Только чтение.",
        &["read_file", "list_dir"],
    ),
];

/// Создать недостающие ролевые пресеты (идемпотентно: существующие не трогаются).
///
/// # Errors
///
/// Ошибки хранилища пресетов.
pub async fn seed_role_presets(state: &AppState) -> Result<(), dsh_preset::PresetError> {
    let existing = state.presets.list().await?;
    for (name, persona, tools) in ROLE_PRESETS {
        if existing.iter().any(|preset| preset.name == *name) {
            continue;
        }
        let spec = dsh_preset::PresetSpec {
            persona: Some((*persona).to_owned()),
            tools_allow: tools.iter().map(|tool| (*tool).to_owned()).collect(),
            ..dsh_preset::PresetSpec::default()
        };
        state.presets.create(name, spec).await?;
    }
    Ok(())
}

/// Починить все журналы на диске (незакрытые ходы после падения).
///
/// # Errors
///
/// Ошибки чтения каталога; ошибки отдельных журналов логируются и не прерывают проход.
pub async fn repair_all(state: &AppState) -> std::io::Result<dsh_session::RepairReport> {
    let mut total = dsh_session::RepairReport::default();
    let mut entries = match tokio::fs::read_dir(state.sessions_dir()).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(total),
        Err(error) => return Err(error),
    };
    while let Some(entry) = entries.next_entry().await? {
        if !entry.path().is_dir() {
            continue;
        }
        match dsh_session::repair_session(&entry.path()).await {
            Ok(report) => {
                total.closed_turns += report.closed_turns;
                total.unknown_results += report.unknown_results;
            }
            Err(error) => eprintln!(
                "dsh-server: не удалось починить {}: {error}",
                entry.path().display()
            ),
        }
    }
    Ok(total)
}

/// Удалить устаревшие записи идемпотентности (TTL 24 часа).
pub async fn prune_idempotency(state: &AppState) {
    let mut map = state.idempotency.lock().await;
    map.retain(|_, value| {
        value
            .at
            .elapsed()
            .map(|elapsed| elapsed < std::time::Duration::from_secs(24 * 60 * 60))
            .unwrap_or(true)
    });
}

/// Текущее время в миллисекундах UNIX.
#[must_use]
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn done_window_expires_to_idle() {
        let mut runtime = SessionRuntime {
            activity: Activity::Done,
            finished_at: Some(SystemTime::now()),
            ..SessionRuntime::default()
        };
        assert_eq!(runtime.effective_activity(), Activity::Done);

        runtime.finished_at = Some(SystemTime::now() - DONE_WINDOW - Duration::from_secs(1));
        assert_eq!(runtime.effective_activity(), Activity::Idle);
    }

    #[tokio::test]
    async fn token_is_created_with_random_value() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("server/token");
        let first = load_or_create_token(&path).await.expect("создание");
        assert_eq!(first.len(), 64);
        let second = load_or_create_token(&path).await.expect("чтение");
        assert_eq!(first, second);
    }

    #[tokio::test]
    async fn repair_all_closes_interrupted_sessions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let session_root = dir.path().join("sessions").join("s-1");
        let mut writer = dsh_session::SessionWriter::open(&session_root, "s-1", "m")
            .await
            .expect("журнал");
        writer
            .append(dsh_core::SessionEvent::TurnStarted {
                turn_id: "t1".to_owned(),
            })
            .await
            .expect("запись");
        writer.close().await.expect("закрытие");

        let mut config = Config::default();
        config.paths.sessions_dir = dir.path().join("sessions");
        let provider: Arc<dyn LlmProvider> = Arc::new(dsh_llm::MockProvider::new(Vec::new()));
        let state = AppState::new(
            config,
            "t".to_owned(),
            provider,
            Arc::new(ToolRegistry::new()),
        );

        let report = repair_all(&state).await.expect("починка");
        assert_eq!(report.closed_turns, 1);
    }

    #[tokio::test]
    async fn turn_lifecycle_transitions() {
        let config = Config::default();
        let provider: Arc<dyn LlmProvider> = Arc::new(dsh_llm::MockProvider::new(Vec::new()));
        let state = AppState::new(
            config,
            "t".to_owned(),
            provider,
            Arc::new(ToolRegistry::new()),
        );

        state
            .begin_turn("s1", "turn-1", CancellationToken::new())
            .await
            .expect("начало");
        assert!(
            state
                .begin_turn("s1", "turn-2", CancellationToken::new())
                .await
                .is_err()
        );
        assert_eq!(
            state.runtime("s1").await.expect("сессия").lifecycle,
            Lifecycle::Working
        );

        state.finish_turn("s1").await;
        let runtime = state.runtime("s1").await.expect("сессия");
        assert_eq!(runtime.lifecycle, Lifecycle::Idle);
        assert_eq!(runtime.effective_activity(), Activity::Done);
    }
}
