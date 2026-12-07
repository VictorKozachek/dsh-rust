//! Сообщения диалога: роли, части содержимого и сборка сообщений с tool-call'ами.

use serde::{Deserialize, Serialize};

use crate::tool::{ToolCall, ToolOutput};

/// Роль автора сообщения в диалоге с моделью.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Системная инструкция.
    System,
    /// Сообщение пользователя.
    User,
    /// Ответ модели.
    Assistant,
    /// Результат выполнения инструмента.
    Tool,
}

/// Часть содержимого сообщения.
///
/// В JSON кодируется как объект с полем-тегом `type` (`text`, `image`, `tool_result`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentPart {
    /// Текстовый фрагмент.
    Text {
        /// Текст фрагмента.
        text: String,
    },
    /// Изображение, переданное данными (base64), без обращения к файловой системе.
    Image {
        /// MIME-тип изображения, например `image/png`.
        media_type: String,
        /// Данные изображения в base64.
        data: String,
    },
    /// Результат вызова инструмента, вложенный прямо в сообщение.
    ToolResult {
        /// Идентификатор вызова инструмента, к которому относится результат.
        call_id: String,
        /// Результат вызова.
        output: ToolOutput,
    },
}

impl ContentPart {
    /// Создать текстовую часть.
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    /// Создать часть с изображением.
    pub fn image(media_type: impl Into<String>, data: impl Into<String>) -> Self {
        Self::Image {
            media_type: media_type.into(),
            data: data.into(),
        }
    }

    /// Создать часть с результатом вызова инструмента.
    pub fn tool_result(call_id: impl Into<String>, output: ToolOutput) -> Self {
        Self::ToolResult {
            call_id: call_id.into(),
            output,
        }
    }

    /// Текст части, если она текстовая.
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text { text } => Some(text),
            _ => None,
        }
    }
}

