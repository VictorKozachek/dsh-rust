---
id: K-036
title: Дерево воркспейсов: parent_id, вложенные пути, наследование политики
status: merged
owner: lead (solo)
depends: [K-013]
touches: [crates/dsh-workspace, crates/dsh-server]
---

## Цель

ADR-0015 §1: воркспейсы образуют дерево, ребёнок лежит внутри родителя, политика только сужается.

## Критерии приёмки

- [ ] `Workspace { parent_id, kind: Project|Direction|Service, path, policy }`; `POST /v1/workspaces {parent_id, path, kind}`.
- [ ] Валидация: канонический путь ребёнка внутри пути родителя (`starts_with`), иначе `400 invalid_nesting`.
- [ ] Глубина ≤ `max_depth` (4); превышение → `400 depth_exceeded`.
- [ ] Эффективная политика = пересечение по цепочке предков; тест: ребёнок не может получить `allow` шире родителя.
- [ ] `GET /v1/workspaces/{id}/tree` — поддерево со статусами сессий.
- [ ] Удаление/архивация только листа; узел с активными потомками — `409 workspace_has_children`.
- [ ] Тест: 3 уровня вложенности, инструмент в ребёнке не видит файлы родителя без capability.

## Итог (2026-12-08)
Крейт `dsh-workspace`: `Workspace { parent_id, kind, path, policy }`, `AddWorkspace`, `WorkspaceStore`
(JSON-состояние с атомарной записью). Проверки: канонический путь внутри родителя, глубина ≤ 4,
уникальность пути (повтор = `created: false`), сужение политики (запись, предел вывода, разрешённые корни),
архивация только листа. `effective_policy` считает пересечение по всей цепочке предков.

API: `POST/GET /v1/workspaces`, `GET /v1/workspaces/{id}` (+ эффективная политика), `GET .../tree`,
`POST .../archive`. Тесты: 8 unit (вложенность, глубина, идемпотентность, сужение/расширение, архив)
+ 3 интеграционных роутера.
