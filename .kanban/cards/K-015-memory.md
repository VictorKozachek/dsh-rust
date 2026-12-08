---
id: K-015
title: Память: записи, FTS5-поиск, верификация, API `/v1/memory`
status: in-progress
owner: lead (solo)
depends: [K-010]
touches: [crates/dsh-memory, crates/dsh-server]
---

## Цель

Реализовать память по ADR-0003: записи с провенансом и `verified_by`, FTS5-поиск, инвалидация,
дедупликация по хешу, черновики по умолчанию невидимы.

## Критерии приёмки

- [x] `entries` + `sources` (провенанс) + `entries_fts` (FTS5, триггеры синхронизации).
- [x] Дедупликация по `UNIQUE(namespace, hash)`; повтор обновляет источники, а не создаёт дубль.
- [x] `verify` требует источники и не даёт модели подтвердить собственную запись; `verified_by`/`verified_at` хранятся.
- [x] `invalidate` переводит в `stale`, запись исчезает из поиска, но остаётся в базе.
- [x] Поиск: FTS5 + bm25, фильтры по namespace/kind, `include_drafts`, лимит; сниппет с подсветкой.
- [x] API: `POST /v1/memory/search|entries`, `GET /v1/memory/entries/{id}`, `POST .../verify|invalidate`, `GET /v1/memory/stats`.
- [ ] Инструменты модели `memory_write`/`memory_search` внутри агентского цикла.
- [ ] TTL по классу записи (decision 180д / fact 60 / answer 30 / cards 21) и автопереход в `stale`.
- [ ] Продвижение в `shared` только для verified `fact`/`decision`.

## Итог этапа 1 (2026-12-08)
Крейт `dsh-memory` + API + тесты: 6 unit (запись/поиск/дедуп, верификация с аудитом, stale, лимит
уверенности модели, фильтр namespace) и 2 интеграционных API. Одна база на сервис с колонкой namespace
(вместо файла на namespace из ADR-0003 — упрощение, записано в карточке).

Тесты: 248 в workspace.
