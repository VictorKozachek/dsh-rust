---
id: K-035
title: Фильтры сессий на сервере, агрегаты и индексы (без полного списка)
status: backlog
owner: -
depends: [K-026, K-034]
touches: [crates/dsh-server, crates/dsh-session]
---

## Цель

ADR-0014 §5–6: клиент не бегает по полному списку; фильтрация и счётчики считаются в SQL.

## Критерии приёмки

- [ ] `GET /v1/sessions?lifecycle=&activity=&role=&preset_id=&preset_version=&workspace=&updated_since=&q=&cursor=&limit=`.
- [ ] `GET /v1/sessions/stats?group_by=lifecycle,activity,role` — счётчики без выборки строк (тест: 10 000 архивных сессий → < 20 мс).
- [ ] `summary` принимает те же фильтры, ≤ 5 КБ, `ETag`.
- [ ] Индексы: `(workspace_id, activity)`, `(lifecycle, last_activity_at DESC)`, `(workspace_id, role)`, `(preset_id, preset_version)` — все `WHERE archived_at IS NULL`.
- [ ] CI-тест: `EXPLAIN QUERY PLAN` каждого фильтра без `SCAN sessions`.
- [ ] Тест: 5000 сессий, фильтр `activity=editing` → p95 < 50 мс; ответ не содержит сессий с другими активностями.
