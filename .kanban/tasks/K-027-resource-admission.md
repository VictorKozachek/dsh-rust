---
id: K-027
title: Ресурсные классы, admission control и изоляция сборок
status: backlog
owner: -
depends: [K-010]
touches: [crates/dsh-server, crates/dsh-scheduler]
---

## Цель

ADR-0010: нагрузка делится на классы, допуск решается по состоянию хоста, сборки не идут в интерактивном пуле.

## Критерии приёмки

- [ ] Классы `interactive/build/background/duty` с раздельными пулами и лимитами (`max_concurrent_sessions`, `min_idle_sessions`, `max_parallel_builds`, `host_load_ceiling`).
- [ ] Попытка сборки из интерактивного пула → `build_requires_build_pool` (или автоматический перенос в `Build`).
- [ ] Нагрузочный тест: 22 сессии + 16 сборок на 8 ядрах не дают load > ceiling и не роняют сервис; очередь вместо отказа.
- [ ] Heartbeat прогонов, отмена с причиной освобождает слот только после остановки, GC сирот (процессы/контейнеры/тома).
- [ ] Метрики по классам: `slots_total/used`, `queue_depth`, `wait_p50/p95`, `host_load`, `build_queue_age`.
- [ ] Конфиг с дефолтами из замеров; деградация без удалённого исполнителя видна в метриках.
