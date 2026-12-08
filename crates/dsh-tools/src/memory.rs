//! Инструменты памяти: запись черновика и поиск (ADR-0003 §5).
//!
//! Инструменты — тонкие адаптеры над [`dsh_memory::MemoryStore`]: модель не ходит в SQLite напрямую.
//! Запись всегда создаётся черновиком (`draft`) с ограничением уверенности; верификация — отдельный
//! шаг человека или ревьюера, а не действие модели.

use std::sync::Arc;

use async_trait::async_trait;
use dsh_core::{Tool, ToolContext, ToolError, ToolOutput, ToolSpec};
use dsh_memory::{
    EntryClass, EntryKind, EntrySource, MemoryError, MemoryStore, NewEntry, SearchQuery,
};
use serde_json::{Value, json};

/// Инструмент записи в память.
pub struct MemoryWrite {
    store: Arc<MemoryStore>,
    namespace: String,
    author: String,
}

impl MemoryWrite {
    /// Инструмент, пишущий в указанное пространство имён.
    #[must_use]
    pub fn new(store: Arc<MemoryStore>, namespace: impl Into<String>) -> Self {
        Self {
            store,
            namespace: namespace.into(),
            author: "model".to_owned(),
        }
    }
}

#[async_trait]
impl Tool for MemoryWrite {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "memory_write".to_owned(),
            description: "Записать факт, решение или замечание в память проекта. Запись создаётся \
                          черновиком и требует источника; подтверждение — не твоя роль."
                .to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "kind": {
                        "type": "string",
                        "enum": ["doc", "decision", "fact", "answer", "code_note"],
                        "description": "Вид записи"
                    },
                    "title": { "type": "string", "description": "Короткий заголовок" },
                    "text": { "type": "string", "description": "Содержание записи" },
                    "confidence": {
                        "type": "number",
                        "description": "Уверенность 0..0.6 (модель не может заявлять больше)"
                    },
                    "sources": {
                        "type": "array",
                        "description": "Источники: файлы и ссылки, на которых основан факт",
                        "items": {
                            "type": "object",
                            "properties": {
                                "path": { "type": "string" },
                                "reference": { "type": "string" }
                            },
                            "required": ["path"]
                        }
                    }
                },
                "required": ["kind", "title", "text", "sources"]
            }),
        }
    }

    async fn call(&self, args: Value, _cx: &ToolContext) -> Result<ToolOutput, ToolError> {
        let kind = args
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| ToolError::InvalidArgs("нужен параметр `kind`".to_owned()))?;
        let kind = parse_kind(kind)?;
        let title = args
            .get("title")
            .and_then(Value::as_str)
            .ok_or_else(|| ToolError::InvalidArgs("нужен параметр `title`".to_owned()))?;
        let text = args
            .get("text")
            .and_then(Value::as_str)
            .ok_or_else(|| ToolError::InvalidArgs("нужен параметр `text`".to_owned()))?;
        let confidence = args
            .get("confidence")
            .and_then(Value::as_f64)
            .unwrap_or(0.4) as f32;
        if !(0.0..=0.6).contains(&confidence) {
            return Err(ToolError::InvalidArgs(
                "уверенность модели должна быть в диапазоне 0..0.6".to_owned(),
            ));
        }
        let sources = args
            .get("sources")
            .and_then(Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(|value| {
                        value
                            .get("path")
                            .and_then(Value::as_str)
                            .map(|path| EntrySource {
                                path: path.to_owned(),
                                reference: value
                                    .get("reference")
                                    .and_then(Value::as_str)
                                    .map(str::to_owned),
                            })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        let entry = NewEntry {
            namespace: self.namespace.clone(),
            kind,
            title: title.to_owned(),
            text: text.to_owned(),
            class: class_for(kind),
            author: self.author.clone(),
            confidence,
            sources,
        };
        let store = self.store.clone();
        let (stored, created) = tokio::task::spawn_blocking(move || store.write(entry))
            .await
            .map_err(|error| ToolError::Other(format!("запись памяти упала: {error}")))?
            .map_err(memory_tool_error)?;

        let status = if created {
            "создан"
        } else {
            "обновлён"
        };
        Ok(ToolOutput {
            content: format!(
                "запись {status}: id={} status={:?} (черновик, требует верификации)",
                stored.id, stored.status
            ),
            is_error: false,
        })
    }
}

/// Инструмент поиска по памяти.
pub struct MemorySearch {
    store: Arc<MemoryStore>,
    namespaces: Vec<String>,
}

impl MemorySearch {
    /// Инструмент, ищущий в указанных пространствах имён.
    #[must_use]
    pub fn new(store: Arc<MemoryStore>, namespaces: Vec<String>) -> Self {
        Self { store, namespaces }
    }
}

#[async_trait]
impl Tool for MemorySearch {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "memory_search".to_owned(),
            description:
                "Найти записи в памяти проекта по запросу. По умолчанию возвращает только \
                          подтверждённые записи; черновики — с include_drafts."
                    .to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Поисковый запрос" },
                    "limit": { "type": "integer", "description": "Сколько записей вернуть (по умолчанию 5)" },
                    "include_drafts": { "type": "boolean", "description": "Включать непроверенные черновики" }
                },
                "required": ["query"]
            }),
        }
    }

    async fn call(&self, args: Value, _cx: &ToolContext) -> Result<ToolOutput, ToolError> {
        let query = args
            .get("query")
            .and_then(Value::as_str)
            .ok_or_else(|| ToolError::InvalidArgs("нужен параметр `query`".to_owned()))?;
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .map(|value| value as usize)
            .unwrap_or(5);
        let include_drafts = args
            .get("include_drafts")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let search = SearchQuery {
            query: query.to_owned(),
            namespaces: self.namespaces.clone(),
            kinds: Vec::new(),
            limit,
            include_drafts,
        };
        let store = self.store.clone();
        let hits = tokio::task::spawn_blocking(move || store.search(&search))
            .await
            .map_err(|error| ToolError::Other(format!("поиск памяти упал: {error}")))?
            .map_err(memory_tool_error)?;

        if hits.is_empty() {
            return Ok(ToolOutput {
                content: "в памяти ничего не найдено".to_owned(),
                is_error: false,
            });
        }
        let mut output = String::new();
        for (index, hit) in hits.iter().enumerate() {
            output.push_str(&format!(
                "{}. [{}] {} — {}\n",
                index + 1,
                hit.entry.kind.as_str(),
                hit.entry.title,
                hit.snippet.replace('\n', " ")
            ));
        }
        Ok(ToolOutput {
            content: output,
            is_error: false,
        })
    }
}

