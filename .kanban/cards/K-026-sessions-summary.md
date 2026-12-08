---
id: K-026
title: Лёгкий summary сессий, busy-семантика и correlation_id
status: backlog
owner: -
depends: [K-010, K-025]
touches: [crates/dsh-server]
---

## Цель

Закрыть P0 из боевых уроков: «кто сейчас работает» должно отвечаться быстро и честно, а занятость —
быть штатным ответом, не ошибкой.

## Критерии приёмки

- [ ] `GET /v1/sessions/summary` с фильтрами (`workspace`, `state`, `role`, `updated_since`), ≤ 5 КБ, p95 < 100 мс на 500+ сессиях (бенчмарк в CI).
- [ ] `ETag`/`If-None-Match` → `304`; при отдаче кэша — `stale: true` + `computed_at`; тихих кэшей нет.
- [ ] Занятая сессия: `busy` + `retry_after_ms` + идемпотентный `prompt_id`; повтор не задваивает наряд.
- [ ] Ответ на отправку: `202 {accepted, message_id, queue_position}`.
- [ ] `request_id` и `turn_id` в каждом событии SSE и в ошибках инструментов; ошибка разбора одной сессии → `warnings[]`, список не обнуляется.
- [ ] Тест: 1000 сессий в реестре, summary < 100 мс; повтор с тем же `prompt_id` даёт один ход.
