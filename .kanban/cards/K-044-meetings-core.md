---
id: K-044
title: Встречи: комнаты, токены LiveKit, приглашения и вебхуки присутствия
status: backlog
owner: -
depends: [K-010, K-041]
touches: [crates/dsh-meeting, crates/dsh-server]
---

## Цель

ADR-0018: наш сервис владеет комнатами, токенами, приглашениями и присутствием; медиа — внешний LiveKit.
Реализация — через трейт `MediaAdapter` (чтобы смена платформы не трогала протокол).

## Критерии приёмки

- [ ] `POST /v1/meetings {purpose, session_id?, participants[], ttl_secs}` → `{meeting_id, join_url, tokens[]}`.
- [ ] Имя комнаты `dsh-<purpose>-<ulid>`; `MediaAdapter { create_room, issue_token, close_room, health }`.
- [ ] JWT LiveKit: `roomJoin`, `room`, `canPublish`, `canSubscribe`, `canPublishSources` (`screen_share|camera|microphone`), `ttl`; роли publisher/viewer; `api_key`/`api_secret` только в credentials.
- [ ] TTL: срок токена + `departure_timeout`; реестр встреч закрывает комнату; пустые комнаты не копятся.
- [ ] Вебхуки LiveKit (`room_started`, `room_finished`, `participant_joined`, `participant_left`) с проверкой подписи; клиентский fallback `POST /v1/meetings/{id}/presence`.
- [ ] События `meeting.created|joined|left|ended`; по завершении — `meeting {duration, participants}` в журнал сессии (без медиа).
- [ ] Приглашение по каналам ADR-0016 (email/dsh-remote/UI) со ссылкой и TTL; отзыв ссылки.
- [ ] Health: `GET /v1/health` отражает LiveKit; проверка = синтетическая комната и реальное подключение, а не ping порта.
- [ ] Тест: истёкший токен не пускает; viewer не может публиковать; комната закрывается по TTL.
