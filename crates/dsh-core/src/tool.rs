//! Инструменты: описание (JSON Schema), вызов и результат, трейт [`Tool`].

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::CoreError;

/// Запрос модели на вызов инструмента.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    /// Идентификатор вызова, присвоенный провайдером; связывает вызов и результат.
    pub id: String,
    /// Имя инструмента, совпадающее с [`ToolSpec::name`].
    pub name: String,
    /// Аргументы вызова в виде JSON-значения (провайдер присылает их строкой, ядро парсит).
    pub arguments: serde_json::Value,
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
    /// Возвращает [`CoreError`], если аргументы некорректны или выполнение не удалось.
    async fn call(&self, args: serde_json::Value) -> Result<ToolOutput, CoreError>;
}
