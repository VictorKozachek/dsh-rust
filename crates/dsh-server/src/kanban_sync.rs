//! Автоматическая синхронизация досок с файлами `.kanban` (K-049).
//!
//! В бою доска живёт в файлах: `.kanban/tasks/NNN.md`. Сервис не должен требовать «нажми импорт» —
//! он сам находит воркспейсы, заводит на каждый доску и подтягивает карточки, а затем повторяет это
//! по таймеру. Идемпотентность по `(доска, внешний id)`: неизменившиеся карточки не трогаются,
//! изменившиеся — обновляются (в том числе переезжают в другую колонку).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dsh_kanban::{Column, ImportCard, ImportOutcome, KanbanStore};

use crate::state::AppState;

/// Итог одной синхронизации.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct SyncReport {
    /// Найдено проектов с досками.
    pub projects: usize,
    /// Создано досок.
    pub boards_created: usize,
    /// Создано карточек.
    pub imported: usize,
    /// Обновлено карточек.
    pub updated: usize,
    /// Не изменилось.
    pub unchanged: usize,
    /// Ошибок.
    pub failed: usize,
    /// Имена файлов с ошибками.
    pub failed_files: Vec<String>,
}

impl SyncReport {
    /// Были ли изменения.
    #[must_use]
    pub fn changed(&self) -> bool {
        self.boards_created > 0 || self.imported > 0 || self.updated > 0
    }
}

/// Разобранная файловая карточка.
#[derive(Debug, Clone)]
pub struct ParsedCard {
    /// Внешний идентификатор.
    pub external_id: String,
    /// Заголовок.
    pub title: String,
    /// Описание.
    pub description: String,
    /// Роль.
    pub role: Option<String>,
    /// Колонка.
    pub column: Column,
    /// Критерии приёмки.
    pub acceptance: Vec<String>,
    /// Владелец.
    pub owner: Option<String>,
    /// Ветка.
    pub branch: Option<String>,
    /// Worktree.
    pub worktree: Option<String>,
    /// Спека.
    pub spec: Option<String>,
    /// Заметка.
    pub note: Option<String>,
    /// Токены.
    pub tokens: i64,
    /// `updated` из файла.
    pub external_updated: Option<String>,
}

/// Разобрать markdown-карточку: frontmatter + тело.
///
/// `from_card_dir` — файл лежит в `tasks/` или `cards/`; в корне воркспейса без frontmatter
/// (`README.md`, `REVIEW.md`) карточки нет.
#[must_use]
pub fn parse_card_file(path: &Path, text: &str, from_card_dir: bool) -> Option<ParsedCard> {
    let text = text.replace("\r\n", "\n");
    let mut lines = text.lines().peekable();
    let mut fields: HashMap<String, String> = HashMap::new();
    let mut has_frontmatter = false;

    if lines.peek().map(|line| line.trim()) == Some("---") {
        has_frontmatter = true;
        lines.next();
        for line in lines.by_ref() {
            let line = line.trim();
            if line == "---" {
                break;
            }
            if let Some((key, value)) = line.split_once(':') {
                fields.insert(
                    key.trim().to_lowercase(),
                    value.trim().trim_matches('"').to_owned(),
                );
            }
        }
    }
    if !from_card_dir && !has_frontmatter {
        return None;
    }
    let body: Vec<&str> = lines.collect();

    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    let field = |key: &str| {
        fields
            .get(key)
            .cloned()
            .filter(|value| !value.trim().is_empty() && value != "null")
    };

    let external_id = field("id").unwrap_or_else(|| stem.to_owned());
    let title = field("title").unwrap_or_else(|| stem.to_owned());
    let status = fields
        .get("status")
        .map(String::as_str)
        .unwrap_or("backlog");
    let column = Column::parse(status).unwrap_or(Column::Backlog);

    let mut acceptance = Vec::new();
    let mut description_lines = Vec::new();
    for line in body {
        let trimmed = line.trim_start();
        if trimmed.starts_with("- [ ]")
            || trimmed.starts_with("- [x]")
            || trimmed.starts_with("- [X]")
        {
            let text = trimmed
                .trim_start_matches("- [ ]")
                .trim_start_matches("- [x]")
                .trim_start_matches("- [X]")
                .trim()
                .to_owned();
            if !text.is_empty() {
                acceptance.push(text);
            }
            continue;
        }
        description_lines.push(line);
    }

    Some(ParsedCard {
        title: format!("#{external_id} {title}"),
        external_id,
        description: description_lines.join("\n").trim().to_owned(),
        role: field("role"),
        column,
        acceptance,
        owner: field("owner"),
        branch: field("branch"),
        worktree: field("worktree"),
        spec: field("spec"),
        note: field("note"),
        tokens: field("tokens")
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or(0),
        external_updated: field("updated").or_else(|| field("since")),
    })
}

