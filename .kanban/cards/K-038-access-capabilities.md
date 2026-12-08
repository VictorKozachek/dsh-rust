---
id: K-038
title: Межворкспейсный доступ: AccessRequest по вертикали, capability с TTL, анти-спам
status: backlog
owner: -
depends: [K-037, K-028]
touches: [crates/dsh-workspace, crates/dsh-tools]
---

## Цель

ADR-0015 §4–5: доступ к чужому воркспейсу выдаётся по вертикали через LCA и только как capability;
человек получает вопросы лишь в исключительных случаях.

## Критерии приёмки

- [ ] `AccessRequest {target_workspace, paths[], mode, reason, order_id?}`; сервер вычисляет маршрут до LCA и вниз к цели.
- [ ] `Grant {capability_id, paths[], mode, expires_at}`; TTL по умолчанию 1 ч, максимум 24 ч; отзыв `DELETE /v1/capabilities/{id}`.
- [ ] Инструмент вне своего корня требует capability; без неё → `policy_denied{code: "needs_capability"}` (ход продолжается).
- [ ] Детерминированные разрешения: пути, объявленные в политике `shared` (read-only), выдаются без хода агента, мгновенно.
- [ ] Дедуп по `(requester, target, path, mode)` в пределах TTL; батчинг до `max_batch`; лимит 3 эскалации человеку в сутки на менеджера.
- [ ] Таймаут решения 60 с → авто-отказ + событие; глубина хопа > 3 → авто-отказ.
- [ ] Тест: worker@user-service читает файл shared-lib через capability, теряет доступ после TTL, повторный запрос в TTL не создаёт нового (кэш).
- [ ] Тест: 50 одновременных запросов из поддерева → один батч, ноль сообщений человеку.
