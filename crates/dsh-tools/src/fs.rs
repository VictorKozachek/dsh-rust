//! Встроенные инструменты работы с файлами воркспейса.
//!
//! Все инструменты подчиняются [`ToolPolicy`]: путь канонизируется, `..` и абсолютные пути
//! отклоняются, выход за корень (включая символические ссылки) запрещён. Вывод ограничен
//! `max_output_bytes` с явной пометкой об усечении.

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use dsh_core::{Tool, ToolContext, ToolError, ToolOutput, ToolSpec};
use serde_json::{Value, json};

use crate::policy::ToolPolicy;

/// Склеить описания общих полей пути для схем инструментов.
fn path_schema(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

/// Обрезать вывод до предела политики, оставив явную пометку.
fn truncate(policy: &ToolPolicy, mut text: String) -> String {
    let limit = policy.max_output_bytes();
    if text.len() <= limit {
        return text;
    }
    // Обрезаем по границе символа, чтобы не сломать UTF-8.
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push_str("\n… (вывод усечён)");
    text
}

/// Путь к файлу, разрешённый политикой.
fn resolve(policy: &ToolPolicy, path: &str) -> Result<PathBuf, ToolError> {
    policy.resolve_existing(path)
}

/// Инструмент чтения файла с нумерацией строк.
#[derive(Debug)]
pub struct ReadFile {
    policy: Arc<ToolPolicy>,
}

impl ReadFile {
    /// Создать инструмент поверх политики доступа.
    #[must_use]
    pub fn new(policy: Arc<ToolPolicy>) -> Self {
        Self { policy }
    }
}

#[async_trait]
impl Tool for ReadFile {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "read_file".to_owned(),
            description:
                "Прочитать текстовый файл воркспейса с нумерацией строк. Возвращает строки с номерами."
                    .to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": path_schema("Путь к файлу относительно корня воркспейса"),
                    "offset": { "type": "integer", "description": "Первая строка (с 1), по умолчанию 1" },
                    "limit": { "type": "integer", "description": "Сколько строк прочитать" }
                },
                "required": ["path"]
            }),
        }
    }

    async fn call(&self, args: Value, _cx: &ToolContext) -> Result<ToolOutput, ToolError> {
        let path = args
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| ToolError::InvalidArgs("нужен строковый параметр `path`".to_owned()))?;
        let offset = args
            .get("offset")
            .and_then(Value::as_u64)
            .unwrap_or(1)
            .max(1) as usize;
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .map(|v| v as usize);

        let resolved = resolve(&self.policy, path)?;
        let bytes = tokio::fs::read(&resolved).await.map_err(ToolError::Io)?;
        if bytes.contains(&0) {
            return Err(ToolError::Other(format!(
                "файл выглядит двоичным (содержит NUL): {path}"
            )));
        }
        let text = String::from_utf8(bytes)
            .map_err(|_| ToolError::Other(format!("файл не является UTF-8: {path}")))?;

        let mut output = String::new();
        let mut total = 0usize;
        for (index, line) in text.lines().enumerate() {
            let number = index + 1;
            if number < offset {
                continue;
            }
            if let Some(limit) = limit
                && total >= limit
            {
                break;
            }
            output.push_str(&format!("{number:>6}| {line}\n"));
            total += 1;
        }
        if output.is_empty() {
            output.push_str("(файл пуст или диапазон вне файла)\n");
        }

        Ok(ToolOutput {
            content: truncate(&self.policy, output),
            is_error: false,
        })
    }
}

/// Инструмент записи файла: атомарная замена, создание родительских каталогов.
#[derive(Debug)]
pub struct WriteFile {
    policy: Arc<ToolPolicy>,
}

impl WriteFile {
    /// Создать инструмент поверх политики доступа.
    #[must_use]
    pub fn new(policy: Arc<ToolPolicy>) -> Self {
        Self { policy }
    }
}

