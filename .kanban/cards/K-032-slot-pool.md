---
id: K-032
title: Пул слотов и планировщик с watermark'ами (min/max active)
status: backlog
owner: -
depends: [K-025, K-027]
touches: [crates/dsh-scheduler, crates/dsh-server]
---

## Цель

ADR-0013 §1–3: слоты как стабильные идентичности, очередь работы как единственный источник, проактивный
claim, масштабирование по нижнему/верхнему порогу вместо ручных запусков.

## Критерии приёмки

- [ ] `Slot = (workspace, role, index)`, имя стабильно, `generation` растёт при рестарте; реестр хранит слоты, не прогоны.
- [ ] `pool.min_active` (2/роль), `pool.max_active` (min(8, cores)/роль), `pool.max_total` (12), `queue.max_depth` (200) — конфиг.
- [ ] Scale-up: `queue > 0 && active < min` → до `min` сразу; далее по одному за `scale_up_interval` (10 с), но не выше `max` и не при `host_load > ceiling`.
- [ ] Scale-down: `queue == 0 && active > min` → гасить idle по одному за `scale_down_interval` (60 с).
- [ ] `active == max` → новых не поднимать, работа ждёт с видимой позицией; `queue > max_depth` → `429 queue_full` + `retry_after_ms`.
- [ ] Проактивность: завершивший работу слот немедленно получает следующий элемент; `idle_slots_with_queue` > 30 с → алерт.
- [ ] Тест: 100 карточек в очереди, `max_active=4` → ровно 4 работают, 96 ждут, ни одной новой сессии сверх 4.
- [ ] Тест: нагрузка на host > ceiling → новые слоты не поднимаются, причина в метриках.
