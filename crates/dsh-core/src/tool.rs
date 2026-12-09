//! Инструменты: описание (JSON Schema), вызов, контекст вызова и результат, трейт [`Tool`].
//!
//! Инструмент ничего не знает про сессию: всё, что ему нужно для работы (рабочий каталог,
//! идентификатор вызова, токен отмены), приходит в [`ToolContext`] (ADR-0001, п. 4–5).
//! Ошибки инструмента типизированы отдельно — [`ToolError`].

use std::path::PathBuf;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio_util::sync::CancellationToken;

/// Запрос модели на вызов инструмента.
///
/// `arguments` — результат разбора `raw_arguments`. Сырая строка хранится всегда: при сборке
/// аргументов из стрима (`ToolCallDelta`) она может оказаться невалидным JSON, и оригинал
/// терять нельзя — иначе нечего показать пользователю и нечего записать в журнал.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    /// Идентификатор вызова, присвоенный провайдером; связывает вызов и результат.
    pub id: String,
    /// Имя инструмента, совпадающее с [`ToolSpec::name`].
    pub name: String,
    /// Разобранные аргументы вызова; `Value::Null`, если разобрать не удалось.
    pub arguments: serde_json::Value,
    /// Сырая JSON-строка аргументов из стрима, как пришла от провайдера.
    #[serde(default)]
    pub raw_arguments: String,
}

impl ToolCall {
    /// Собрать вызов с разобранными аргументами; `raw_arguments` заполняется
    /// **ре-сериализацией** `arguments`.
    ///
    /// Внимание: порядок ключей и пробелы при этом нормализуются, поэтому побайтовое
    /// совпадение с тем, что прислал провайдер, гарантируют только [`ToolCall::from_raw`] и
    /// [`ToolCall::with_raw_arguments`]. Провайдер (K-003) обязан собирать вызов через
    /// `from_raw`, если сырая строка должна сохраниться как есть.
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        arguments: serde_json::Value,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            raw_arguments: arguments.to_string(),
            arguments,
        }
    }

    /// Собрать вызов из сырой JSON-строки, разобрав её.
    ///
    /// # Errors
    ///
    /// Возвращает [`serde_json::Error`], если строка не является валидным JSON. Оригинал при
    /// этом доступен вызывающему: он может сохранить строку в [`ToolCall::raw_arguments`]
    /// через [`ToolCall::with_raw_arguments`] и продолжить работу с `Value::Null`.
    pub fn from_raw(
        id: impl Into<String>,
        name: impl Into<String>,
        raw_arguments: impl Into<String>,
    ) -> Result<Self, serde_json::Error> {
        let raw_arguments = raw_arguments.into();
        let arguments = serde_json::from_str(&raw_arguments)?;
        Ok(Self {
            id: id.into(),
            name: name.into(),
            arguments,
            raw_arguments,
        })
    }

    /// Вызов с сохранённой сырой строкой аргументов (builder-стиль).
    pub fn with_raw_arguments(mut self, raw_arguments: impl Into<String>) -> Self {
        self.raw_arguments = raw_arguments.into();
        self
    }
}

/// Описание инструмента, которое видит модель.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSpec {
    /// Уникальное имя инструмента.
    pub name: String,
    /// Человекочитаемое описание: когда и зачем вызывать инструмент.
    pub description: String,
    /// JSON Schema аргументов инструмента.
    pub parameters: serde_json::Value,
}

impl ToolSpec {
    /// Описание с пустой схемой объекта без полей.
    pub fn new(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            parameters: serde_json::json!({ "type": "object", "properties": {} }),
        }
    }

    /// Задать JSON Schema аргументов (builder-стиль).
    pub fn with_parameters(mut self, parameters: serde_json::Value) -> Self {
        self.parameters = parameters;
        self
    }
}

/// Результат выполнения инструмента.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolOutput {
    /// Текстовое содержимое результата (то, что увидит модель).
    pub content: String,
    /// Признак ошибки: результат нужно трактовать как неуспех инструмента.
    #[serde(default)]
    pub is_error: bool,
}

impl ToolOutput {
    /// Успешный результат.
    pub fn text(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: false,
        }
    }

    /// Результат-ошибка.
    pub fn error(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: true,
        }
    }
}

/// Контекст одного вызова инструмента.
///
/// Передаётся в [`Tool::call`]; ядро собирает его из шага агента, а политика инструментов
/// может дополнить (см. `docs/adr/0001-architecture.md`, п. 4–5).
#[derive(Debug, Clone)]
pub struct ToolContext {
    /// Идентификатор вызова — тот же, что в [`ToolCall::id`].
    pub call_id: String,
    /// Рабочий каталог, относительно которого инструмент резолвит пути.
    pub cwd: PathBuf,
    /// Токен отмены: инструмент обязан прерваться, когда он взведён.
    pub cancel: CancellationToken,
}

