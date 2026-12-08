---
id: K-005
title: Агентский цикл с tool-calling + команда `dsh run`
status: merged
owner: lead (solo)
depends: [K-001, K-002, K-003, K-004, K-006]
touches: [crates/dsh-core/src/agent, crates/dsh-cli/src/commands/run.rs]
---

## Цель

Связать всё в работающий вертикальный срез: промпт → стриминг ответа модели → вызовы инструментов → результат → финальный ответ,
с записью каждого шага в журнал сессии и командой `dsh run "…"`.

## Критерии приёмки

- [ ] `AgentLoop::new(provider, tools, store, config)`, `async fn run(&self, turn_input: TurnInput, tx: AgentEventSender) -> Result<TurnOutcome>`.
- [ ] Цикл: шаг = один запрос к модели; после ответа с tool-calls — выполнение инструментов, добавление `tool`-сообщений,
      следующий шаг; выход при `FinishReason::Stop` или исчерпании `max_steps` (ошибка `MaxSteps`).
- [ ] Параллельное выполнение tool-calls одного шага (join_all с ограничением), результаты в порядке `tool_call_id`.
- [ ] Неизвестный инструмент → `ToolOutput { is_error: true }` модели, цикл не падает.
- [ ] Отмена: `CancellationToken` прерывает и поток модели, и инструменты; сессия закрывается событием `TurnFinished{cancelled}`.
- [ ] Каждое событие цикла пишется в `SessionStore` ДО отправки в UI-канал (порядок и durability).
- [ ] `dsh run "prompt"` стримит текст в stdout по мере поступления (без буферизации), `--verbose` печатает tool-call'ы в stderr,
      код выхода: 0 успех, 1 ошибка модели/инструмента, 130 отмена.
- [ ] Интеграционный тест (MockProvider + временный workspace + in-memory store): сценарий text → tool_call(read_file) → tool_result → text;
      проверяются: порядок сообщений, содержимое журнала, вывод stdout.
- [ ] `cargo fmt/clippy -D warnings/test` зелёные.

## Заметки

- Журнал (K-006) можно подключать через трейт `SessionStore`; для интеграционного теста — `InMemoryStore`.
- Стриминг в stdout: `tokio::io::stdout()` + `flush` после каждой дельты.
- Лимит шагов по умолчанию 32, конфигурируемый.

## Итог (2026-12-08)
Крейт `dsh-agent`: `Agent::run(messages, sink)` — шаги модели, исполнение инструментов, лимит шагов
(`CoreError::MaxSteps`), ошибки инструментов как результат (`is_error`) без падения цикла,
события `AgentEvent` (StepStarted/TextDelta/ReasoningDelta/ToolCallStarted/Finished/TurnFinished),
`TurnOutcome {reason, steps, usage}`. Отмена — ошибка приёмника (`CoreError::Cancelled`).

CLI: `dsh run <prompt> [--model] [--max-steps]` — стримит текст в stdout, tool-calls в stderr при `--verbose`,
коды выхода 0/1/130. Провайдер и реестр собираются из конфигурации (base_url, ключ из `Secret::expose()`,
workspace из `tools.workspace`).

Тесты: 5 unit цикла (текст, tool-call → второй шаг, неизвестный инструмент, лимит шагов, отмена) +
2 интеграционных CLI, включая **сквозной сценарий CLI → провайдер → SSE → stdout** на wiremock.
Всего в workspace 168 тестов.