/// Сообщение в истории диалога — единица обмена с провайдером LLM.
///
/// Для ответа модели с вызовами инструментов заполняются `tool_calls`;
/// для сообщения с результатом инструмента — `tool_call_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    /// Автор сообщения.
    pub role: Role,
    /// Части содержимого; пустой вектор означает «содержимого нет».
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub content: Vec<ContentPart>,
    /// Вызовы инструментов, которые запросила модель (только для роли [`Role::Assistant`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    /// Идентификатор вызова инструмента, результат которого несёт сообщение.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// Необязательное имя участника (например, имя инструмента).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Message {
    /// Пустое сообщение указанной роли.
    pub fn new(role: Role) -> Self {
        Self {
            role,
            content: Vec::new(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            name: None,
        }
    }

    /// Системная инструкция.
    pub fn system(text: impl Into<String>) -> Self {
        Self::new(Role::System).with_text(text)
    }

    /// Сообщение пользователя.
    pub fn user(text: impl Into<String>) -> Self {
        Self::new(Role::User).with_text(text)
    }

    /// Ответ модели без вызовов инструментов.
    pub fn assistant(text: impl Into<String>) -> Self {
        Self::new(Role::Assistant).with_text(text)
    }

    /// Ответ модели, который запрашивает вызовы инструментов.
    pub fn assistant_tool_calls(calls: Vec<ToolCall>) -> Self {
        Self {
            tool_calls: calls,
            ..Self::new(Role::Assistant)
        }
    }

    /// Результат выполнения инструмента, адресованный конкретному вызову.
    pub fn tool_result(call_id: impl Into<String>, output: ToolOutput) -> Self {
        let call_id = call_id.into();
        Self {
            role: Role::Tool,
            content: vec![ContentPart::tool_result(call_id.clone(), output)],
            tool_calls: Vec::new(),
            tool_call_id: Some(call_id),
            name: None,
        }
    }

    /// Добавить часть содержимого (builder-стиль).
    pub fn with_part(mut self, part: ContentPart) -> Self {
        self.content.push(part);
        self
    }

    /// Добавить текстовую часть (builder-стиль).
    pub fn with_text(self, text: impl Into<String>) -> Self {
        self.with_part(ContentPart::text(text))
    }

    /// Задать имя участника (builder-стиль).
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Склеенный текст всех текстовых частей сообщения.
    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter_map(ContentPart::as_text)
            .collect::<Vec<_>>()
            .join("")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip<T>(value: &T, expected_tag: &str) -> T
    where
        T: Serialize + for<'de> Deserialize<'de> + PartialEq + std::fmt::Debug,
    {
        let json = serde_json::to_string_pretty(value).expect("сериализация");
        let restored: T = serde_json::from_str(&json).expect("десериализация");
        assert_eq!(&restored, value);
        assert_eq!(
            serde_json::to_value(value).expect("json")["type"],
            expected_tag
        );
        restored
    }

    #[test]
    fn role_system_and_user_round_trip() {
        for (role, tag) in [(Role::System, "system"), (Role::User, "user")] {
            let json = serde_json::to_value(role).expect("сериализация");
            assert_eq!(json, tag);
            let restored: Role = serde_json::from_value(json).expect("десериализация");
            assert_eq!(restored, role);
        }

        // Минимальное сообщение: все опциональные поля отсутствуют в JSON.
        for role in [Role::System, Role::User] {
            let msg = Message::new(role);
            let json = serde_json::to_value(&msg).expect("сериализация");
            assert_eq!(json, serde_json::json!({ "role": json["role"] }));
            let restored: Message = serde_json::from_value(json).expect("десериализация");
            assert_eq!(restored, msg);
        }
    }

    #[test]
    fn role_uses_snake_case() {
        assert_eq!(serde_json::to_value(Role::Assistant).unwrap(), "assistant");
        assert_eq!(
            serde_json::from_value::<Role>(serde_json::json!("tool")).unwrap(),
            Role::Tool
        );
    }

    #[test]
    fn content_part_variants_round_trip() {
        round_trip(&ContentPart::text("привет"), "text");
        round_trip(&ContentPart::image("image/png", "iVBORw0KGgo="), "image");
        round_trip(
            &ContentPart::tool_result("call_1", ToolOutput::error("нет файла")),
            "tool_result",
        );
    }

    #[test]
    fn message_with_tool_calls_round_trip() {
        let msg = Message::assistant_tool_calls(vec![
            ToolCall::new(
                "call_1",
                "read_file",
                serde_json::json!({ "path": "README.md" }),
            ),
            ToolCall::new(
                "call_2",
                "shell",
                serde_json::json!({ "cmd": "ls -la", "timeout_ms": 1000 }),
            ),
        ])
        .with_text("сейчас посмотрю");

        let json = serde_json::to_value(&msg).expect("сериализация");
        assert_eq!(json["role"], "assistant");
        assert_eq!(json["tool_calls"].as_array().map(Vec::len), Some(2));
        assert_eq!(json["tool_calls"][1]["arguments"]["cmd"], "ls -la");
        assert!(json.get("tool_call_id").is_none(), "None не сериализуется");

        let restored: Message = serde_json::from_value(json).expect("десериализация");
        assert_eq!(restored, msg);
        assert_eq!(restored.text(), "сейчас посмотрю");
    }

    #[test]
    fn tool_result_message_round_trip() {
        let msg = Message::tool_result("call_9", ToolOutput::text("содержимое файла"));
        let json = serde_json::to_value(&msg).expect("сериализация");
        assert_eq!(json["role"], "tool");
        assert_eq!(json["tool_call_id"], "call_9");
        assert_eq!(json["content"][0]["type"], "tool_result");
        assert_eq!(json["content"][0]["call_id"], "call_9");
        assert_eq!(json["content"][0]["output"]["is_error"], false);

        let restored: Message = serde_json::from_value(json).expect("десериализация");
        assert_eq!(restored, msg);
    }

    #[test]
    fn message_defaults_fill_missing_fields() {
        let msg: Message = serde_json::from_value(serde_json::json!({ "role": "user" }))
            .expect("десериализация только с role");
        assert!(msg.content.is_empty());
        assert!(msg.tool_calls.is_empty());
        assert!(msg.tool_call_id.is_none());
    }
}