impl ToolContext {
    /// Контекст вызова со свежим токеном отмены.
    pub fn new(call_id: impl Into<String>, cwd: impl Into<PathBuf>) -> Self {
        Self {
            call_id: call_id.into(),
            cwd: cwd.into(),
            cancel: CancellationToken::new(),
        }
    }

    /// Заменить токен отмены (builder-стиль) — чтобы связать вызов с отменой шага.
    pub fn with_cancel(mut self, cancel: CancellationToken) -> Self {
        self.cancel = cancel;
        self
    }

    /// Взведён ли токен отмены.
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }
}

/// Ошибка выполнения инструмента.
///
/// Отдельный тип, а не [`crate::CoreError`]: инструменты не должны знать про домен цикла.
/// На границе цикла ошибка оборачивается в [`crate::CoreError::Tool`].
#[derive(Debug, Error)]
pub enum ToolError {
    /// Ресурс не найден (файл, каталог, запись).
    #[error("не найдено: {0}")]
    NotFound(String),

    /// Доступ запрещён политикой инструментов (выход за workspace и т. п.).
    #[error("доступ запрещён: {0}")]
    Denied(String),

    /// Аргументы не соответствуют схеме инструмента.
    #[error("некорректные аргументы: {0}")]
    InvalidArgs(String),

    /// Ошибка ввода-вывода; исходный [`std::io::Error`] сохранён (доступен через
    /// [`std::error::Error::source`], вид — через [`ToolError::io_kind`]).
    #[error("ошибка ввода-вывода: {0}")]
    Io(#[from] std::io::Error),

    /// Инструмент превысил свой дедлайн.
    #[error("таймаут инструмента: {0}")]
    Timeout(String),

    /// Вызов отменён через [`ToolContext::cancel`].
    #[error("вызов отменён: {0}")]
    Cancelled(String),

    /// Прочая ошибка инструмента.
    #[error("ошибка инструмента: {0}")]
    Other(String),
}

impl ToolError {
    /// Вид I/O-ошибки, если ошибка пришла из [`std::io`].
    pub fn io_kind(&self) -> Option<std::io::ErrorKind> {
        match self {
            Self::Io(err) => Some(err.kind()),
            _ => None,
        }
    }
}

/// Приёмник делегирования: действие уходит дежурной роли (ADR-0011 §3).
///
/// Агент не знает ни про каналы, ни про сессии — он только просит передать действие, а транспорт
/// (демон) решает, кому и как. Без реализации этого приёмника `delegate` не срабатывает.
#[async_trait::async_trait]
pub trait DelegateSink: Send + Sync {
    /// Передать действие роли `to_role`.
    ///
    /// Возвращает идентификатор наряда (сообщения) для отчёта в результате инструмента.
    ///
    /// # Errors
    ///
    /// [`ToolError`], если передать не удалось (нет живой сессии роли, ошибка канала).
    async fn delegate(
        &self,
        to_role: &str,
        tool: &str,
        arguments: &serde_json::Value,
    ) -> Result<String, ToolError>;
}

/// Инструмент, доступный агенту.
///
/// Трейт object-safe: ядро хранит `Vec<Box<dyn Tool>>` и не знает о конкретных реализациях.
#[async_trait]
pub trait Tool: Send + Sync {
    /// Описание инструмента для модели.
    fn spec(&self) -> ToolSpec;

