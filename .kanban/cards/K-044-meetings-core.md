---
id: K-044
title: Встречи: комнаты, JWT для Jitsi, присутствие и события
status: backlog
owner: -
depends: [K-010, K-041]
touches: [crates/dsh-meeting, crates/dsh-server]
---

## Цель

ADR-0018: наш сервис владеет комнатами, токенами, приглашениями и присутствием; медиа — self-hosted Jitsi.

## Критерии приёмки

- [ ] `POST /v1/meetings {purpose, session_id?, participants[], ttl_secs}` → `{meeting_id, join_url, tokens[]}`; имя комнаты `dsh-<purpose>-<ulid>` (не пользовательский ввод).
- [ ] JWT для `jitsi-meet-tokens`: `aud=jitsi`, `iss=<app_id>`, `sub=<domain>`, `room`, `context.user{name,email?,avatar?}`, `moderator`, `exp`; секрет — только в credentials-слое.
- [ ] TTL: `exp` токена + запись в реестре встреч; принудительное завершение через Jicofo API, если включён, иначе закрытие токенов + `meeting.ended`.
- [ ] Присутствие: `POST /v1/meetings/{id}/presence {identity, joined|left}` (веб дублирует из External API, мобильный SDK — через `dsh-client`).
- [ ] События `meeting.created|joined|left|ended` в шину; по завершении — `meeting {duration, participants}` в журнал сессии (без медиа).
- [ ] Приглашение по каналам ADR-0016 (email/dsh-remote/UI) со ссылкой и TTL; отзыв ссылки.
- [ ] Health: `GET /v1/health` отражает Jitsi как компонент (Prosody/Jicofo/JVB); проверка — синтетическая комната и подключение, а не ping порта.
- [ ] Тест: без валидного JWT вход отклоняется; истёкший токен не пускает; комната закрывается по TTL.
