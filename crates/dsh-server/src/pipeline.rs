//! Пайплайн доски: выдача наряда и сбор результата (ADR-0009, ADR-0004).
//!
//! Одна и та же логика используется ручными эндпоинтами (`/advance`, `/collect`) и таймером
//! автопилота: разное поведение «руками» и «по расписанию» — источник расхождений, которого
//! мы избегаем.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::routes::{ApiError, channel_error, internal, kanban_error};
use crate::state::AppState;

/// Выдать работу роли: взять `ready`-карточки, назначить сессию и отправить наряд.
///
/// # Errors
///
/// Ошибки хранилищ; блокировки (зависимости, WIP) возвращаются как `skipped`, а не ошибка.
pub async fn advance(
    state: &Arc<AppState>,
    board_id: &str,
    role: &str,
    workspace_hint: Option<&str>,
) -> Result<Value, ApiError> {
    let store = state.kanban.clone();
    let board_for_cards = board_id.to_owned();
    let cards = tokio::task::spawn_blocking(move || {
        store.list_cards(&board_for_cards, Some(dsh_kanban::Column::Ready))
    })
    .await
    .map_err(|error| internal(format!("список карточек упал: {error}")))?
    .map_err(kanban_error)?;

    let mut issued = Vec::new();
    let mut skipped = Vec::new();

    for card in cards {
        let card_role = card.role.clone().unwrap_or_else(|| role.to_owned());
        if card_role != role {
            continue;
        }
        let Some(workspace_id) = workspace_hint
            .map(str::to_owned)
            .or_else(|| card.session_id.clone())
        else {
            skipped.push(json!({ "card_id": card.id, "reason": "не известен воркспейс" }));
            continue;
        };
        let Some(session) = state.find_session_by_role(&workspace_id, role).await else {
            skipped.push(json!({ "card_id": card.id, "reason": "нет живой сессии роли" }));
            continue;
        };

        // Назначаем исполнителя и переводим в работу.
        let store = state.kanban.clone();
        let card_id = card.id.clone();
        let owner = session.id.clone();
        let moved = match tokio::task::spawn_blocking(move || {
            store.move_card(&card_id, dsh_kanban::Column::InProgress, &owner, None)
        })
        .await
        {
            Ok(Ok(card)) => card,
            // Зависимости и WIP — штатный отказ: карточка остаётся в очереди, проход продолжается.
            Ok(Err(dsh_kanban::KanbanError::Rule(reason))) => {
                skipped.push(json!({ "card_id": card.id, "reason": reason }));
                continue;
            }
            Ok(Err(dsh_kanban::KanbanError::WipLimit(limit))) => {
                skipped.push(json!({ "card_id": card.id, "reason": format!("WIP-лимит {limit}") }));
                continue;
            }
            Ok(Err(error)) => return Err(kanban_error(error)),
            Err(error) => return Err(internal(format!("claim упал: {error}"))),
        };

        // Наряд уходит в сессию через вертикаль/канал: цель + критерии приёмки.
        let acceptance: Vec<String> = moved
            .acceptance
            .iter()
            .map(|item| item.text.clone())
            .collect();
        let store = state.channels.clone();
        let workspace = workspace_id.clone();
        let from = "dispatcher".to_owned();
        let to = session.id.clone();
        let title = moved.title.clone();
        let payload =
            json!({ "card_id": moved.id, "acceptance": acceptance, "board_id": board_id });
        let message = tokio::task::spawn_blocking(move || {
            let channel = store.direct_channel(&workspace, &from, &to)?;
            store.post_typed_message(
                &channel.id,
                &from,
                &title,
                &[],
                dsh_channel::MessageKind::Order,
                payload,
            )
        })
        .await
        .map_err(|error| internal(format!("наряд упал: {error}")))?
        .map_err(channel_error)?;

        issued.push(json!({
            "card_id": moved.id,
            "session_id": session.id,
            "message_id": message.id,
        }));
    }

    Ok(json!({ "issued": issued, "skipped": skipped }))
}

