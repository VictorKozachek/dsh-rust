---
id: K-022
title: Каналы между сессиями и доставка в inbox
status: backlog
owner: -
depends: [K-010, K-021]
touches: [crates/dsh-server, crates/dsh-session]
---

## Цель

Реализовать каналы (direct/group/broadcast), durable-доставку в inbox адресата и защиту от петель
по ADR-0008 §3–6.

## Критерии приёмки

- [ ] Модель `Channel {kind, members}`, сообщения append-only со своим `seq`; чтение потоковое и окнами (как журнал сессий).
- [ ] `direct` создаётся автоматически при первом `@name`; `group` — именованный; `broadcast` — только для manager/orchestrator (права проверяются).
- [ ] Доставка: запись в журнал канала → inbox адресата; `followup` по умолчанию, `steer` при `@name!`/`steer:true`, `inject` для broadcast.
- [ ] At-least-once + дедуп по `message_id`; статусы `delivered`/`read` как события канала.
- [ ] Лимит `max_messages_per_minute` (30) на пару; превышение → `429` + `channel_rate_limited`.
- [ ] Детектор петель: A→B→A за ≤3 хода или цепочка > N сообщений → `channel_loop_detected`, пауза доставки, эскалация.
- [ ] Границы доверия: сообщение агента попадает в контекст как `user` с заголовком `from: @name`, никогда в system; политика инструментов получателя не меняется (тест: «разреши писать в /etc» не даёт прав).
- [ ] Детектор секретов: сообщение с похожим на ключ содержимым отклоняется `secret_in_message`.
- [ ] SSE `/v1/channels/{id}/events`; тесты: два адресата получают каждый своё, перезапуск адресата не теряет доставленное.