#[async_trait]
impl Tool for WriteFile {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "write_file".to_owned(),
            description: "Записать текстовый файл в воркспейсе. Родительские каталоги создаются."
                .to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": path_schema("Путь к файлу относительно корня воркспейса"),
                    "content": { "type": "string", "description": "Содержимое файла" }
                },
                "required": ["path", "content"]
            }),
        }
    }

    async fn call(&self, args: Value, _cx: &ToolContext) -> Result<ToolOutput, ToolError> {
        let path = args
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| ToolError::InvalidArgs("нужен строковый параметр `path`".to_owned()))?;
        let content = args.get("content").and_then(Value::as_str).ok_or_else(|| {
            ToolError::InvalidArgs("нужен строковый параметр `content`".to_owned())
        })?;

        let resolved = self
            .policy
            .resolve_for_write(path)
            .map_err(|error| match error {
                // Для записи отсутствие родителя не ошибка: каталоги создаются.
                ToolError::NotFound(_) => {
                    ToolError::Denied(format!("не удалось определить место для записи: {path}"))
                }
                other => other,
            })?;

        // Атомарная замена: пишем во временный файл рядом и переименовываем.
        let temp = resolved.with_extension(format!("tmp-{}", std::process::id()));
        tokio::fs::write(&temp, content.as_bytes())
            .await
            .map_err(ToolError::Io)?;
        tokio::fs::rename(&temp, &resolved)
            .await
            .map_err(ToolError::Io)?;

        let lines = content.lines().count();
        Ok(ToolOutput {
            content: format!(
                "записано {bytes} байт в {path} ({lines} строк)",
                bytes = content.len()
            ),
            is_error: false,
        })
    }
}

/// Инструмент просмотра каталога.
#[derive(Debug)]
pub struct ListDir {
    policy: Arc<ToolPolicy>,
}

impl ListDir {
    /// Создать инструмент поверх политики доступа.
    #[must_use]
    pub fn new(policy: Arc<ToolPolicy>) -> Self {
        Self { policy }
    }
}