    /// Выполнить инструмент с аргументами в виде JSON.
    ///
    /// # Errors
    ///
    /// Возвращает [`ToolError`]: аргументы некорректны, доступ запрещён, вызов отменён,
    /// истёк дедлайн или выполнение не удалось.
    async fn call(
        &self,
        args: serde_json::Value,
        cx: &ToolContext,
    ) -> Result<ToolOutput, ToolError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_call_new_fills_raw_arguments() {
        let call = ToolCall::new(
            "call_1",
            "read_file",
            serde_json::json!({ "path": "README.md" }),
        );
        assert_eq!(call.raw_arguments, r#"{"path":"README.md"}"#);
        assert_eq!(call.arguments["path"], "README.md");
        assert_eq!(call.id, "call_1");
        assert_eq!(call.name, "read_file");
    }

    #[test]
    fn tool_call_from_raw_keeps_original_string() {
        // Сырая строка сохраняется как есть, включая пробелы и порядок ключей.
        let raw = r#"{ "path" : "README.md" }"#;
        let call = ToolCall::from_raw("call_1", "read_file", raw).expect("валидный JSON");
        assert_eq!(call.raw_arguments, raw);
        assert_eq!(call.arguments["path"], "README.md");
    }

    #[test]
    fn tool_call_from_raw_reports_invalid_json() {
        let err = ToolCall::from_raw("call_1", "read_file", r#"{"path": "#)
            .expect_err("незакрытый JSON не парсится");
        assert!(err.is_eof(), "ожидали ошибку разбора JSON: {err}");
    }

    #[test]
    fn tool_call_with_invalid_raw_arguments_round_trip() {
        // Стрим может оборваться на середине аргументов: arguments = Null, original — в raw.
        let broken = r#"{"path":"READ"#;
        let call = ToolCall {
            id: "call_1".into(),
            name: "read_file".into(),
            arguments: serde_json::Value::Null,
            raw_arguments: broken.into(),
        };

        let json = serde_json::to_value(&call).expect("сериализация");
        assert_eq!(json["arguments"], serde_json::Value::Null);
        assert_eq!(json["raw_arguments"], broken);

        let restored: ToolCall = serde_json::from_value(json).expect("десериализация");
        assert_eq!(restored, call);
        assert_eq!(
            restored.raw_arguments, broken,
            "невалидная сырая строка сохраняется побайтно"
        );
    }

    #[test]
    fn tool_call_with_raw_arguments_builder() {
        let call = ToolCall::new("call_1", "shell", serde_json::json!({}))
            .with_raw_arguments(r#"{"cmd": "ls"}"#);
        assert_eq!(call.raw_arguments, r#"{"cmd": "ls"}"#);
    }

    #[test]
    fn tool_call_raw_arguments_defaults_to_empty() {
        // Журналы/сообщения без raw_arguments читаются без падения.
        let call: ToolCall = serde_json::from_value(serde_json::json!({
            "id": "call_1",
            "name": "read_file",
            "arguments": { "path": "README.md" }
        }))
        .expect("десериализация без raw_arguments");
        assert!(call.raw_arguments.is_empty());
    }

    #[test]
    fn tool_spec_round_trip() {
        let spec = ToolSpec::new("shell", "запускает команду")
            .with_parameters(serde_json::json!({ "type": "object" }));
        let restored: ToolSpec =
            serde_json::from_str(&serde_json::to_string(&spec).expect("сериализация"))
                .expect("десериализация");
        assert_eq!(restored, spec);
    }

    #[test]
    fn tool_context_links_call_and_cancellation() {
        let cancel = CancellationToken::new();
        let cx = ToolContext::new("call_9", "/workspace").with_cancel(cancel.clone());
        assert_eq!(cx.call_id, "call_9");
        assert_eq!(cx.cwd, PathBuf::from("/workspace"));
        assert!(!cx.is_cancelled());

        cancel.cancel();
        assert!(cx.is_cancelled(), "отмена шага видна инструменту");
    }

    #[test]
    fn tool_error_from_io_preserves_kind_and_source() {
        let io: ToolError = std::io::Error::new(std::io::ErrorKind::NotFound, "нет файла").into();
        assert_eq!(io.io_kind(), Some(std::io::ErrorKind::NotFound));
        let source = std::error::Error::source(&io).expect("source сохранён");
        assert_eq!(source.to_string(), "нет файла");
        assert_eq!(io.to_string(), "ошибка ввода-вывода: нет файла");
        assert_eq!(ToolError::Other("x".into()).io_kind(), None);
    }

    #[test]
    fn tool_error_converts_into_core_error_through_question_mark() {
        fn run() -> Result<(), crate::CoreError> {
            Err(ToolError::Io(std::io::Error::from(
                std::io::ErrorKind::PermissionDenied,
            )))?
        }
        let err = run().expect_err("Io(sub) должен подняться в CoreError");
        match err {
            crate::CoreError::Tool(ToolError::Io(io)) => {
                assert_eq!(io.kind(), std::io::ErrorKind::PermissionDenied);
            }
            other => panic!("ожидали CoreError::Tool(Io), получили {other}"),
        }
    }

    #[test]
    fn tool_error_display_covers_variants() {
        assert_eq!(
            ToolError::NotFound("a.txt".into()).to_string(),
            "не найдено: a.txt"
        );
        assert_eq!(
            ToolError::Denied("выход за workspace".into()).to_string(),
            "доступ запрещён: выход за workspace"
        );
        assert_eq!(
            ToolError::InvalidArgs("нет поля path".into()).to_string(),
            "некорректные аргументы: нет поля path"
        );
        assert_eq!(
            ToolError::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "EACCES"
            ))
            .to_string(),
            "ошибка ввода-вывода: EACCES"
        );
        assert_eq!(
            ToolError::Timeout("30s".into()).to_string(),
            "таймаут инструмента: 30s"
        );
        assert_eq!(
            ToolError::Cancelled("Ctrl-C".into()).to_string(),
            "вызов отменён: Ctrl-C"
        );
        assert_eq!(
            ToolError::Other("что-то".into()).to_string(),
            "ошибка инструмента: что-то"
        );
    }
}
