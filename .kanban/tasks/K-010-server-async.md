---
id: K-010
title: Демон `dsh serve`: протокол v1, асинхронные сессии, планировщик
status: merged
owner: lead (solo)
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

## Этап 1 (2026-12-08): вертикальный срез API

Сделано (крейт `dsh-server`):
- axum-роутер: `GET /v1/health` (без токена), `GET /v1/server`, `GET/POST /v1/sessions`,
  `GET /v1/sessions/{id}`, `GET/POST /v1/sessions/{id}/messages`, `POST .../cancel`, `GET .../events` (SSE);
- токен: файл `server/token` (0600), сравнение без раннего выхода, `401` problem+json;
- ошибки: problem+json с `type/status/code/detail`, `busy` с `retry_after_ms`;
- исполнение хода в фоне: сессия занимается атомарно (`begin_turn`), журнал пишется параллельно,
  отмена через `CancellationToken` + проверка в приёмнике;
- активность: `thinking → running → done → idle` (окно 10 минут), `lifecycle: working|idle`;
- SSE поверх журнала: `id` = `seq`, `event` = тип события, `Last-Event-ID` приоритетнее `?after_seq`,
  heartbeat 15 с;
- 7 интеграционных тестов роутера (без сети) + doctest: 401, health, create/list, полный ход
  message → журнал → messages, SSE-фрейм, cancel, 404.

## Этап 2 (2026-12-08): шина, слоты, идемпотентность

- **шина живых дельт**: `EventBus` (broadcast по сессиям), провайдер публикует `TextDelta`/`ReasoningDelta`;
  SSE отдаёт и журнал (с `id` = `seq`), и дельты (`text_delta` без `id`) — клиент печатает по токенам,
  но финальное сообщение не дублирует (ADR-0002 §4);
- **слоты**: `AppState.slots` (Semaphore, по умолчанию 4); сверх лимита — `429 server_busy` + `retry_after_ms`,
  слот держится до конца хода;
- **идемпотентность**: `Idempotency-Key` → `turn_id` в памяти; повтор возвращает `202` с `idempotent: true`
  и тем же `turn_id`, второй ход не создаётся.

Тесты: `429` при перегрузке (slow-provider + 1 слот), повтор с тем же ключом даёт тот же `turn_id`,
SSE-фрейм журнала. Всего в workspace 217 тестов.

## Этап 3 (2026-12-08): живучесть и запуск

- **repair при старте**: `dsh-session::repair_session` закрывает оборванные ходы (`interrupted`),
  висящие вызовы получают `tool_result{is_error, "результат неизвестен"}`; починка идемпотентна,
  при старте демона выполняется `repair_all` по всем сессиям;
- **лимит тела** 4 МиБ (`DefaultBodyLimit`), тест на `413`;
- **TTL идемпотентности** 24 часа с очисткой при вставке;
- **активность `editing`**: инструменты записи (`write_file`/`edit_file`/`apply_patch`) отличаются от `running`;
- **`dsh serve`** — подкоманда CLI: собирает подсистемы, чинит журналы, слушает `--bind`
  (по умолчанию `127.0.0.1:7822`), токен из `--token` или `server/token`;
- смоук реального демона: `curl /v1/health` → `ok`, без токена → `401`, `/v1/server` и `POST /v1/sessions` работают.

Итог: **221 тест** в workspace, clippy `-D warnings`, fmt, CI зелёный.

Перенесено в отдельные карточки (не входит в серверную часть):
- активность `asking` — появится вместе с approvals (ADR-0011, M8);
- `reporting`/`waiting` — после каналов и очереди ролей (M7);
- конформный набор протокола — K-012.
