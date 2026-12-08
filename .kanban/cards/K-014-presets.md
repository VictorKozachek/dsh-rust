---
id: K-014
title: Пресеты сессий: версии, применение, создание сессии из пресета
status: in-progress
owner: lead (solo)
depends: [K-013]
touches: [crates/dsh-preset, crates/dsh-server]
---

## Цель

Версионируемый снимок параметров сессии (модель, инструменты, лимиты, персона); сессия фиксирует
`(preset_id, version)` и работает с ним до конца жизни (ADR-0005 §2).

## Критерии приёмки

- [x] `PresetSpec { model, temperature, max_tokens, max_steps, tools_allow, tools_deny, persona }`.
- [x] `PresetVersion { version, spec, checksum, created_at }`; правка = новая версия, старая неизменяема.
- [x] Хранение `presets/<id>/meta.json` + `vNNNNNN.json`, атомарная запись.
- [x] API: `POST/GET /v1/presets`, `POST /v1/presets/{id}/versions`, `GET /v1/presets/{id}/versions/{v}`.
- [ ] Создание сессии из пресета: `POST /v1/sessions {preset_id, preset_version?}` — применяет модель и лимиты.
- [ ] Роль-центричные сессии: переиспользование `(workspace, role)` без `force`.
- [ ] Библиотека ролевых пресетов (analyst/manager/orchestrator/worker/reviewer/tester) — K-023.

## Итог этапа 1 (2026-12-08)
Крейт `dsh-preset` + API + тесты (версии, неизменяемость, checksum, валидация, 404).
