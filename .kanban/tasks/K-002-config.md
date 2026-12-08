---
id: K-002
title: Конфиг: TOML + env + пути, `dsh config show`
status: merged
owner: lead (solo)
depends: [K-001]
touches: [crates/dsh-config, crates/dsh-cli]
---

## Цель

Реализовать `dsh-config`: загрузка конфигурации из TOML-файла, переопределение через env, вычисление путей
(конфиг, домашняя директория данных, сессии) и печать эффективного конфига без секретов.

## Критерии приёмки

- [ ] Структура `Config { model, llm: LlmConfig, tools: ToolsConfig, paths: PathsConfig }` с дефолтами.
- [ ] Приоритет источников: дефолты < файл (`--config` / `$DSH_RUST_CONFIG` / `~/.config/dsh-rust/config.toml`) < env.
- [ ] Env: `DSH_RUST_API_KEY`, `DSH_RUST_BASE_URL`, `DSH_RUST_MODEL`, `DSH_RUST_WORKSPACE`, `DSH_RUST_HOME`.
- [ ] `dsh config show` печатает эффективный конфиг: секрет маскируется (`sk-…abcd` или `***`), пути абсолютные.
- [ ] `dsh config show --json` — машинный вывод.
- [ ] Ошибки: отсутствующий явно указанный `--config` файл — ошибка; отсутствующий дефолтный файл — не ошибка.
- [ ] Unit-тесты: приоритет источников, маскирование секрета, XDG-путь, невалидный TOML даёт понятную ошибку.
- [ ] `cargo fmt/clippy -D warnings/test` зелёные; секрет никогда не попадает в `Debug` (ручная реализация `Debug`).

## Заметки

- Креды в файле разрешены, но файл с правами 0600: при загрузке проверить и предупредить, если права шире.
- Пути: `dirs::config_dir()/dsh-rust`, данные — `dirs::data_dir()/dsh-rust`.

## Итог (2026-12-08)
Реализовано в `task/K-002-config`: `Config`/`ModelConfig`/`LlmConfig`/`ToolsConfig`/`PathsConfig`,
загрузка TOML (deny_unknown_fields, точная строка ошибки) + env + дефолты, `DSH_RUST_HOME`,
абсолютизация путей, маскирование секрета в Debug/Display/Serialize, предупреждение о правах файла,
`dsh config show [--json]`. Проверки: 110 тестов workspace, clippy `-D warnings`, fmt — зелёные.
Верификация в соло-режиме — CI + тесты (независимого verifier'а не было).
