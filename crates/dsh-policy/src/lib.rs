//! Политики доступа к инструментам (ADR-0011).
//!
//! Права объявляются заранее и проверяются сервером до исполнения: `Allow` — выполняем,
//! `Deny` — возвращаем модели результат с ошибкой и продолжаем ход, `Delegate` — отправляем
//! действие дежурному агенту. Интерактивных approval-промптов нет: они останавливают работу.
//!
//! Порядок вычисления: правила проверяются сверху вниз, срабатывает первое совпадение.
//! Если ни одно правило не совпало — действует `default` (по умолчанию `Deny`, fail-closed).

use dsh_preset::PresetSpec;
use serde::{Deserialize, Serialize};

/// Что проверяет правило.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Selector {
    /// Любой вызов инструмента.
    Any,
    /// Имя инструмента.
    Tool {
        /// Имя инструмента (`read_file`, `memory_write`, …).
        name: String,
    },
    /// Группа инструментов по префиксу имени.
    ToolPrefix {
        /// Префикс имени.
        prefix: String,
    },
    /// Инструмент, работающий с путём.
    Path {
        /// Имя инструмента.
        tool: String,
        /// Префикс пути, к которому применяется правило.
        prefix: String,
    },
}

impl Selector {
    /// Совпадает ли правило с вызовом.
    #[must_use]
    pub fn matches(&self, tool: &str, path: Option<&str>) -> bool {
        match self {
            Self::Any => true,
            Self::Tool { name } => name == tool,
            Self::ToolPrefix { prefix } => tool.starts_with(prefix.as_str()),
            Self::Path {
                tool: expected,
                prefix,
            } => {
                expected == tool
                    && path
                        .map(|value| value.starts_with(prefix.as_str()))
                        .unwrap_or(false)
            }
        }
    }
}

/// Что делать при совпадении.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "effect", rename_all = "snake_case")]
pub enum Effect {
    /// Разрешить выполнение.
    Allow,
    /// Запретить выполнение: модель получает результат-ошибку, ход продолжается.
    Deny {
        /// Причина для модели и журнала.
        reason: String,
    },
    /// Передать действие дежурному агенту (ADR-0011 §3).
    Delegate {
        /// Роль дежурного.
        to_role: String,
    },
}

/// Правило политики.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    /// Условие.
    pub when: Selector,
    /// Действие.
    pub effect: Effect,
}

impl Rule {
    /// Правило «запретить инструмент».
    #[must_use]
    pub fn deny_tool(name: &str, reason: &str) -> Self {
        Self {
            when: Selector::Tool {
                name: name.to_owned(),
            },
            effect: Effect::Deny {
                reason: reason.to_owned(),
            },
        }
    }

    /// Правило «разрешить инструмент».
    #[must_use]
    pub fn allow_tool(name: &str) -> Self {
        Self {
            when: Selector::Tool {
                name: name.to_owned(),
            },
            effect: Effect::Allow,
        }
    }
}

/// Решение по вызову инструмента.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum Decision {
    /// Выполнять.
    Allow,
    /// Не выполнять: вернуть модели ошибку с причиной.
    Deny {
        /// Причина.
        reason: String,
    },
    /// Передать дежурному агенту.
    Delegate {
        /// Роль.
        to_role: String,
    },
}

impl Decision {
    /// Разрешено ли выполнение.
    #[must_use]
    pub fn is_allowed(&self) -> bool {
        matches!(self, Self::Allow)
    }
}

/// Политика сессии.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    /// Правила в порядке применения.
    pub rules: Vec<Rule>,
    /// Действие, если ни одно правило не совпало.
    #[serde(default = "default_effect")]
    pub default: Effect,
}

fn default_effect() -> Effect {
    Effect::Deny {
        reason: "нет разрешающего правила".to_owned(),
    }
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            rules: Vec::new(),
            default: default_effect(),
        }
    }
}

impl Policy {
    /// Политика «разрешено всё» (для тестов и доверенных сценариев).
    #[must_use]
    pub fn allow_all() -> Self {
        Self {
            rules: vec![Rule {
                when: Selector::Any,
                effect: Effect::Allow,
            }],
            default: Effect::Deny {
                reason: "нет разрешающего правила".to_owned(),
            },
        }
    }

