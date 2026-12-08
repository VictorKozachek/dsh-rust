//! Сборка вызовов инструментов из потока фрагментов.
//!
//! Провайдер присылает аргументы вызова кусками (`ToolCallDelta`); склеивать их должен
//! один владелец состояния, иначе каждый клиент делает это по-своему. Аккумулятор держит
//! части по `index`, а итоговый вызов создаёт через [`dsh_core::ToolCall::from_raw`] —
//! сырая JSON-строка сохраняется побайтно (ADR-0001 §3, требование из разбора референса).

use std::collections::BTreeMap;

use dsh_core::ToolCall;

/// Накопитель фрагментов вызовов инструментов одного шага модели.
#[derive(Debug, Default)]
pub struct ToolCallAccumulator {
    partials: BTreeMap<usize, PartialCall>,
}

/// Недособранный вызов инструмента.
#[derive(Debug, Default)]
struct PartialCall {
    id: Option<String>,
    name: Option<String>,
    arguments: String,
}

impl ToolCallAccumulator {
    /// Создать пустой накопитель.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Принять очередной фрагмент вызова.
    ///
    /// `id` и `name` приходят только в первом фрагменте; при повторе непустым значением
    /// они перезаписываются (провайдер вправе прислать их снова), пустые — игнорируются.
    pub fn push(&mut self, index: usize, id: Option<&str>, name: Option<&str>, args_delta: &str) {
        let partial = self.partials.entry(index).or_default();
        if let Some(id) = id.filter(|value| !value.is_empty()) {
            partial.id = Some(id.to_owned());
        }
        if let Some(name) = name.filter(|value| !value.is_empty()) {
            partial.name = Some(name.to_owned());
        }
        partial.arguments.push_str(args_delta);
    }

    /// Есть ли хотя бы один начатый вызов.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.partials.is_empty()
    }

    /// Завершить сборку: вызовы в порядке `index`, с сохранением сырых аргументов.
    ///
    /// Вызов без имени отбрасывается: исполнять его нельзя, а «инструмент с пустым именем»
    /// сломает цикл. Вызов без `id` получает синтетический `call-<index>`, как в референсе.
    #[must_use]
    pub fn finish(self) -> Vec<ToolCall> {
        self.partials
            .into_iter()
            .filter_map(|(index, partial)| {
                let name = partial.name?;
                let id = partial.id.unwrap_or_else(|| format!("call-{index}"));
                Some(build_call(id, name, partial.arguments))
            })
            .collect()
    }
}

/// Собрать вызов: при разборе JSON сохранить и разобранные аргументы, и сырую строку.
fn build_call(id: String, name: String, raw: String) -> ToolCall {
    match ToolCall::from_raw(id.clone(), name.clone(), raw.clone()) {
        Ok(call) => call,
        Err(_) => ToolCall {
            id,
            name,
            arguments: serde_json::Value::Null,
            raw_arguments: raw,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assembles_fragments_in_index_order() {
        let mut accumulator = ToolCallAccumulator::new();
        accumulator.push(1, Some("b"), Some("write_file"), "{\"path\":\"b\"}");
        accumulator.push(0, Some("a"), Some("read_file"), "{\"path\":\"");
        accumulator.push(0, None, None, "a\"}");

        let calls = accumulator.finish();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].name, "read_file");
        assert_eq!(calls[0].arguments["path"], "a");
        assert_eq!(calls[1].name, "write_file");
    }

    #[test]
    fn keeps_raw_arguments_byte_for_byte() {
        let mut accumulator = ToolCallAccumulator::new();
        let raw = r#"{"b":1,  "a":2}"#;
        accumulator.push(0, Some("x"), Some("tool"), raw);
        let calls = accumulator.finish();
        assert_eq!(calls[0].raw_arguments, raw);
    }

    #[test]
    fn invalid_json_keeps_raw_and_null_arguments() {
        let mut accumulator = ToolCallAccumulator::new();
        accumulator.push(0, Some("x"), Some("tool"), "{not json");
        let calls = accumulator.finish();
        assert_eq!(calls[0].arguments, serde_json::Value::Null);
        assert_eq!(calls[0].raw_arguments, "{not json");
    }

    #[test]
    fn missing_id_gets_synthetic_name() {
        let mut accumulator = ToolCallAccumulator::new();
        accumulator.push(3, None, Some("tool"), "{}");
        let calls = accumulator.finish();
        assert_eq!(calls[0].id, "call-3");
    }

    #[test]
    fn call_without_name_is_dropped() {
        let mut accumulator = ToolCallAccumulator::new();
        accumulator.push(0, Some("x"), None, "{}");
        assert!(accumulator.finish().is_empty());
    }

    #[test]
    fn duplicate_id_and_name_are_overwritten_by_non_empty_values() {
        let mut accumulator = ToolCallAccumulator::new();
        accumulator.push(0, Some("first"), Some("a"), "{");
        accumulator.push(0, Some("second"), None, "}");
        let calls = accumulator.finish();
        assert_eq!(calls[0].id, "second");
        assert_eq!(calls[0].name, "a");
        assert_eq!(calls[0].raw_arguments, "{}");
    }
}
