---
id: K-042
title: Цели: модель, дерево, версии и согласование с человеком
status: merged
owner: lead (solo)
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

## Итог (2026-12-08)
Крейт `dsh-goal` (SQLite): цель с версиями формулировки, утверждением конкретной версии, статусами
`draft → proposed → approved → started → paused → done`, планом шагов и отметкой выполнения.
Ключевое правило: правка формулировки **не меняет утверждённую версию** — работа идёт по той, что утверждена,
пока не утвердят новую. Старт без утверждения запрещён.
API: POST/GET /v1/goals, /versions, /approve, /start («ПОЕХАЛИ»), /pause, /complete, /plan, /plan/{n}/complete.
Тесты: 4 unit (старт только после утверждения, пининг версии, план и завершение, список по воркспейсу)
+ интеграционный жизненный цикл цели через API.
