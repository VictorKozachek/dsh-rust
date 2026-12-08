//! Дерево воркспейсов: модель, хранение и наследование политики (ADR-0015 §1).
//!
//! Воркспейс — граница изоляции: инструменты сессии видят только его корень, память и доска
//! привязаны к нему, а политика дочернего воркспейса не может быть шире родительской.
//! Хранение — один JSON-файл в каталоге данных, запись атомарная (temp + rename).

use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Ошибка работы с деревом воркспейсов.
#[derive(Debug, thiserror::Error)]
pub enum WorkspaceError {
    /// Ошибка ввода-вывода.
    #[error("ошибка ввода-вывода: {0}")]
    Io(#[from] std::io::Error),
    /// Ошибка JSON.
    #[error("ошибка JSON: {0}")]
    Serde(#[from] serde_json::Error),
    /// Некорректный путь воркспейса.
    #[error("некорректный путь воркспейса: {0}")]
    InvalidPath(String),
    /// Воркспейс не найден.
    #[error("воркспейс не найден: {0}")]
    NotFound(String),
    /// Нарушено правило вложенности или глубины.
    #[error("нарушена структура дерева: {0}")]
    Tree(String),
    /// Политика ребёнка шире родительской.
    #[error("политика воркспейса шире родительской: {0}")]
    Policy(String),
}

/// Назначение воркспейса.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceKind {
    /// Корень проекта.
    Project,
    /// Направление (backend, mobile…).
    Direction,
    /// Сервис внутри направления.
    Service,
}

/// Политика доступа воркспейса.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspacePolicy {
    /// Разрешена ли запись инструментами.
    pub allow_write: bool,
    /// Предел вывода инструмента в байтах.
    pub max_output_bytes: usize,
    /// Разрешённые корни (пусто — наследуются от родителя; у корневого проекта — его путь).
    #[serde(default)]
    pub allowed_roots: Vec<PathBuf>,
}

impl WorkspacePolicy {
    /// Политика по умолчанию для корня воркспейса.
    #[must_use]
    pub fn for_root(path: &Path) -> Self {
        Self {
            allow_write: true,
            max_output_bytes: 64 * 1024,
            allowed_roots: vec![path.to_path_buf()],
        }
    }
}

/// Воркспейс в дереве.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    /// Идентификатор.
    pub id: String,
    /// Родитель (None — корень проекта).
    #[serde(default)]
    pub parent_id: Option<String>,
    /// Канонический путь.
    pub path: PathBuf,
    /// Человеческое имя.
    pub name: String,
    /// Назначение.
    pub kind: WorkspaceKind,
    /// Политика.
    pub policy: WorkspacePolicy,
    /// Время создания, ms UNIX.
    pub created_at_ms: i64,
    /// Время архивации, ms UNIX (None — активен).
    #[serde(default)]
    pub archived_at_ms: Option<i64>,
}

/// Запрос на добавление воркспейса.
#[derive(Debug, Clone)]
pub struct AddWorkspace {
    /// Родитель (None — корневой проект).
    pub parent_id: Option<String>,
    /// Путь к каталогу проекта.
    pub path: PathBuf,
    /// Имя; по умолчанию — имя каталога.
    pub name: Option<String>,
    /// Назначение; по умолчанию — `Service` для детей, `Project` для корня.
    pub kind: Option<WorkspaceKind>,
    /// Политика; по умолчанию — политика родителя с тем же пределом вывода.
    pub policy: Option<WorkspacePolicy>,
}

/// Максимальная глубина дерева: проект → направление → сервис → подсистема.
pub const MAX_DEPTH: usize = 4;

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    workspaces: Vec<Workspace>,
}

/// Хранилище воркспейсов в каталоге данных.
#[derive(Debug, Clone)]
pub struct WorkspaceStore {
    dir: PathBuf,
}

impl WorkspaceStore {
    /// Хранилище в указанном каталоге данных.
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// Путь к файлу состояния.
    #[must_use]
    pub fn state_file(&self) -> PathBuf {
        self.dir.join("workspaces.json")
    }

