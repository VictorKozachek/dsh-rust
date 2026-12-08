---
id: K-034
title: Активность сессии (thinking/asking/editing/running/reporting/done/idle) из событий
status: backlog
owner: -
depends: [K-010, K-025]
touches: [crates/dsh-session, crates/dsh-server]
---

## Цель

ADR-0014 §1–4: у живой сессии всегда есть активность и время её начала; активность выводится сервером
из журнала событий, а не выставляется вручную.

## Критерии приёмки

- [ ] `Activity { Thinking, Asking, Editing, Running, Reporting, Waiting, Done, Idle }` + `activity_detail {tool?, target?, model?, queue_position?}` + `since`.
- [ ] Деривация из событий по таблице ADR-0014 §2; каждый переход пишет `activity_changed {from, to, reason, since}`.
- [ ] `Done` (≤ `done_window` 10 мин) и `Idle` различимы: тест «ход закрыт, очередь пуста» → сначала `Done`, затем `Idle`.
- [ ] `stale_after`: `Thinking` > 3 мин без дельт, `Editing` > 10 мин, `Asking` > 15 мин → пометка `possibly_stalled` и переход `Lifecycle::Stalled` по ADR-0013.
- [ ] Инструменты классифицированы: write/edit/apply_patch → `Editing`; bash/cargo/test → `Running`; read/grep/glob → `Running` с деталью.
- [ ] UI-контракт: 9 индикаторов из ADR-0014 §7 отдаются в `summary` без второго запроса.
- [ ] Тест: сессия в каждом из 8 состояний — `summary` показывает правильные `activity`/`since`.