/// Разобрать вид записи из аргумента.
fn parse_kind(value: &str) -> Result<EntryKind, ToolError> {
    match value {
        "doc" => Ok(EntryKind::Doc),
        "decision" => Ok(EntryKind::Decision),
        "fact" => Ok(EntryKind::Fact),
        "answer" => Ok(EntryKind::Answer),
        "code_note" => Ok(EntryKind::CodeNote),
        other => Err(ToolError::InvalidArgs(format!(
            "неизвестный вид записи: {other}"
        ))),
    }
}

/// Класс записи по её виду.
fn class_for(kind: EntryKind) -> EntryClass {
    match kind {
        EntryKind::Decision => EntryClass::Decisions,
        EntryKind::Fact => EntryClass::Facts,
        _ => EntryClass::Cards,
    }
}

/// Ошибка памяти → ошибка инструмента.
fn memory_tool_error(error: MemoryError) -> ToolError {
    match error {
        MemoryError::Invalid(detail) => ToolError::InvalidArgs(detail),
        MemoryError::NotFound(detail) => ToolError::NotFound(detail),
        other => ToolError::Other(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::ToolContext;
    use std::path::PathBuf;

    fn context() -> ToolContext {
        ToolContext::new("call-1", PathBuf::from("."))
    }

    #[tokio::test]
    async fn write_creates_draft_and_search_finds_it_with_drafts() {
        let store = Arc::new(MemoryStore::open_in_memory().expect("база"));
        let writer = MemoryWrite::new(store.clone(), "ws-1");
        let search = MemorySearch::new(store, vec!["ws-1".to_owned()]);

        let output = writer
            .call(
                json!({
                    "kind": "fact",
                    "title": "Порт демона",
                    "text": "Демон слушает 7822",
                    "confidence": 0.4,
                    "sources": [{ "path": "docs/architecture.md" }]
                }),
                &context(),
            )
            .await
            .expect("запись");
        assert!(output.content.contains("черновик"), "{}", output.content);

        // Без черновиков пусто.
        let hidden = search
            .call(json!({ "query": "демон" }), &context())
            .await
            .expect("поиск");
        assert!(hidden.content.contains("ничего не найдено"));

        let found = search
            .call(
                json!({ "query": "демон", "include_drafts": true }),
                &context(),
            )
            .await
            .expect("поиск");
        assert!(found.content.contains("Порт демона"), "{}", found.content);
    }

    #[tokio::test]
    async fn write_rejects_too_high_confidence_and_bad_kind() {
        let store = Arc::new(MemoryStore::open_in_memory().expect("база"));
        let writer = MemoryWrite::new(store, "ws-1");

        let error = writer
            .call(
                json!({
                    "kind": "fact", "title": "x", "text": "y",
                    "confidence": 0.9, "sources": [{ "path": "a" }]
                }),
                &context(),
            )
            .await
            .expect_err("слишком уверенно");
        assert!(matches!(error, ToolError::InvalidArgs(_)));

        let error = writer
            .call(
                json!({ "kind": "rumor", "title": "x", "text": "y", "sources": [{ "path": "a" }] }),
                &context(),
            )
            .await
            .expect_err("неизвестный вид");
        assert!(matches!(error, ToolError::InvalidArgs(_)));
    }
}
