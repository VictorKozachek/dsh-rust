---
id: K-045
title: Встречи в веб/десктоп-клиенте через Jitsi External API
status: backlog
owner: -
depends: [K-044, K-017]
touches: [clients/web, clients/desktop]
---

## Цель

ADR-0018 §M12.1: показать демо человеку из браузера/десктопа: голос + шаринг экрана на Jitsi.

## Критерии приёмки

- [ ] Кнопка «Показать демо» у сессии/проекта создаёт встречу и ссылку-приглашение.
- [ ] Встраивание через Jitsi Meet External API (iframe + `external_api.js`), конфиг `configOverwrite`/`interfaceConfigOverwrite` под наш экран.
- [ ] Голос, mute, выбор устройств; шаринг экрана/окна — штатный UI Jitsi.
- [ ] События `participantJoined`/`participantLeft`/`videoConferenceLeft` → наш `presence` API.
- [ ] Состояние «медиасервер недоступен» показывается рядом, не блокируя остальной UI.
- [ ] Тест вручную: два участника, голос + шаринг, разрыв сети → переподключение Jitsi.