/// Собрать результат: успешный ход → ревью, ошибка → NACK в очередь.
///
/// # Errors
///
/// Ошибки хранилищ; спорные случаи (занятая сессия, владелец не сессия) — `skipped`.
pub async fn collect(
    state: &Arc<AppState>,
    board_id: &str,
    role: Option<&str>,
) -> Result<Value, ApiError> {
    let store = state.kanban.clone();
    let board = board_id.to_owned();
    let cards = tokio::task::spawn_blocking(move || {
        store.list_cards(&board, Some(dsh_kanban::Column::InProgress))
    })
    .await
    .map_err(|error| internal(format!("список карточек упал: {error}")))?
    .map_err(kanban_error)?;

    let mut collected = Vec::new();
    let mut skipped = Vec::new();

    for card in cards {
        if let Some(only_role) = role
            && card.role.as_deref() != Some(only_role)
        {
            continue;
        }
        let Some(owner) = card.owner.clone() else {
            skipped.push(json!({ "card_id": card.id, "reason": "нет владельца" }));
            continue;
        };
        // Владелец должен быть живой сессией: без неё судить о результате не по чему.
        if state.session_meta(&owner).await.is_none() {
            skipped.push(json!({ "card_id": card.id, "reason": "владелец не сессия" }));
            continue;
        }
        let busy = state
            .runtime(&owner)
            .await
            .map(|runtime| runtime.lifecycle == crate::state::Lifecycle::Working)
            .unwrap_or(false);
        if busy {
            skipped.push(json!({ "card_id": card.id, "reason": "ход ещё идёт" }));
            continue;
        }
        let Some((ok, error)) = state.turn_outcome(&owner).await else {
            skipped.push(json!({ "card_id": card.id, "reason": "сессия ещё не работала" }));
            continue;
        };

        if ok {
            let store = state.kanban.clone();
            let card_id = card.id.clone();
            let moved = tokio::task::spawn_blocking(move || {
                store.move_card(&card_id, dsh_kanban::Column::Review, "collector", None)
            })
            .await
            .map_err(|error| internal(format!("перевод на ревью упал: {error}")))?;
            match moved {
                Ok(card) => collected.push(json!({
                    "card_id": card.id,
                    "to": "in-review",
                    "session_id": owner,
                })),
                Err(error) => skipped.push(json!({
                    "card_id": card.id,
                    "reason": format!("{error}"),
                })),
            }
        } else {
            let store = state.kanban.clone();
            let card_id = card.id.clone();
            let reason = error.unwrap_or_else(|| "ход завершился ошибкой".to_owned());
            let short: String = reason.chars().take(300).collect();
            let reason_for_nack = short.clone();
            let result = tokio::task::spawn_blocking(move || {
                store.nack(&card_id, &reason_for_nack, "collector")
            })
            .await
            .map_err(|error| internal(format!("NACK упал: {error}")))?;
            match result {
                Ok(card) => {
                    collected.push(json!({
                        "card_id": card.id,
                        "to": "ready",
                        "reason": short,
                        "session_id": owner,
                    }));
                }
                Err(error) => skipped.push(json!({
                    "card_id": card.id,
                    "reason": format!("{error}"),
                })),
            }
        }
    }

    Ok(json!({ "collected": collected, "skipped": skipped }))
}

/// Один проход автопилота по всем доскам: сначала собрать результаты, потом выдать новую работу.
///
/// Порядок важен: сбор освобождает слоты WIP, иначе выдача упирается в лимит при живых результатах.
pub async fn run_pass(state: &Arc<AppState>, role: &str) -> Result<Value, ApiError> {
    // Деньги кончились — автопилот останавливается сам, а не «продолжает тихо».
    if state.budget.exhausted() {
        state.autopilot.set_enabled(false);
        return Ok(json!({
            "stopped": "budget",
            "used_tokens": state.budget.used(),
            "limit_tokens": state.budget.limit(),
            "boards": [],
        }));
    }
    let boards = state.kanban.list_boards(None).map_err(kanban_error)?;
    let mut reports = Vec::new();
    for board in boards {
        let collected = collect(state, &board.id, None)
            .await
            .unwrap_or_else(|error| json!({ "error": format!("{error:?}") }));
        let issued = advance(state, &board.id, role, Some(board.workspace_id.as_str()))
            .await
            .unwrap_or_else(|error| json!({ "error": format!("{error:?}") }));
        reports.push(json!({
            "board_id": board.id,
            "board": board.name,
            "collected": collected,
            "issued": issued,
        }));
    }
    Ok(json!({ "boards": reports, "role": role }))
}