    /// Добавить воркспейс. Повторное добавление того же канонического пути возвращает
    /// существующий воркспейс с `created = false` (идемпотентность).
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::InvalidPath`], [`WorkspaceError::Tree`], [`WorkspaceError::Policy`].
    pub async fn add(&self, request: AddWorkspace) -> Result<(Workspace, bool), WorkspaceError> {
        let canonical = std::fs::canonicalize(&request.path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                WorkspaceError::InvalidPath(format!(
                    "каталог не найден: {}",
                    request.path.display()
                ))
            } else {
                WorkspaceError::Io(error)
            }
        })?;
        if !canonical.is_dir() {
            return Err(WorkspaceError::InvalidPath(format!(
                "не каталог: {}",
                canonical.display()
            )));
        }

        let mut state = self.load().await?;
        if let Some(existing) = state
            .workspaces
            .iter()
            .find(|workspace| workspace.path == canonical && workspace.archived_at_ms.is_none())
        {
            return Ok((existing.clone(), false));
        }

        let (parent, depth) = match &request.parent_id {
            Some(parent_id) => {
                let parent = state
                    .workspaces
                    .iter()
                    .find(|workspace| &workspace.id == parent_id)
                    .ok_or_else(|| WorkspaceError::NotFound(parent_id.clone()))?
                    .clone();
                if !canonical.starts_with(&parent.path) {
                    return Err(WorkspaceError::Tree(format!(
                        "путь {} не внутри родительского {}",
                        canonical.display(),
                        parent.path.display()
                    )));
                }
                let depth = self.depth_of(&state, &parent.id)? + 1;
                (Some(parent), depth)
            }
            None => (None, 1),
        };
        if depth > MAX_DEPTH {
            return Err(WorkspaceError::Tree(format!(
                "глубина {depth} превышает предел {MAX_DEPTH}"
            )));
        }

        let request_policy = request.policy.map(canonicalize_roots);
        let policy = match (&parent, request_policy) {
            (None, Some(policy)) => policy,
            (None, None) => WorkspacePolicy::for_root(&canonical),
            (Some(parent), Some(policy)) => {
                self.validate_narrowing(&parent.policy, &policy)?;
                policy
            }
            (Some(parent), None) => {
                let mut inherited = parent.policy.clone();
                inherited.allowed_roots = vec![canonical.clone()];
                inherited
            }
        };

        let workspace = Workspace {
            id: format!("ws-{}-{}", now_ms(), state.workspaces.len()),
            parent_id: request.parent_id,
            path: canonical.clone(),
            name: request
                .name
                .or_else(|| {
                    canonical
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                })
                .unwrap_or_else(|| "workspace".to_owned()),
            kind: request.kind.unwrap_or(if parent.is_some() {
                WorkspaceKind::Service
            } else {
                WorkspaceKind::Project
            }),
            policy,
            created_at_ms: now_ms(),
            archived_at_ms: None,
        };
        state.workspaces.push(workspace.clone());
        self.save(&state).await?;
        Ok((workspace, true))
    }

    /// Все активные воркспейсы.
    ///
    /// # Errors
    ///
    /// Ошибки чтения состояния.
    pub async fn list(&self) -> Result<Vec<Workspace>, WorkspaceError> {
        let state = self.load().await?;
        Ok(state
            .workspaces
            .into_iter()
            .filter(|workspace| workspace.archived_at_ms.is_none())
            .collect())
    }

    /// Воркспейс по идентификатору.
    ///
    /// # Errors
    ///
    /// Ошибки чтения состояния.
    pub async fn get(&self, id: &str) -> Result<Option<Workspace>, WorkspaceError> {
        let state = self.load().await?;
        Ok(state
            .workspaces
            .into_iter()
            .find(|workspace| workspace.id == id))
    }

    /// Эффективная политика с учётом всей цепочки предков.
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::NotFound`], если воркспейса нет.
    pub async fn effective_policy(&self, id: &str) -> Result<WorkspacePolicy, WorkspaceError> {
        let state = self.load().await?;
        let workspace = state
            .workspaces
            .iter()
            .find(|workspace| workspace.id == id)
            .ok_or_else(|| WorkspaceError::NotFound(id.to_owned()))?;

        let mut policy = workspace.policy.clone();
        let mut current = workspace.clone();
        while let Some(parent_id) = &current.parent_id {
            let parent = state
                .workspaces
                .iter()
                .find(|workspace| &workspace.id == parent_id)
                .ok_or_else(|| WorkspaceError::NotFound(parent_id.clone()))?;
            policy.allow_write = policy.allow_write && parent.policy.allow_write;
            policy.max_output_bytes = policy.max_output_bytes.min(parent.policy.max_output_bytes);
            if policy.allowed_roots.is_empty() {
                policy.allowed_roots = parent.policy.allowed_roots.clone();
            }
            current = parent.clone();
        }
        Ok(policy)
    }

    /// Поддерево воркспейса (сам узел и потомки).
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::NotFound`], если корня поддерева нет.
    pub async fn tree(&self, id: &str) -> Result<Vec<Workspace>, WorkspaceError> {
        let state = self.load().await?;
        if !state.workspaces.iter().any(|workspace| workspace.id == id) {
            return Err(WorkspaceError::NotFound(id.to_owned()));
        }
        let mut result = Vec::new();
        let mut stack = vec![id.to_owned()];
        while let Some(current) = stack.pop() {
            if let Some(workspace) = state
                .workspaces
                .iter()
                .find(|workspace| workspace.id == current)
            {
                result.push(workspace.clone());
                stack.extend(
                    state
                        .workspaces
                        .iter()
                        .filter(|workspace| {
                            workspace.parent_id.as_deref() == Some(current.as_str())
                        })
                        .map(|workspace| workspace.id.clone()),
                );
            }
        }
        result.sort_by(|left, right| left.path.cmp(&right.path));
        Ok(result)
    }

    /// Архивировать воркспейс (только лист).
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::Tree`], если есть активные дети.
    pub async fn archive(&self, id: &str) -> Result<Workspace, WorkspaceError> {
        let mut state = self.load().await?;
        if state.workspaces.iter().any(|workspace| {
            workspace.parent_id.as_deref() == Some(id) && workspace.archived_at_ms.is_none()
        }) {
            return Err(WorkspaceError::Tree(
                "у воркспейса есть активные дочерние воркспейсы".to_owned(),
            ));
        }
        let workspace = state
            .workspaces
            .iter_mut()
            .find(|workspace| workspace.id == id)
            .ok_or_else(|| WorkspaceError::NotFound(id.to_owned()))?;
        workspace.archived_at_ms = Some(now_ms());
        let result = workspace.clone();
        self.save(&state).await?;
        Ok(result)
    }

    /// Глубина узла в дереве (корень — 1).
    fn depth_of(&self, state: &State, id: &str) -> Result<usize, WorkspaceError> {
        let mut depth = 1;
        let mut current = state
            .workspaces
            .iter()
            .find(|workspace| workspace.id == id)
            .ok_or_else(|| WorkspaceError::NotFound(id.to_owned()))?;
        while let Some(parent_id) = &current.parent_id {
            depth += 1;
            if depth > MAX_DEPTH {
                break;
            }
            current = state
                .workspaces
                .iter()
                .find(|workspace| &workspace.id == parent_id)
                .ok_or_else(|| WorkspaceError::NotFound(parent_id.clone()))?;
        }
        Ok(depth)
    }

    /// Проверить, что политика ребёнка не шире родительской.
    fn validate_narrowing(
        &self,
        parent: &WorkspacePolicy,
        child: &WorkspacePolicy,
    ) -> Result<(), WorkspaceError> {
        if child.allow_write && !parent.allow_write {
            return Err(WorkspaceError::Policy(
                "запись разрешена ребёнку, но запрещена родителю".to_owned(),
            ));
        }
        if child.max_output_bytes > parent.max_output_bytes {
            return Err(WorkspaceError::Policy(
                "предел вывода ребёнка больше родительского".to_owned(),
            ));
        }
        for root in &child.allowed_roots {
            let inside = parent
                .allowed_roots
                .iter()
                .any(|parent_root| root.starts_with(parent_root));
            if !inside {
                return Err(WorkspaceError::Policy(format!(
                    "корень {} выходит за разрешённые корни родителя",
                    root.display()
                )));
            }
        }
        Ok(())
    }

    /// Прочитать состояние (отсутствие файла — пустое состояние).
    async fn load(&self) -> Result<State, WorkspaceError> {
        match tokio::fs::read(self.state_file()).await {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
            Err(error) => Err(WorkspaceError::Io(error)),
        }
    }

    /// Записать состояние атомарно.
    async fn save(&self, state: &State) -> Result<(), WorkspaceError> {
        tokio::fs::create_dir_all(&self.dir).await?;
        let path = self.state_file();
        let tmp = path.with_extension("json.tmp");
        tokio::fs::write(&tmp, serde_json::to_vec_pretty(state)?).await?;
        tokio::fs::rename(&tmp, path).await?;
        Ok(())
    }
}

