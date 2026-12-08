---
id: K-036
title: Дерево воркспейсов: parent_id, вложенные пути, наследование политики
status: backlog
owner: -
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
