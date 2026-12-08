---
id: K-023
title: Библиотека ролевых пресетов (analyst/manager/orchestrator/worker/reviewer/tester)
status: backlog
owner: -
depends: [K-013, K-014]
touches: [crates/dsh-preset, presets/]
---

## Цель

Дать готовые версионируемые пресеты ролей, из которых автопилот (K-024) собирает команду.
Каждый пресет — не только промпт, но и права: инструменты, пути, доска, память, лимиты.

## Критерии приёмки

- [ ] Каталог `presets/roles/<role>/version-1.toml` + JSON Schema для `PresetSpec`.
- [ ] Роли: `analyst`, `manager`, `orchestrator`, `worker`, `reviewer`, `tester` — у каждой секции промпта с фиксированным `order`.
- [ ] Права: `worker` — запись в воркспейсе, без `git push`/merge; `reviewer` — только чтение + комментарии; `tester` — запуск тестов, без правки исходников; `manager` — доска (любые переходы кроме `done`), broadcast; `orchestrator` — `claim` и `in-progress→review`.
- [ ] Инструменты ограничены через `ToolSelection {allow, deny}` и пересекаются с `WorkspacePolicy` (ослабление запрещено).
- [ ] Каждый пресет проходит валидацию: промпт детерминирован (снапшот-тест), схема инструментов валидна, лимиты заданы.
- [ ] `dsh presets list/show` и `GET /v1/presets` отдают роли с версиями; правка — новая версия.
- [ ] Тест: из каждого пресета создаётся сессия, и её `ToolContext` не даёт выйти за политику роли.

## Заметки

- Промпты ролей — по-русски (проект русскоязычный), код и схемы — по-английски.
- Роль `tester` обязана уметь запускать `cargo test` в sandbox с таймаутом и без сети (по умолчанию).
