---
id: K-014
title: Пресеты сессий: версии, применение, создание сессии из пресета
status: merged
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
- [x] Создание сессии из пресета: `POST /v1/sessions {preset_id, preset_version?}` — применяет модель и лимиты.
- [x] Роль-центричные сессии: переиспользование `(workspace, role)` без `force`.
- [x] Библиотека ролевых пресетов (analyst/manager/orchestrator/worker/reviewer/tester) — сидируется при старте.

## Итог этапов 1–2 (2026-12-08)
- Крейт `dsh-preset`: версии, неизменяемость, checksum, валидация; API создания/списка/версий.
- `SessionMeta` получил `workspace_id`, `role`, `title`, `preset_id`, `preset_version`, `archived_at_ms`
  (обратная совместимость через serde-дефолты).
- `POST /v1/sessions` принимает воркспейс, роль, пресет и `force`: живая сессия роли переиспользуется
  (`created: false`), `force` создаёт экземпляр; модель берётся из пресета и фиксируется в заголовке.
- Раннер применяет пресет: температура, лимит токенов, предел шагов — из зафиксированной версии.
- Встроенные ролевые пресеты сидируются при старте демона (идемпотентно), persona + tools_allow.

Тесты: 5 unit пресетов, 16 интеграционных API (переиспользование роли, force, пининг версии, сидирование).
