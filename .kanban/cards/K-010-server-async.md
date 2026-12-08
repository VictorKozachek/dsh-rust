---
id: K-010
title: Демон `dsh serve`: протокол v1, асинхронные сессии, планировщик
status: backlog
owner: -
depends: [K-002, K-005, K-006]
touches: [crates/dsh-server, crates/dsh-client]
---

## Цель

Сервер по ADR-0002 и ADR-0007: HTTP/REST + SSE, токен, идемпотентность, сессии исполняются в фоне
и переживают отключение клиента, конкурентность ограничена семафорами, медленные подписчики не съедают память.

## Критерии приёмки

- [ ] Эндпоинты v1 из ADR-0002 §3 (health, server, workspaces, presets, sessions, messages, events, cancel), problem+json с `request_id`.
- [ ] Токен: генерация при первом старте (0600), именованные токены, отзыв, `Authorization: Bearer`, 401 без токена.
- [ ] `POST /messages` → durable-запись в журнал → `202 {turn_id, seq}`; исполнение в фоне; `Idempotency-Key` даёт тот же `turn_id` при повторе.
- [ ] SSE: `Last-Event-ID`/`since`, heartbeat 15 с, `subscriber_buffer` (1024), медленный подписчик закрывается `slow_subscriber`, сервер не деградирует по памяти.
- [ ] Планировщик: `max_concurrent_turns=4`, `max_concurrent_llm_requests=4`, `max_concurrent_background=2`, `turn_queue_depth=64`, `max_concurrent_turns_per_workspace=2`; переполнение → `429 server_busy` + `Retry-After`; событие `turn_queued{position}`.
- [ ] Inbox: `followup`/`steer`/`inject` по ADR-0007 §3; ввод пишется в журнал до постановки в очередь.
- [ ] Отмена: `POST /cancel` → `Cancelling` → `turn_finished{cancelled}` + синтетические `aborted_before_dispatch` для недиспатченных вызовов.
- [ ] Repair при старте: незакрытые turn'ы → `interrupted`, незавершённые tool-calls → `outcome_unknown`, идемпотентно.
- [ ] Сторожа по ADR-0007 §8 с конфигурируемыми значениями.
- [ ] `dsh serve --bind 127.0.0.1:7822` по умолчанию; `--bind 0.0.0.0` печатает предупреждение о токене в открытом виде.
- [ ] Интеграционные тесты: два клиента видят один поток; клиент отключается в середине хода и возвращается с `Last-Event-ID` — событий не потеряно и нет дублей; отмена в середине стрима оставляет консистентный журнал.
- [ ] Нагрузочный тест: 20 сессий, 50 подписчиков, RSS сервера не растёт линейно от истории (порог фиксируем).

## Заметки

- `dsh-client` (Rust) — в этой же карточке: типы протокола, потоковый парсер SSE, реконнект с `Last-Event-ID`, ретраи с `Idempotency-Key`. CLI переводится на него, чтобы протокол dogfood'ился.
- Контрактные тесты (K-012) — отдельная карточка; здесь только серверные интеграционные.