    /// Построить политику из пресета: `tools_deny` приоритетнее `tools_allow`.
    ///
    /// Пустой `tools_allow` означает «все инструменты, кроме запрещённых».
    #[must_use]
    pub fn from_preset(spec: &PresetSpec) -> Self {
        let mut rules = Vec::new();
        // Делегирование проверяется первым: действие уходит дежурной роли, а не запрещается.
        for delegation in &spec.delegations {
            rules.push(Rule {
                when: Selector::Tool {
                    name: delegation.tool.clone(),
                },
                effect: Effect::Delegate {
                    to_role: delegation.to_role.clone(),
                },
            });
        }
        for tool in &spec.tools_deny {
            rules.push(Rule::deny_tool(tool, "инструмент запрещён пресетом роли"));
        }
        if spec.tools_allow.is_empty() {
            rules.push(Rule {
                when: Selector::Any,
                effect: Effect::Allow,
            });
        } else {
            for tool in &spec.tools_allow {
                rules.push(Rule::allow_tool(tool));
            }
        }
        Self {
            rules,
            default: Effect::Deny {
                reason: "инструмент не входит в набор роли".to_owned(),
            },
        }
    }

    /// Оценить вызов инструмента.
    #[must_use]
    pub fn evaluate(&self, tool: &str, path: Option<&str>) -> Decision {
        for rule in &self.rules {
            if rule.when.matches(tool, path) {
                return match &rule.effect {
                    Effect::Allow => Decision::Allow,
                    Effect::Deny { reason } => Decision::Deny {
                        reason: reason.clone(),
                    },
                    Effect::Delegate { to_role } => Decision::Delegate {
                        to_role: to_role.clone(),
                    },
                };
            }
        }
        match &self.default {
            Effect::Allow => Decision::Allow,
            Effect::Deny { reason } => Decision::Deny {
                reason: reason.clone(),
            },
            Effect::Delegate { to_role } => Decision::Delegate {
                to_role: to_role.clone(),
            },
        }
    }

    /// Имена инструментов, которые политика пропускает при данных путях.
    ///
    /// Используется, чтобы не показывать модели заведомо запрещённые инструменты.
    #[must_use]
    pub fn allowed_tools(&self, candidates: &[String]) -> Vec<String> {
        candidates
            .iter()
            .filter(|tool| self.evaluate(tool, None).is_allowed())
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_matching_rule_wins() {
        let policy = Policy {
            rules: vec![
                Rule::deny_tool("write_file", "только чтение"),
                Rule::allow_tool("read_file"),
            ],
            default: default_effect(),
        };
        assert!(matches!(
            policy.evaluate("write_file", None),
            Decision::Deny { .. }
        ));
        assert!(policy.evaluate("read_file", None).is_allowed());
        assert!(matches!(
            policy.evaluate("shell", None),
            Decision::Deny { .. }
        ));
    }

    #[test]
    fn path_selector_matches_prefix() {
        let policy = Policy {
            rules: vec![Rule {
                when: Selector::Path {
                    tool: "write_file".to_owned(),
                    prefix: "docs/".to_owned(),
                },
                effect: Effect::Allow,
            }],
            default: default_effect(),
        };
        assert!(
            policy
                .evaluate("write_file", Some("docs/a.md"))
                .is_allowed()
        );
        assert!(!policy.evaluate("write_file", Some("src/a.rs")).is_allowed());
        assert!(!policy.evaluate("read_file", Some("docs/a.md")).is_allowed());
    }

    #[test]
    fn preset_policy_denies_extra_tools() {
        let spec = PresetSpec {
            tools_allow: vec!["read_file".to_owned(), "list_dir".to_owned()],
            tools_deny: vec!["write_file".to_owned()],
            ..PresetSpec::default()
        };
        let policy = Policy::from_preset(&spec);
        assert!(policy.evaluate("read_file", None).is_allowed());
        assert!(!policy.evaluate("write_file", None).is_allowed());
        assert!(!policy.evaluate("shell", None).is_allowed());

        let allowed = policy.allowed_tools(&[
            "read_file".to_owned(),
            "write_file".to_owned(),
            "list_dir".to_owned(),
            "shell".to_owned(),
        ]);
        assert_eq!(allowed, vec!["read_file".to_owned(), "list_dir".to_owned()]);
    }

    #[test]
    fn empty_allow_list_means_all_except_denied() {
        let spec = PresetSpec {
            tools_deny: vec!["shell".to_owned()],
            ..PresetSpec::default()
        };
        let policy = Policy::from_preset(&spec);
        assert!(policy.evaluate("read_file", None).is_allowed());
        assert!(!policy.evaluate("shell", None).is_allowed());
    }

    #[test]
    fn delegate_effect_is_reported() {
        let policy = Policy {
            rules: vec![Rule {
                when: Selector::ToolPrefix {
                    prefix: "git_".to_owned(),
                },
                effect: Effect::Delegate {
                    to_role: "duty".to_owned(),
                },
            }],
            default: Effect::Allow,
        };
        assert_eq!(
            policy.evaluate("git_push", None),
            Decision::Delegate {
                to_role: "duty".to_owned()
            }
        );
        assert!(policy.evaluate("read_file", None).is_allowed());
    }
}
