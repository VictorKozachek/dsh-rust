---
id: K-001
title: Каркас workspace: крейты, доменные типы, CI
status: review
owner: worker-scaffold
depends: []
touches: [Cargo.toml, crates/, .github/, rustfmt.toml, clippy.toml]
---

## Цель

Собрать Cargo workspace из `dsh-core`, `dsh-config`, `dsh-cli` так, чтобы он собирался и проходил проверки,
и зафиксировать в `dsh-core` доменные типы и трейты из ADR-0001.

## Критерии приёмки

- [ ] `cargo build --workspace` проходит на edition 2024, без предупреждений.
- [ ] `dsh-core`: `Role`, `Message`, `ContentPart`, `ToolCall`, `ToolSpec`, `ToolOutput`, `SessionEvent`,
      `AgentEvent`, `FinishReason`, `LlmUsage`, `LlmRequest`, `LlmEvent`; трейты `LlmProvider`, `LlmSink`, `Tool`.
      Все публичные типы — с `///`, сериализация serde с `snake_case` тегами.
- [ ] `dsh-core` содержит unit-тесты на serde round-trip каждого варианта `SessionEvent`/`LlmEvent` и на
      сборку сообщений с tool-call'ами; тесты зелёные.
- [ ] `dsh-cli`: бинарь `dsh` c `--version`, `--help`, подкомандой `config show` (заглушка «не реализовано» до K-002 не нужна —
      команда должна быть в help, реализация в K-002).
- [ ] Скелеты `dsh-config` и `dsh-cli` как члены workspace, `dsh-config` пока пустой lib с `#![deny(missing_docs)]`.
- [ ] `.github/workflows/ci.yml`: fmt --check, clippy -D warnings, test, build — на push/PR.
- [ ] `rustfmt.toml`, `clippy.toml` (или `[workspace.lints]` в Cargo.toml: `unsafe_code = "forbid"`, `missing_docs = "warn"`).
- [ ] `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` — зелёные.

## Заметки

- Ошибки: `thiserror`-enum на крейт (`CoreError`).
- Никаких `unwrap`/`expect` вне тестов; `unsafe_code = "forbid"` на уровне workspace lints.
- `dsh-core` не должен зависеть от `tokio`/`reqwest`/`clap` — только `serde`, `serde_json`, `thiserror`, `async-trait`, `tokio-util` (для CancellationToken допускается вынести в отдельный трейт-модуль, если зависимость мешает).
- ADR: `docs/adr/0001-architecture.md` — контракты обязательны, отступления фиксировать в PR-описании.

## K-001b — корректировка контракта (2026-12-07, выполнено)
- `SessionEventEnvelope { seq, time, event }`, `TurnEndReason`, `turn_id/step` в шаговых событиях.
- `ToolCall.raw_arguments`, `ToolContext { call_id, cwd, cancel }` в трейте `Tool`, отдельный `ToolError`.
- `LlmEvent::Done { reason, usage }`.
- Открытые вопросы к review: `usage` в `TurnFinished` (журнал не хранит расход за ход),
  явные `StepStarted/StepFinished` не введены (границы шага восстанавливаются по `(turn_id, step)`).
