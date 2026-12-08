//! Реестр инструментов: регистрация по имени и выдача схем для модели.

use std::collections::BTreeMap;
use std::sync::Arc;

use dsh_core::{Tool, ToolContext, ToolError, ToolOutput, ToolSpec};
use serde_json::Value;

/// Набор доступных инструментов, адресуемых по имени.
#[derive(Default)]
pub struct ToolRegistry {
    tools: BTreeMap<String, Arc<dyn Tool>>,
}

impl std::fmt::Debug for ToolRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolRegistry")
            .field("tools", &self.tools.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl ToolRegistry {
    /// Создать пустой реестр.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Зарегистрировать инструмент. Повторная регистрация с тем же именем заменяет инструмент.
    pub fn register(&mut self, tool: Arc<dyn Tool>) {
        let name = tool.spec().name;
        self.tools.insert(name, tool);
    }

    /// Получить инструмент по имени.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.tools.get(name).cloned()
    }

    /// Имена зарегистрированных инструментов в алфавитном порядке.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        self.tools.keys().cloned().collect()
    }

    /// Схемы инструментов для запроса к модели (в алфавитном порядке).
    #[must_use]
    pub fn specs(&self) -> Vec<ToolSpec> {
        self.tools.values().map(|tool| tool.spec()).collect()
    }

    /// Вызвать инструмент по имени.
    ///
    /// # Errors
    ///
    /// [`ToolError::NotFound`], если инструмент не зарегистрирован; иначе ошибка инструмента.
    pub async fn call(
        &self,
        name: &str,
        args: Value,
        cx: &ToolContext,
    ) -> Result<ToolOutput, ToolError> {
        let tool = self
            .get(name)
            .ok_or_else(|| ToolError::NotFound(format!("неизвестный инструмент: {name}")))?;
        tool.call(args, cx).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::{ListDir, ReadFile};
    use crate::policy::ToolPolicy;
    use std::path::PathBuf;

    fn registry(dir: &std::path::Path) -> ToolRegistry {
        let policy = Arc::new(ToolPolicy::new(dir).expect("политика"));
        let mut registry = ToolRegistry::new();
        registry.register(Arc::new(ReadFile::new(policy.clone())));
        registry.register(Arc::new(ListDir::new(policy)));
        registry
    }

    #[test]
    fn registers_and_lists_specs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let registry = registry(dir.path());
        assert_eq!(registry.names(), vec!["list_dir", "read_file"]);
        let specs = registry.specs();
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].name, "list_dir");
        assert!(specs[0].parameters["properties"].is_object());
    }

    #[tokio::test]
    async fn calls_tool_by_name() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("a.txt"), "hi\n").expect("файл");
        let registry = registry(dir.path());
        let cx = ToolContext::new("call-1", PathBuf::from("."));

        let output = registry
            .call("read_file", serde_json::json!({"path": "a.txt"}), &cx)
            .await
            .expect("вызов");
        assert!(output.content.contains("hi"));
    }

    #[tokio::test]
    async fn unknown_tool_is_not_found() {
        let dir = tempfile::tempdir().expect("tempdir");
        let registry = registry(dir.path());
        let cx = ToolContext::new("call-1", PathBuf::from("."));
        let error = registry
            .call("nope", serde_json::json!({}), &cx)
            .await
            .expect_err("инструмента нет");
        assert!(matches!(error, ToolError::NotFound(_)));
    }
}
