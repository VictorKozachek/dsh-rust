---
id: K-037
title: Вертикаль: наряды (WorkOrder) и отчёты (Report) по рёбрам дерева
status: backlog
owner: -
depends: [K-036, K-022]
touches: [crates/dsh-channel, crates/dsh-server]
---

## Цель

ADR-0015 §2–3: менеджер направления ставит наряды оркестраторам дочерних воркспейсов и принимает отчёты;
адресация только по рёбрам дерева.

## Критерии приёмки

- [ ] `WorkOrder {goal, acceptance[], scope, priority, deadline, budget, parent_order}` идемпотентен по `id`.
- [ ] `Report {status: done|partial|blocked|rejected, summary, artifacts, blockers[], usage}` — только вверх, только автору наряда.
- [ ] Валидация рёбер: наряд в воркспейс, не являющийся ребёнком/родителем отправителя → `403 not_adjacent`.
- [ ] `blockers` структурированы: `access` → автоматически `AccessRequest`, `dependency` → ожидание, `policy` → проверка.
- [ ] `deadline` просрочен → `order_overdue` вверх + эскалация на уровень выше.
- [ ] Тест: top-manager → manager@backend → orchestrator@user-service → worker; отчёты возвращаются тем же путём.