/// Привести разрешённые корни политики к каноническому виду.
///
/// Пути из конфигурации и из API могут быть относительными или содержать симлинки
/// (на macOS `/var` → `/private/var`), поэтому сравнение «внутри родителя» делаем
/// по каноническим путям, иначе вложенность ломается на ровном месте.
fn canonicalize_roots(mut policy: WorkspacePolicy) -> WorkspacePolicy {
    policy.allowed_roots = policy
        .allowed_roots
        .into_iter()
        .map(|root| std::fs::canonicalize(&root).unwrap_or(root))
        .collect();
    policy
}

/// Текущее время в миллисекундах UNIX.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or_default()
}

/// Проверить, что путь не содержит компонент выхода вверх (диагностика для API).
#[must_use]
pub fn has_parent_dir(path: &Path) -> bool {
    path.components()
        .any(|component| matches!(component, Component::ParentDir))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        _dir: tempfile::TempDir,
        store: WorkspaceStore,
        root: PathBuf,
        backend: PathBuf,
        service: PathBuf,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("project");
        let backend = root.join("backend");
        let service = backend.join("user-service");
        std::fs::create_dir_all(&service).expect("каталоги");
        let store = WorkspaceStore::new(dir.path().join("data"));
        Fixture {
            _dir: dir,
            store,
            root,
            backend,
            service,
        }
    }

    async fn add(
        fixture: &Fixture,
        parent: Option<&str>,
        path: &Path,
    ) -> Result<(Workspace, bool), WorkspaceError> {
        fixture
            .store
            .add(AddWorkspace {
                parent_id: parent.map(str::to_owned),
                path: path.to_path_buf(),
                name: None,
                kind: None,
                policy: None,
            })
            .await
    }

    #[tokio::test]
    async fn adds_root_and_children_with_nested_paths() {
        let fixture = fixture();
        let (root, created) = add(&fixture, None, &fixture.root).await.expect("корень");
        assert!(created);
        let (backend, _) = add(&fixture, Some(&root.id), &fixture.backend)
            .await
            .expect("направление");
        let (service, _) = add(&fixture, Some(&backend.id), &fixture.service)
            .await
            .expect("сервис");

        assert_eq!(service.kind, WorkspaceKind::Service);
        assert_eq!(fixture.store.list().await.expect("список").len(), 3);
        let tree = fixture.store.tree(&root.id).await.expect("дерево");
        assert_eq!(tree.len(), 3);
    }

    #[tokio::test]
    async fn duplicate_path_is_idempotent() {
        let fixture = fixture();
        let (first, created) = add(&fixture, None, &fixture.root).await.expect("корень");
        let (second, created_again) = add(&fixture, None, &fixture.root).await.expect("повтор");
        assert!(created);
        assert!(!created_again);
        assert_eq!(first.id, second.id);
        assert_eq!(fixture.store.list().await.expect("список").len(), 1);
    }

    #[tokio::test]
    async fn child_outside_parent_is_rejected() {
        let fixture = fixture();
        let (root, _) = add(&fixture, None, &fixture.root).await.expect("корень");
        let outside = fixture.root.parent().expect("родитель").join("outside");
        std::fs::create_dir_all(&outside).expect("каталог");
        let error = add(&fixture, Some(&root.id), &outside)
            .await
            .expect_err("вне родителя");
        assert!(matches!(error, WorkspaceError::Tree(_)));
    }

    #[tokio::test]
    async fn depth_limit_is_enforced() {
        let fixture = fixture();
        let (mut parent, _) = add(&fixture, None, &fixture.root).await.expect("корень");
        let mut path = fixture.root.clone();
        for level in 0..MAX_DEPTH {
            path = path.join(format!("level{level}"));
            std::fs::create_dir_all(&path).expect("каталог");
            let result = add(&fixture, Some(&parent.id), &path).await;
            if level + 1 < MAX_DEPTH {
                parent = result.expect("уровень").0;
            } else {
                let error = result.expect_err("глубина превышена");
                assert!(matches!(error, WorkspaceError::Tree(_)));
            }
        }
    }

    #[tokio::test]
    async fn policy_narrows_from_parent() {
        let fixture = fixture();
        let (root, _) = add(&fixture, None, &fixture.root).await.expect("корень");
        let (backend, _) = add(&fixture, Some(&root.id), &fixture.backend)
            .await
            .expect("направление");
        let narrow = WorkspacePolicy {
            allow_write: false,
            max_output_bytes: 1024,
            allowed_roots: vec![fixture.backend.clone()],
        };
        let (service, _) = fixture
            .store
            .add(AddWorkspace {
                parent_id: Some(backend.id.clone()),
                path: fixture.service.clone(),
                name: None,
                kind: None,
                policy: Some(narrow.clone()),
            })
            .await
            .expect("сервис");

        let effective = fixture
            .store
            .effective_policy(&service.id)
            .await
            .expect("политика");
        assert!(!effective.allow_write);
        assert_eq!(effective.max_output_bytes, 1024);
        assert_eq!(
            effective.allowed_roots,
            vec![std::fs::canonicalize(&fixture.backend).expect("канонический путь")]
        );
    }

    #[tokio::test]
    async fn widening_policy_is_rejected() {
        let fixture = fixture();
        let (root, _) = add(&fixture, None, &fixture.root).await.expect("корень");
        let wider = WorkspacePolicy {
            allow_write: true,
            max_output_bytes: 8 * 1024 * 1024,
            allowed_roots: vec![fixture.root.clone()],
        };
        let error = fixture
            .store
            .add(AddWorkspace {
                parent_id: Some(root.id),
                path: fixture.backend.clone(),
                name: None,
                kind: None,
                policy: Some(wider),
            })
            .await
            .expect_err("шире родителя");
        assert!(matches!(error, WorkspaceError::Policy(_)));
    }

    #[tokio::test]
    async fn archive_rejects_parent_with_children() {
        let fixture = fixture();
        let (root, _) = add(&fixture, None, &fixture.root).await.expect("корень");
        let (backend, _) = add(&fixture, Some(&root.id), &fixture.backend)
            .await
            .expect("направление");
        let (service, _) = add(&fixture, Some(&backend.id), &fixture.service)
            .await
            .expect("сервис");

        // У направления есть активный сервис — архивировать нельзя.
        let error = fixture
            .store
            .archive(&backend.id)
            .await
            .expect_err("есть дети");
        assert!(matches!(error, WorkspaceError::Tree(_)));

        // Лист архивируется, после этого — родитель.
        fixture.store.archive(&service.id).await.expect("лист");
        fixture.store.archive(&backend.id).await.expect("родитель");
    }

    #[test]
    fn detects_parent_dir_components() {
        assert!(has_parent_dir(Path::new("../etc")));
        assert!(!has_parent_dir(Path::new("src/lib.rs")));
    }
}