/// Синхронизировать каталог карточек в доску.
///
/// # Errors
///
/// Ошибки чтения каталога и базы.
pub async fn sync_directory(
    store: &Arc<KanbanStore>,
    board_id: &str,
    root: &Path,
    report: &mut SyncReport,
) {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut from_subdir = true;
    for sub in ["tasks", "cards"] {
        let dir = root.join(sub);
        let Ok(mut entries) = tokio::fs::read_dir(&dir).await else {
            continue;
        };
        while let Ok(Some(entry)) = entries.next_entry().await {
            let path = entry.path();
            if path.extension().and_then(|value| value.to_str()) == Some("md") {
                files.push(path);
            }
        }
    }
    if files.is_empty() {
        from_subdir = false;
        if let Ok(mut entries) = tokio::fs::read_dir(root).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                let path = entry.path();
                if path.extension().and_then(|value| value.to_str()) == Some("md") {
                    files.push(path);
                }
            }
        }
    }
    files.sort();

    for file in files {
        let Ok(text) = tokio::fs::read_to_string(&file).await else {
            report.failed += 1;
            report.failed_files.push(file.display().to_string());
            continue;
        };
        let from_card_dir = from_subdir
            || file
                .parent()
                .and_then(|parent| parent.file_name())
                .and_then(|name| name.to_str())
                .map(|name| name == "tasks" || name == "cards")
                .unwrap_or(false);
        if !from_card_dir && !text.trim_start().starts_with("---") {
            continue;
        }
        let Some(parsed) = parse_card_file(&file, &text, from_card_dir) else {
            report.failed += 1;
            report.failed_files.push(file.display().to_string());
            continue;
        };

        let store = store.clone();
        let board = board_id.to_owned();
        let result = tokio::task::spawn_blocking(move || {
            store.import_card(
                &board,
                ImportCard {
                    external_id: &parsed.external_id,
                    title: &parsed.title,
                    description: &parsed.description,
                    role: parsed.role.as_deref(),
                    column: parsed.column,
                    acceptance: &parsed.acceptance,
                    owner: parsed.owner.as_deref(),
                    branch: parsed.branch.as_deref(),
                    worktree: parsed.worktree.as_deref(),
                    spec: parsed.spec.as_deref(),
                    note: parsed.note.as_deref(),
                    tokens: parsed.tokens,
                    external_updated: parsed.external_updated.as_deref(),
                },
            )
        })
        .await;

        match result {
            Ok(Ok((_, ImportOutcome::Created))) => report.imported += 1,
            Ok(Ok((_, ImportOutcome::Updated))) => report.updated += 1,
            Ok(Ok((_, ImportOutcome::Unchanged))) => report.unchanged += 1,
            Ok(Err(_)) | Err(_) => {
                report.failed += 1;
                report.failed_files.push(file.display().to_string());
            }
        }
    }
}

/// Найти проекты с досками под указанным корнем.
#[must_use]
pub fn discover_projects(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut projects = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let kanban = path.join(".kanban");
        if kanban.join("tasks").is_dir() || kanban.join("cards").is_dir() {
            projects.push(path);
        }
    }
    projects.sort();
    projects
}

/// Полный проход: найти проекты, завести воркспейсы и доски, синхронизировать карточки.
///
/// # Errors
///
/// Ошибки хранилища воркспейсов и канбана.
pub async fn sync_all(state: &Arc<AppState>) -> anyhow::Result<SyncReport> {
    let mut report = SyncReport::default();
    let roots = state.sync_roots();
    if roots.is_empty() {
        return Ok(report);
    }

    for root in roots {
        let projects = discover_projects(&root);
        if projects.is_empty() {
            continue;
        }
        // Корневой воркспейс — сам каталог проектов; проекты — его дети (глубина 2 из 4).
        let (root_workspace, _) = state
            .workspaces
            .add(dsh_workspace::AddWorkspace {
                parent_id: None,
                path: root.clone(),
                name: Some(
                    root.file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("projects")
                        .to_owned(),
                ),
                kind: Some(dsh_workspace::WorkspaceKind::Project),
                policy: None,
            })
            .await?;

        for project in projects {
            report.projects += 1;
            let name = project
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("project")
                .to_owned();
            let (workspace, _) = state
                .workspaces
                .add(dsh_workspace::AddWorkspace {
                    parent_id: Some(root_workspace.id.clone()),
                    path: project.clone(),
                    name: Some(name.clone()),
                    kind: Some(dsh_workspace::WorkspaceKind::Service),
                    policy: None,
                })
                .await?;

            let store = state.kanban.clone();
            let boards = store.list_boards(Some(&workspace.id))?;
            let board = match boards.into_iter().next() {
                Some(board) => board,
                None => {
                    report.boards_created += 1;
                    store.create_board(&workspace.id, &name, 3)?
                }
            };

            let kanban_dir = project.join(".kanban");
            sync_directory(&store, &board.id, &kanban_dir, &mut report).await;
        }
    }
    Ok(report)
}
