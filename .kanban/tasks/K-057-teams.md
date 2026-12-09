---
id: K-057
title: Команда как сущность: лид-оркестратор, своя доска, приём заявок
status: done
owner: lead (solo)
depends: [K-016, K-042]
touches: [crates/dsh-team, crates/dsh-kanban, crates/dsh-server]
---

## Цель

Работа приходит «в воркспейс», и непонятно, чья это зона, кто рассматривает заявку и кто отвечает.
Ввести команду: лид (сессия с пресетом оркестратора), участники, своя доска и приём заявок.

## Критерии приёмки

- [x] `Team {id, workspace_id, name, lead_session_id, board_id, wip_limit, members[]}`; доска принадлежит команде.
- [x] `board.team_id` в канбане; `POST /v1/teams` создаёт доску и привязывает её к команде.
- [x] Лид — сессия роли `orchestrator`: если не передан, команда подхватывает живую сессию роли.
- [x] `Request {id, team_id, from, title, body, refs, status, card_id, decision_reason, sla_due_ms}`:
      статусы `new → clarify | accepted | rejected`.
- [x] `POST /v1/teams/{id}/requests`, `GET .../requests?open_only=`, `POST .../requests/{rid}/decide`.
- [x] `accept` создаёт карточку в бэклоге доски команды с критериями приёмки и `external_id = request.id`.
- [x] `GET /v1/teams/{id}/status`: карточки по колонкам, всего карточек, открытые заявки.
- [x] Тесты: команда с лидом и доской; заявка → accept → карточка; reject не создаёт карточку; статус.

## Заметки

Дедлок-ловушка снова: методы стора держали мьютекс и вызывали `self.get()`, который лочит повторно.
Правило теперь пишется в доке стора: публичные методы не вызывают публичные методы под блокировкой.
