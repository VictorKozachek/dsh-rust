---
id: K-005
title: Агентский цикл с tool-calling + команда `dsh run`
status: backlog
owner: -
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
