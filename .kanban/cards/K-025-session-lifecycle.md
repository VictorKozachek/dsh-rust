---
id: K-025
title: Реестр сессий: роль в воркспейсе, переиспользование, TTL, статусы
status: backlog
owner: -
depends: [K-013, K-014]
touches: [crates/dsh-session, crates/dsh-server]
---

## Цель

Реализовать ADR-0012: сессия — роль в воркспейсе, а не прогон; переиспользование по умолчанию, TTL-архивация,
`last_activity_at` и состояния `running/active/idle/dead/archived`.

## Критерии приёмки

- [ ] Ключ идентичности `(workspace_id, role)`; повторный `POST /v1/sessions` без `force` возвращает живую сессию (`created: false`).
- [ ] `force: true` создаёт экземпляр с обязательным именем (`worker-2`) и событием `session_forked{reason}`; квота `force` на воркспейс.
- [ ] `title` обязателен для программно созданных сессий; `PATCH /v1/sessions/{id}` меняет title/name.
- [ ] `last_activity_at` обновляется на любом событии; состояния по порогам (`active_window` 10 мин, `idle_ttl` 7 дней).
- [ ] `Archived` исключён из листингов, метрик и бюджетов по умолчанию; архивация идемпотентна.
- [ ] Индексы: `(workspace_id, role) WHERE archived_at IS NULL`, `(state, last_activity_at DESC)`.
- [ ] Тесты: 100 созданий подряд без `force` → одна живая сессия; архив не виден в summary; восстановление `Dead` после рестарта.
