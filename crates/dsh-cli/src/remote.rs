//! Работа через демон: `--remote <URL>`.
//!
//! CLI становится обычным клиентом протокола: создаёт сессию, отправляет сообщение и читает
//! поток событий. Тот же код позже используют веб и десктоп.

use anyhow::{Context, Result};
use dsh_client::{Client, ClientError, StreamEvent};
use dsh_core::SessionEvent;
use futures_util::StreamExt;

/// Сколько раз повторять отправку, если сессия занята.
const BUSY_RETRIES: u32 = 30;

/// Выполнить ход через демон: новая сессия или продолжение существующей.
pub async fn run_turn(
    base: &str,
    token: &str,
    session: Option<&str>,
    prompt: &str,
    verbose: bool,
) -> Result<()> {
    let client = Client::new(base, token).context("не удалось создать клиент")?;

    let id = match session {
        Some(id) => id.to_owned(),
        None => {
            client
                .create_session(None)
                .await
                .context("не удалось создать сессию")?
                .id
        }
    };
    let before = client
        .session(&id)
        .await
        .context("не удалось получить сессию")?;

    let mut attempt = 0;
    loop {
        match client.post_message(&id, prompt).await {
            Ok(accepted) => {
                if verbose {
                    eprintln!("dsh: ход {} принят", accepted.turn_id);
                }
                break;
            }
            Err(ClientError::Busy { retry_after_ms }) if attempt < BUSY_RETRIES => {
                attempt += 1;
                tokio::time::sleep(std::time::Duration::from_millis(retry_after_ms)).await;
            }
            Err(error) => return Err(error).context("не удалось отправить сообщение"),
        }
    }

    let mut stream = Box::pin(client.event_stream(&id, before.last_seq));
    let mut streamed = false;
    while let Some(item) = stream.next().await {
        let event = item.context("ошибка потока событий")?;
        let envelope = match event {
            StreamEvent::TextDelta(delta) => {
                streamed = true;
                print!("{delta}");
                use std::io::Write;
                let _ = std::io::stdout().flush();
                continue;
            }
            StreamEvent::ReasoningDelta(_) => continue,
            StreamEvent::Journal(envelope) => envelope,
        };
        match &envelope.event {
            SessionEvent::AssistantMessage { message, .. } => {
                let text = message.text();
                // Если дельты уже напечатаны, не дублируем финальный текст (ADR-0002 §4).
                if !streamed && !text.is_empty() {
                    print!("{text}");
                }
                println!();
                streamed = false;
            }
            SessionEvent::ToolResult {
                call_id, output, ..
            } => {
                if verbose {
                    let status = if output.is_error {
                        "ошибка"
                    } else {
                        "готово"
                    };
                    eprintln!("← {call_id}: {status}");
                }
            }
            SessionEvent::TurnFinished { .. } => break,
            SessionEvent::Error { message, .. } => {
                eprintln!("dsh: ошибка хода: {message}");
            }
            _ => {}
        }
    }

    eprintln!("dsh: сессия {id}");
    Ok(())
}

/// Показать сессии демона.
pub async fn list_sessions(base: &str, token: &str, json: bool) -> Result<()> {
    let client = Client::new(base, token).context("не удалось создать клиент")?;
    let list = client
        .list_sessions(&dsh_client::ListQuery::default())
        .await
        .context("не удалось получить список сессий")?;

    if json {
        let rows: Vec<serde_json::Value> = list
            .sessions
            .iter()
            .map(|session| {
                serde_json::json!({
                    "id": session.id,
                    "model": session.model,
                    "lifecycle": session.lifecycle,
                    "activity": session.activity,
                    "last_seq": session.last_seq,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }

    if list.sessions.is_empty() {
        println!("сессий нет");
        return Ok(());
    }
    println!(
        "{:<28} {:<10} {:<10} {:>10}",
        "сессия", "цикл", "активность", "событий"
    );
    for session in list.sessions {
        println!(
            "{:<28} {:<10} {:<10} {:>10}",
            session.id, session.lifecycle, session.activity, session.last_seq
        );
    }
    Ok(())
}
