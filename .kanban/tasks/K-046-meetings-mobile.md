---
id: K-046
title: Встречи в мобильном клиенте: LiveKit Swift/Kotlin, голос, затем шаринг экрана
status: backlog
owner: -
depends: [K-044, K-018]
touches: [clients/mobile]
---

## Цель

ADR-0018 §M12.2–12.3: мобильный клиент — самый дорогой участник; сначала голос, потом шаринг.

## Критерии приёмки

- [ ] LiveKit Swift SDK (iOS) и Kotlin SDK (Android) обёрнуты в `dsh-client`: вход по токену, mute, выход, имя участника.
- [ ] События SDK (participant joined/left, disconnected) прокидываются в `presence` API.
- [ ] Фоновый звук: поведение описано и протестировано на обеих платформах; обещания соответствуют ограничениям ОС.
- [ ] iOS: Broadcast Upload Extension (ReplayKit) — отдельная цель сборки, инструкция, тест на устройстве.
- [ ] Android: MediaProjection + foreground service, разрешения и обработка отказа.
- [ ] Push-приглашение на встречу — после стабилизации push-уведомлений.
- [ ] Тест: потеря сети на 30 с → автопереподключение без потери аудио; звонок в фоне держится.
