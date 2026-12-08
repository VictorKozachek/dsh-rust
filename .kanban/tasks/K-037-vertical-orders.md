---
id: K-037
title: Вертикаль: наряды (WorkOrder) и отчёты (Report) по рёбрам дерева
status: merged
owner: lead (solo)
depends: [K-036, K-022]
touches: [crates/dsh-channel, crates/dsh-server]
---

## Цель

ADR-0015 §2–3: менеджер направления ставит наряды оркестраторам дочерних воркспейсов и принимает отчёты;
адресация только по рёбрам дерева.

## Критерии приёмки

- [x] `WorkOrder {goal, acceptance[], priority, deadline}` — типизированное сообщение канала (kind=order).
- [x] `Report {status, summary, order_id}` — типом сообщения (kind=report), только вверх.
- [x] Валидация рёбер и направления: наряд вниз, отчёт вверх; иначе `not_adjacent` / `wrong_direction`.
- [ ] `blockers` структурированы (access → AccessRequest) — вместе с capability-доступом (K-038).
- [ ] `deadline` просрочен → `order_overdue` вверх + эскалация на уровень выше.
- [ ] Тест: top-manager → manager@backend → orchestrator@user-service → worker; отчёты возвращаются тем же путём.

## Итог (2026-12-08)
Сообщения получили `kind` (`message`/`order`/`report`) и `payload`; `POST /v1/orders` валидирует ребро дерева
и направление (наряд — только вниз), `POST /v1/orders/{id}/report` — только вверх. Входящие каналов
доставляются в контекст хода как данные с явным автором (`[сообщение от …]`), после чего помечаются delivered.
Тесты: вертикаль (наряд вниз, отчёт вверх, отказы wrong_direction и not_adjacent) + попадание сообщения
в контекст модели.
