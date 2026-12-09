//! Обзор в реальном времени: сессии по воркспейсам и их состояния (K-059).
//!
//! Собирается из того, что уже есть: метаданные сессий на диске, рантайм (жизненный цикл и активность),
//! доски команд (WIP) и открытые инциденты. Один снимок — один JSON; поток отдаёт его раз в N секунд.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::state::{AppState, Lifecycle};

/// Снимок состояния компании: воркспейсы, сессии, счётчики.
///
/// # Errors
///
/// Ошибки чтения каталога сессий и хранилищ.
pub async fn snapshot(state: &Arc<AppState>) -> Result<Value, crate::routes::ApiError> {
    let mut sessions: Vec<Value> = Vec::new();
    let mut by_workspace: std::collections::HashMap<String, (String, Vec<Value>)> =
        std::collections::HashMap::new();
    let mut counts = json!({
        "working": 0, "thinking": 0, "running": 0, "editing": 0, "asking": 0, "done": 0, "idle": 0
    });

    if let Ok(mut entries) = tokio::fs::read_dir(state.sessions_dir()).await {
        while let Ok(Some(entry)) = entries.next_entry().await {
            if !entry.path().is_dir() {
                continue;
            }
            let paths = dsh_session::SessionPaths::new(entry.path());
            let Ok(meta) = paths.read_meta().await else {
                continue;
            };
            if meta.archived_at_ms.is_some() {
                continue;
            }
            let runtime = state.runtime(&meta.id).await;
            let lifecycle = runtime
                .as_ref()
                .map(|runtime| runtime.lifecycle)
                .unwrap_or(Lifecycle::Idle);
            let activity = runtime
                .as_ref()
                .map(super::state::SessionRuntime::effective_activity);
            let activity_name = match activity {
                Some(crate::state::Activity::Thinking) => "thinking",
                Some(crate::state::Activity::Running) => "running",
                Some(crate::state::Activity::Editing) => "editing",
                Some(crate::state::Activity::Done) => "done",
                _ => "idle",
            };
            if let Some(map) = counts.as_object_mut() {
                if lifecycle == Lifecycle::Working {
                    *map.get_mut("working").unwrap_or(&mut Value::Null) =
                        json!(map.get("working").and_then(Value::as_u64).unwrap_or(0) + 1);
                }
                let key = activity_name.to_owned();
                let current = map.get(&key).and_then(Value::as_u64).unwrap_or(0);
                map.insert(key, json!(current + 1));
            }

            let workspace_id = meta
                .workspace_id
                .clone()
                .unwrap_or_else(|| "unassigned".to_owned());
            let session = json!({
                "id": meta.id,
                "name": meta.name,
                "role": meta.role,
                "title": meta.title,
                "model": meta.model,
                "lifecycle": lifecycle,
                "activity": activity_name,
                "busy": lifecycle == Lifecycle::Working,
                "workspace_id": workspace_id,
            });
            sessions.push(session.clone());
            by_workspace
                .entry(workspace_id.clone())
                .or_insert_with(|| (workspace_id.clone(), Vec::new()))
                .1
                .push(session);
        }
    }

    // Названия воркспейсов и их доски.
    let workspaces = state.workspaces.list().await.unwrap_or_default();
    let boards = state.kanban.list_boards(None).unwrap_or_default();
    let mut groups = Vec::new();
    for workspace in &workspaces {
        let (_, items) = by_workspace
            .remove(&workspace.id)
            .unwrap_or_else(|| (workspace.id.clone(), Vec::new()));
        let workspace_boards: Vec<Value> = boards
            .iter()
            .filter(|board| board.workspace_id == workspace.id)
            .map(|board| {
                json!({
                    "id": board.id,
                    "name": board.name,
                    "team_id": board.team_id,
                    "in_progress": board_wip(state, &board.id),
                })
            })
            .collect();
        groups.push(json!({
            "id": workspace.id,
            "name": workspace.name,
            "path": workspace.path,
            "parent_id": workspace.parent_id,
            "sessions": items,
            "boards": workspace_boards,
        }));
    }
    // Сессии без воркспейса — отдельной группой, чтобы не терялись.
    for (_key, (_id, items)) in by_workspace {
        if !items.is_empty() {
            groups.push(json!({
                "id": "unassigned",
                "name": "без воркспейса",
                "path": null,
                "parent_id": null,
                "sessions": items,
                "boards": [],
            }));
        }
    }

    let incidents = state.sre.open().len();
    Ok(json!({
        "time_ms": now_ms(),
        "sessions_total": sessions.len(),
        "counts": counts,
        "workspaces": groups,
        "incidents_open": incidents,
    }))
}

/// Сколько карточек занято в работе на доске.
fn board_wip(state: &Arc<AppState>, board_id: &str) -> usize {
    state.kanban.wip_used(board_id).unwrap_or(0)
}

/// Текущее время, ms UNIX.
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or_default()
}
