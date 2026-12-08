---
id: K-042
title: Цели: модель, дерево, версии и согласование с человеком
status: backlog
owner: -
depends: [K-025, K-041]
touches: [crates/dsh-goal, crates/dsh-server]
---

## Цель

ADR-0017 §1–3: цель — измеримая сущность с baseline/target/дедлайном/бюджетом, версионируемая,
с явным согласованием человеком.

## Критерии приёмки

- [ ] `Goal {parent, workspace_id, metric, baseline, target, deadline, budget, state}`; дерево целей по воркспейсам.
- [ ] Цель без измеримой метрики и `target` не выходит из `Draft` (`400 goal_not_measurable`).
- [ ] `GoalVersion {version, snapshot, checksum, author, reason}`; любое изменение metric/target/deadline/budget — новая версия с причиной.
- [ ] `submit` → `Proposed`: уведомление человеку по каналам (ADR-0016) + чек-лист (метрика, baseline, срок, бюджет, зависимости, риски).
- [ ] `approve` / `reject` / `request_changes` — только человек (`403 human_only` для агентских токенов); `request_changes` создаёт новую версию.
- [ ] Тест: изменить target без версии невозможно; история версий неизменяема; approve агентским токеном отклонён.