#[async_trait]
impl Tool for ListDir {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "list_dir".to_owned(),
            description:
                "Показать содержимое каталога воркспейса: файлы с размерами, каталоги с «/» в конце."
                    .to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": path_schema("Каталог относительно корня воркспейса; по умолчанию корень")
                }
            }),
        }
    }

    async fn call(&self, args: Value, _cx: &ToolContext) -> Result<ToolOutput, ToolError> {
        let path = args.get("path").and_then(Value::as_str).unwrap_or(".");
        let resolved = resolve(&self.policy, path)?;

        let mut entries = Vec::new();
        let mut reader = tokio::fs::read_dir(&resolved)
            .await
            .map_err(ToolError::Io)?;
        while let Some(entry) = reader.next_entry().await.map_err(ToolError::Io)? {
            let metadata = entry.metadata().await.map_err(ToolError::Io)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if metadata.is_dir() {
                entries.push(format!("{name}/"));
            } else {
                entries.push(format!("{name}\t{}", metadata.len()));
            }
        }
        entries.sort();

        let output = if entries.is_empty() {
            "(каталог пуст)".to_owned()
        } else {
            entries.join("\n")
        };
        Ok(ToolOutput {
            content: truncate(&self.policy, output),
            is_error: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::CancellationToken;

    fn context() -> ToolContext {
        ToolContext::new("call-1", PathBuf::from("."))
    }

    fn policy(dir: &std::path::Path) -> Arc<ToolPolicy> {
        Arc::new(ToolPolicy::new(dir).expect("политика"))
    }

    #[tokio::test]
    async fn read_file_numbers_lines() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("a.txt"), "первая\nвторая\n").expect("файл");
        let tool = ReadFile::new(policy(dir.path()));

        let output = tool
            .call(json!({"path": "a.txt"}), &context())
            .await
            .expect("чтение");

        assert!(
            output.content.contains("     1| первая"),
            "{}",
            output.content
        );
        assert!(
            output.content.contains("     2| вторая"),
            "{}",
            output.content
        );
        assert!(!output.is_error);
    }

    #[tokio::test]
    async fn read_file_respects_offset_and_limit() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("a.txt"), "1\n2\n3\n4\n5\n").expect("файл");
        let tool = ReadFile::new(policy(dir.path()));

        let output = tool
            .call(
                json!({"path": "a.txt", "offset": 2, "limit": 2}),
                &context(),
            )
            .await
            .expect("чтение");

        assert!(output.content.contains("     2| 2"));
        assert!(output.content.contains("     3| 3"));
        assert!(!output.content.contains("     1| 1"));
        assert!(!output.content.contains("     4| 4"));
    }

    #[tokio::test]
    async fn read_file_rejects_binary() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("bin.dat"), [0u8, 1, 2]).expect("файл");
        let tool = ReadFile::new(policy(dir.path()));

        let error = tool
            .call(json!({"path": "bin.dat"}), &context())
            .await
            .expect_err("двоичный файл");
        assert!(matches!(error, ToolError::Other(_)));
    }

    #[tokio::test]
    async fn read_file_denies_escape() {
        let dir = tempfile::tempdir().expect("tempdir");
        let tool = ReadFile::new(policy(dir.path()));
        let error = tool
            .call(json!({"path": "../etc/passwd"}), &context())
            .await
            .expect_err("выход запрещён");
        assert!(matches!(error, ToolError::Denied(_)));
    }

    #[tokio::test]
    async fn write_file_creates_dirs_and_content() {
        let dir = tempfile::tempdir().expect("tempdir");
        let tool = WriteFile::new(policy(dir.path()));

        let output = tool
            .call(
                json!({"path": "nested/a.txt", "content": "привет\n"}),
                &context(),
            )
            .await
            .expect("запись");

        assert!(output.content.contains("записано"));
        let text = std::fs::read_to_string(dir.path().join("nested/a.txt")).expect("файл");
        assert_eq!(text, "привет\n");
    }

    #[tokio::test]
    async fn write_file_respects_read_only_policy() {
        let dir = tempfile::tempdir().expect("tempdir");
        let read_only =
            Arc::new(ToolPolicy::with_options(dir.path(), false, 1024).expect("политика"));
        let tool = WriteFile::new(read_only);

        let error = tool
            .call(json!({"path": "a.txt", "content": "x"}), &context())
            .await
            .expect_err("запись запрещена");
        assert!(matches!(error, ToolError::Denied(_)));
    }

    #[tokio::test]
    async fn list_dir_marks_directories() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join("sub")).expect("каталог");
        std::fs::write(dir.path().join("a.txt"), "12345").expect("файл");
        let tool = ListDir::new(policy(dir.path()));

        let output = tool.call(json!({}), &context()).await.expect("список");

        assert!(output.content.contains("sub/"), "{}", output.content);
        assert!(output.content.contains("a.txt\t5"), "{}", output.content);
    }

    #[tokio::test]
    async fn output_is_truncated_with_marker() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("big.txt"), "x".repeat(4096)).expect("файл");
        let limited = Arc::new(ToolPolicy::with_options(dir.path(), true, 100).expect("политика"));
        let tool = ReadFile::new(limited);

        let output = tool
            .call(json!({"path": "big.txt"}), &context())
            .await
            .expect("чтение");

        assert!(output.content.ends_with("(вывод усечён)"));
        assert!(output.content.len() < 4096);
    }

    #[tokio::test]
    async fn invalid_args_are_reported() {
        let dir = tempfile::tempdir().expect("tempdir");
        let tool = ReadFile::new(policy(dir.path()));
        let error = tool
            .call(json!({}), &context())
            .await
            .expect_err("нет path");
        assert!(matches!(error, ToolError::InvalidArgs(_)));
    }

    #[test]
    fn tool_context_exposes_cancellation() {
        let cx = ToolContext::new("call-2", PathBuf::from("."));
        assert_eq!(cx.call_id, "call-2");
        assert!(!cx.is_cancelled());
        let _ = CancellationToken::new();
    }
}
