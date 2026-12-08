---
id: K-011
title: `dsh-client` (Rust) и работа CLI через демон (`--remote`)
status: merged
owner: lead (solo)
depends: [K-010]
touches: [crates/dsh-client, crates/dsh-cli]
---

## Цель

Клиент протокола на Rust и перевод CLI на него: один и тот же код работает локально и через демон,
это база для веба, десктопа и мобильного ядра.

## Критерии приёмки

- [x] `dsh-sse`: SSE-парсер вынесен в общий крейт (используют провайдер LLM и клиент).
- [x] `dsh-client`: `health`, `server_info`, `create_session`, `list_sessions(query)`, `session`,
  `messages(after_seq, limit)`, `post_message`, `cancel`, `events(since)` — поток событий.
- [x] Ошибки: `Unauthorized` (401), `Busy { retry_after_ms }` (409 + extra), `Api { status, code, detail }`,
  `Protocol` на неразобранный ответ; `is_retryable()`.
- [x] CLI: глобальные `--remote <URL>` и `--token`; токен по умолчанию — из `server/token`.
- [x] `dsh run --remote`, `dsh resume --remote`, `dsh sessions --remote [--json]` работают через протокол.
- [x] Повтор отправки при `busy` с `retry_after_ms`.

## Итог (2026-12-08)

- `crates/dsh-sse` — парсер SSE (перенесён из `dsh-llm`, там остался re-export).
- `crates/dsh-client` — клиент протокола + типы ответов; 5 тестов против wiremock (401, busy, SSE-поток,
  фильтры, разбор сессии).
- CLI `remote.rs`: создание/продолжение сессии, поток событий, вывод ответа ассистента, id сессии в stderr.
- Тесты CLI: `--remote` run (SSE → stdout) и `sessions --remote --json`.
- Всего в workspace 215 тестов.

## Заметки

- Журнал хранит финальные сообщения, а не текстовые дельты (ADR-0002 §4), поэтому remote-вывод сейчас
  посегментный (по шагам), а не по токенам. Живые дельты — через шину событий в K-010 (остаток).
