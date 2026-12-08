---
id: K-016
title: Канбан: доски, карточки, WIP-валидация, claim по роли
status: merged
owner: lead (solo)
depends: [K-015]
touches: [crates/dsh-kanban, crates/dsh-server]
---

## Цель

Канбан как сущность сервиса (ADR-0004): правила проверяет сервер, а не договорённость.

## Критерии приёмки

- [x] Доска с WIP-лимитом (по умолчанию 3), карточки с колонкой, приоритетом, ролью, зависимостями, критериями приёмки, версией.
- [x] Переходы валидируются: `backlog→ready→in-progress→review→done`, возврат `review→in-progress`, `→blocked`, `blocked→ready`.
- [x] WIP-лимит проверяется в транзакции (`BEGIN IMMEDIATE`): превышение — `wip_limit`, обойти нельзя.
- [x] `claim_next(board, role, owner)` — атомарный выбор ready-карточки без незакрытых зависимостей, по приоритету.
- [x] `nack` возвращает карточку в `ready` с причиной и освобождает слот.
- [x] `review` требует критериев приёмки и владельца; `done` требует закрытых критериев.
- [x] Оптимистичная блокировка по `version` (`version_conflict`).
- [x] API: `/v1/boards`, `/v1/boards/{id}`, `/v1/boards/{id}/cards`, `/v1/boards/{id}/claim`, `/v1/cards/{id}`, `/v1/cards/{id}/move|nack`, закрытие критерия.
- [x] SLA гейтов (90 мин / 3 ч / сутки) и события доски в SSE.
- [x] Аренда работы с TTL (`work_lease_ttl`), продление, освобождение и dead-letter после 3 попыток.
- [ ] Шаблоны карточек — вынесены в отдельную карточку (K-030).

## Итог этапа 1 (2026-12-08)
Крейт `dsh-kanban` (SQLite, транзакции) + API + тесты: 6 unit (WIP, зависимости, правила review/done,
конфликт версий, NACK) и 1 интеграционный сценарий полного цикла карточки.

## Этап 2 (2026-12-08): аренда, SLA, поток событий

- **Аренда работы:** `claim` ставит `leased_at_ms` и увеличивает `attempts`; `renew_lease` продлевает;
  `expire_leases` возвращает карточку в `ready` и освобождает WIP-слот; после `MAX_ATTEMPTS = 3`
  карточка уходит в `blocked` с причиной (dead-letter) — автоматика её больше не берёт.
- **SLA гейтов:** `gate_aging` считает возраст карточек на ревью; `check_sla` создаёт события
  `gate.ping` / `gate.reassign` / `gate.incident` по порогам, без дублей одного уровня.
- **Поток событий доски:** `events(board, since, limit)` поверх `card_events`; SSE
  `GET /v1/boards/{id}/events` с `Last-Event-ID`.
- **API:** `POST /v1/cards/{id}/renew`, `POST /v1/boards/{id}/maintenance`,
  `GET /v1/boards/{id}/aging`, `GET /v1/boards/{id}/events`.
- Тесты: 10 unit канбана (WIP, зависимости, review/done, версии, NACK, аренда, dead-letter, SLA, события)
  + 2 интеграционных сценария API. Всего 265 тестов workspace.

Известный урок, поймавший сам себя: `check_sla` вызывал `gate_aging` внутри уже захваченного мьютекса —
дедлок. Разделён на `_inner`-версии без повторной блокировки.
