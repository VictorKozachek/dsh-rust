---
id: K-029
title: Единый реестр метрик и атрибуция стоимости
status: backlog
owner: -
depends: [K-010, K-025]
touches: [crates/dsh-server]
---

## Цель

ADR-0012 §5–6: один источник чисел с явными определениями, `unknown ≠ 0`, стоимость по карточке/сессии.

## Критерии приёмки

- [ ] `GET /v1/metrics` с полем `definitions` (что входит/исключается в каждом счётчике).
- [ ] Копии worktree/tmp не создают дублей сессий и не влияют на счётчики (тест на 3 копии каталога).
- [ ] Нет данных → `null` + `status: "unknown"`, никогда `0`.
- [ ] Набор: `running/active/idle/dead`, `queued`, `failed_1h`, `gate_aging`, `build_queue`, `p95_turn_latency`, `replay_duration_ms`, `rss_bytes`, `cost_per_task`.
- [ ] `GET /v1/usage?group_by=card|session|workspace&from=&to=` — стоимость из журнальных `usage`.
- [ ] Бюджеты `soft`/`hard`: soft → событие, hard → остановка с записью причины.
