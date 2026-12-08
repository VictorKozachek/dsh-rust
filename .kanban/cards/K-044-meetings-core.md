---
id: K-044
title: Встречи: комнаты, токены, приглашения и события (интеграция LiveKit)
status: backlog
owner: -
depends: [K-010, K-041]
touches: [crates/dsh-meeting, crates/dsh-server]
---

## Цель

ADR-0018: наш сервис владеет комнатами, токенами, приглашениями и событиями; медиа — внешний LiveKit.

## Критерии приёмки

- [ ] `POST /v1/meetings {purpose, session_id?, participants[], ttl_secs}` → `{meeting_id, join_url, tokens[]}`.
- [ ] JWT: room/identity/grants (`canPublish`, `canSubscribe`, `canPublishSources` для шаринга), TTL, подпись секретом из credentials (не в конфиге).
- [ ] TTL комнаты по умолчанию 1 ч; завершение после последнего участника + grace; мусорных комнат не остаётся.
- [ ] Публичных комнат нет: join только по токену на конкретного участника; отзыв токена/комнаты.
- [ ] Webhook медиасервера → события `meeting.created|joined|left|ended` в шину; запись `meeting` в журнал сессии (без медиа).
- [ ] Приглашение человеку — по каналам ADR-0016 (email/dsh-remote/UI) со ссылкой и сроком.
- [ ] Health: `GET /v1/health` отражает медиасервер как компонент; проверка = реальное подключение, а не ping порта.
- [ ] Тест: токен без прав на publish не может вещать; истёкший токен отклоняется; комната закрывается по TTL.
