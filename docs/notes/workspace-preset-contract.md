# Контракт «воркспейс / пресет сессии» по референсному DSH

Источник (read-only): `/Users/victor/projects/deepseek-harness/packages/` — `workspace/workspace`, `api/workspace-controller`,
`api/session-controller`, `api/gateway`, `preset/agent-presets`, `preset/persona`, `core/system-prompt`,
`context/agent-instructions`, `interaction/permission-presets`, `settings/settings`, `boot/app-boot`, `bundle/base`,
`sandbox/sandbox-policy`, `core/session`. Пути ниже — от корня этого чекаута.

## 1. Воркспейс

**Идентичность.** `WorkspaceId = Branded<'WorkspaceId'>` — сгенерированный uuid, **не путь** (путь нормализуется,
якорь ссылки должен быть стабилен; `workspace/workspace/src/types.ts`). Поля `Workspace`: `id`, `path` (`fs.realpath`
при создании, дальше не переписывается, даже если каталог исчез), `title` (default `basename(path)`, дубликаты
разрешены), `createdAt`, `updatedAt` (ISO-8601), `sessionIds` (ручной порядок, новая сессия — в начало); методы
`setTitle`, `attachSession`, `insertSessionBefore`, `detachSession`, `status(): 'ok' | 'missing-dir'`.
Уникальность — по канону `realpathNormalize` (`src/paths.ts`): симлинк на занятый каталог коллизирует.

**Хранение.** `workspaceDomainSpec = defineDomain({ name: 'workspace', version: 2, tables: { workspaces }, global })`
(`src/spec.ts`). Durable-запись `workspaceRecord = { path, title, sessionIds, createdAt, updatedAt }`; глобальное
состояние `workspaceDomainState = { initialized, workspaceIds, archivedSessionIds, pendingMutation? }`. `workspaceIds` —
авторитетный порядок; `archivedSessionIds` — глобальный (не per-workspace) набор скрытых сессий, архив сохраняет слот в
`sessionIds`. Create/delete пишут маркер `pendingMutation { operation, workspaceId }` до расхождения пары record/order и
восстанавливаются на старте (`recoverPendingMutation`); записи сериализованы цепочкой `enqueueOperation`.

**Привязка сессий.** Членство = id в `sessionIds` **и** канонический `SessionHeader.cwd == workspace.path`
(`entity.ts: attachSession`). `sessionIds` фильтруется на чтение по живому индексу header-cwd, следующая мутация
вычищает отфильтрованное навсегда. Одна сессия — не больше одного воркспейса: `validateStoredState` падает при
двойном учёте; README пакета: «A session can only belong to one project». Сессия без `cwd` или с исчезнувшим
каталогом не привязывается и остаётся безгрупповой; `cwd` сессии неизменяем (persistence: «already persisted at a
different cwd»).

**Что per-workspace:** только группировка — `path`, `title`, позиция в `workspaceIds`, учёт сессий. **Не хранится**
per-workspace: настройки, память, доска, инструменты, sandbox-политика. Проверял: `settings/settings/src/*` — настройки
глобальны (namespaces в одном документе `$DSH_HOME`, workspace-скоупа нет); пакетов memory/kanban/board в `packages/`
нет (`find -name "*memor*"`, `ls -d */ | grep -i "mem|kanban|board"` — пусто); инструменты и персона приходят из
пресета (per-session); sandbox-режим — глобальный дефолт + сессионный override (`sandbox/sandbox-policy`: «workspace
root» сессии, событие `sandbox/mode` в логе).

**Добавление.** `WorkspaceController.create` (`api/workspace-controller/src/commands.ts`), Remote `workspace/create`,
тело `WorkspaceCreateRequest { path }` (title в v2 не принимается), ответ
`WorkspaceCreateValue { workspace: WorkspaceView, created: boolean }`. Идемпотентно: сначала
`workspaceRegistry.resolveByPath(path)`, при совпадении канона — существующая запись с `created: false`; иначе
`registry.create(path)` → `realpath`, `stat().isDirectory()`, запись в начало `workspaceIds`. Ошибки:
`workspace/invalid-path` (нет пути / не каталог), `gateway/bad-request`. Rename отдельно: `workspace/rename
{ workspaceId, title }` → `workspace/name-conflict` (уникальность title держит API-слой, слой записи дубликаты
разрешает). Методы контроллера: `create`, `rename`, `delete`, `insertBefore`, `insertSessionBefore`,
`archiveSession`, stream `follow`; `WorkspaceView { workspaceId, path, title, sessionIds, createdAt, updatedAt }`
(`src/types.ts`).

**Переключение.** «Активного воркспейса» в ядре нет — это состояние клиента. Сервер даёт `follow()` (поток): baseline
`{ items, archivedSessionIds }`, затем инкременты `upsert | remove | order | archived`; переподключение начинает новую
генерацию с новым baseline (durable-курсора нет). Порядок — `insertBefore { workspaceId, beforeWorkspaceId? }`.
`delete` снимает только регистрацию: каталог и логи сессий остаются, сессии становятся безгрупповыми.

## 2. Пресеты сессии

**1) Agent preset (главный).** Каталог с композицией `agent.cordis.yml` (`COMPOSITION_FILE`) и необязательными
метаданными `preset.yml` (`METADATA_FILE`: `name?`, `description?`, `order?`) —
`preset/agent-presets/src/{discovery,metadata}.ts`. `id` = имя каталога, `PRESET_ID = /^[a-z0-9][a-z0-9-]*$/` (это
граница containment: id становится сегментом пути). Тип `AgentPreset { id, trust: 'system' | 'user', path, name?,
description?, order?, broken? }` (`src/preset.ts`); клиентская строка `AgentPresetRow { id, trust, isDefault, name?,
description?, broken? }`, роспись `AgentPresetRoster { presets, authorable }` (`src/types.ts`). Корни (`Config`):
`default` (обязателен), `roots: PresetRoot[] { path, trust }`, `includeShippedRoot` (по умолчанию `true`; шипнутые
идут первыми и выигрывают дубликат id), `includeUserRoot` (`true`, `$DSH_HOME/.agent-presets` последним). Шипнутые:
`presets/{minimal,standard,cordis,ptc}`.

Состав пресета — не фиксированная схема полей, а **список plugin-строк Cordis**, задающих инструменты, секции
промпта, скилы и персону. Пример (`presets/cordis/agent.cordis.yml`): `- id: persona, name:
'@deepseek-ai/dsh-persona', config: { text, complete?, includeRuntimeContext? }`; `- id: agent-instructions, name:
'@deepseek-ai/dsh-agent-instructions', config: { maxBytes: 65536 }`; далее строки инструментов и shell.

**2) Persona.** Отдельный ряд внутри пресета (`preset/persona/src/index.ts`): `Config { text, complete?: false,
includeRuntimeContext?: true }`. Регистрирует секцию `PERSONA_SECTION = 'deployment:persona'` (order 0) в скоупе
агента и **затеняет** deployment-персону; `complete: true` оставляет её единственной секцией;
`includeRuntimeContext: false` глушит все runtime-context вклады скоупа. Вне agent-scope ряд падает (у глобальной
персоны уже есть владелец).

**3) Permission preset.** `interaction/permission-presets/src/index.ts`: `PresetSpec { sandbox: SandboxMode,
approval: ApprovalPolicy, name?, description? }`, таблица `config.presets` (по умолчанию `workspace-write` =
workspace-write+ask, `danger-full-access` = danger-full-access+never), дефолт `config.defaultPreset` либо выводится
из скомпонованных значений. Настройка — namespace `permission`, поле `defaultPreset`; применяется на
`session/created` в `pinInitialPermission` через события `permission/preset`, `sandbox/mode`, `approval/policy`.
В отличие от agent preset **переключается на ходу** (`/permission`, `set()`); несводимая комбинация читается как
производный `custom` (только показ). Seeded/возобновлённые сессии сохраняют свои значения.

**4) Model presets — не найдено.** Искал в `core/agent-default-model`, `api/session-controller`,
`docs/subsystems`. Есть только настройки `agent-default-model` `{ provider, model, reasoningEffort? }` и
сессионный выбор: событие `model/selection`, `session/selectModel`, `SessionSelectModelRequest`.

**Применение при создании.** `SessionCreateRequest { workspaceId?, cwd?, sessionId?, agentPreset? }` →
`cwd = workspace.path ?? request.cwd ?? process.cwd()` (`workspaceId` и `cwd` вместе — `gateway/bad-request`) →
`agents.ensureSession(sessionId, cwd, checkPersistedIdentity, agentPreset)` → `composeAgent`: `presets.resolve(presetId ??
defaultId)` (неизвестный id → `agent-preset/not-found`, битый → `agent-preset/invalid`) → `presets.mount(agentCtx,
resolvedId)` в `setup` агента **до публикации**, поэтому отказ композиции откатывает создание целиком. id попадает в
durable `SessionHeader.agentPreset` (`core/session/src/types.ts`, deep-frozen: создание — факт), ответ
`SessionCreateValue { sessionId, agentPreset? }`; затем `attachSession` (ошибка → `session/workspace-attach-failed`).

**Изменение после старта.** Только пока сессия «пустая» (ни одного turn): `agentPresets.select`, иначе
`agent-preset/locked` (`turnBoundary.openTurnStartSeq !== null || lastTurn > 0`). Смена = re-link скоупа
(`recompose` + `bindScopeParent`) + событие `agent-preset/selected` в лог; реконструкция идёт через
SessionProjection `agentPreset` (init из header, apply событий), не из header. Дети наследуют композицию родителя
(`composeFrom`) без повторного резолва по id.

**Версионирование.** Semver-версий нет — **не найдено**. «Версия» пресета = файл на диске + штамп `CompositionStamp
{ mtimeMs, size }`: правка запускает новую генерацию standing-mount для **новых** сессий, уже стартовавшие остаются на
своей генерации (старая живёт до teardown процесса). Durable-идентичность сессии — только `agentPreset: string`.

## 3. Системный промпт

`core/system-prompt/src/index.ts`. Провайдеры — слои: `PromptSection { name, order, text | (ctx) => string, complete? }`,
`PromptContext { name, order, text | provider }`, `systemPrompt.tools(provider)`, `systemPrompt.variable(name,
provider)`. Регистрация через `ctx.systemPrompt.section/context/tools/variable` в скоупе вызывающего; scoped-слой
**затеняет** глобальный по имени, дубликат внутри слоя бросает (`NamedEntries`), равные order сортируются по имени
(code-unit).

Порядок секций `SECTION_ORDERS`: `HARNESS_IDENTITY -1000`, `HARNESS_SOURCE -900`, `WEB_SURFACE -800`,
`DEPLOYMENT_PERSONA 0`, `PLAN_POLICY 500`, `TEAM_POLICY 600`, `PTC_ONLY 800`, `FILE_REFERENCE 900`, `TOOL_BASH 1000`
… `TOOL_REPORT 2900`, `TOOLS_SDK 5000`, `DELIVERABLE_FILE_REFERENCES 9000`, `STRUCTURED_OUTPUT 9900`. Контексты
`CONTEXT_ORDERS`: `SANDBOX_POLICY 110`, `APPROVAL_POLICY 115`, `SUBAGENT_DELEGATION 120`. Deployment-персона —
конфиг самого ряда `system-prompt` (`Config { includeHarnessIdentity?, includeRuntimeContext?, persona?, toolOrder? }`),
harness-идентичность — фиксированная секция `harness:identity`.

`assemble(context)` строит `PromptAssembly { sections, contexts, tools, variables }`: переменные скоупа перекрывают
глобальные (дальний слой первым), секции/контексты сливаются по имени, затем waterfall `system-prompt/assemble`
(возвращённое значение авторитетно), после чего `complete`-секция восстанавливается как единственная. Инструменты:
провайдер возвращает `ToolProviderResult { schemas: ToolSchema[], knownNames? }`, схемы `{ name, description,
parameters }` клонируются (`structuredClone`), затем `orderTools(collected, toolOrder, knownNames)` — порядок из
`config.toolOrder` с обязательным маркером `TOOL_ORDER_REST = '<unlisted-tools>'`, остальные сортируются
лексикографически, неизвестное имя в `toolOrder` валится на сборке.

Рендер: `renderPrompt` — строгая интерполяция `{{variable}}` (`VARIABLE_NAME = /^[a-z][a-z0-9_]*$/`), неизвестная или
`undefined` переменная бросает, пустые секции выбрасываются, склейка пустой строкой. Runtime-context — отдельный
durable user-role снимок `renderContextSnapshot` с заголовком `Current runtime context. This snapshot supersedes
earlier runtime-context snapshots.`; `suppressRuntimeContext()` гасит все контексты скоупа (all-or-nothing).

**Инструкции воркспейса (AGENTS.md и аналоги)** — не секция промпта, а пакет `context/agent-instructions`: baseline и
обновления вставляются sourced `user/message` событиями в `<system-reminder>`-обрамлении, поэтому реплеятся, компактятся
и возобновляются как история. Состав: user-global `$DSH_HOME/AGENTS.md`, затем цепочка проекта от корня (маркер `.git`)
вниз до `cwd`, широкое → конкретное; кандидаты `['AGENTS.md','CLAUDE.md']` + оверлеи `['AGENTS.local.md',
'CLAUDE.local.md']`, дубликаты по содержимому схлопываются; бюджет `maxBytes` (в base и шипнутых пресетах 65536), при
переполнении первыми отбрасываются широкие файлы; обновление — по успешным `read`/`write`/`edit`, watcher-а нет.

## 4. Профили и бандлы (не путать с пресетами)

**Профиль** — поверхность приложения: `$DSH_HOME/profiles/<name>` с `package.json` → `dsh.profile { bundles: string[],
patchReload: 'live' | 'startup' }` и своим `cordis.patch.yml` (`boot/app-boot/src/profile.ts`). Шаблоны: `web = [base,
web-app]` (live), `acp`/`headless`/`sdk` = `[base, <mode>]` (startup), `sdk-minimal = [sdk-minimal]` (standalone).

**Бандл** — статический патч-документ: `dsh.bundle { patch: './cordis.patch.yml' }`; `bundle/base/cordis.patch.yml` —
один `insert`-список строк над пустым корнем (модель, инструменты, durable-сессии, дефолтная политика разрешений). Слои:
base → mode-бандл → профильный `cordis.patch.yml` → домашний `cordis.patch.yml` (последний выигрывает по id строки);
патч **заменяет всю** `config` строки, не мержит; `!!js` вычисляется на бут; при `patchReload: startup` нужен рестарт.

Отличие от пресета: профиль/бандл — композиция **процесса** (host plane: реестры, сервисы, sandbox, модель, web-сервер),
задаётся до старта; пресет — композиция **одной сессии** (tools/prompt/skills/persona), монтируется поверх глобального
слоя в рантайме. **В v1 нужны** agent preset (id, роспись, `broken`) и permission preset (таблица + `defaultPreset`);
профили/бандлы — лишь read-only инвентарь boot-конфига, переключать их по API не надо; authoring — отложить.

## 5. Предложение для Rust-сервиса

**Модель данных** (лишнего из DSH не тащим):

| Тип | Поля |
|---|---|
| `Workspace` | `id: Uuid`, `path: String` (канон, unique), `title: String`, `created_at`, `updated_at`, `session_ids: Vec<SessionId>` |
| `Preset` | `id: String` (`^[a-z0-9][a-z0-9-]*$`), `kind: Agent \| Permission`, `trust: System \| User`, `name`, `description`, `broken: Option<String>`, `source: PathBuf`, `stamp: Option<(i64, u64)>` |
| `SessionPresetRef` | `agent_preset: Option<String>` (неизменяем после первого turn), `permission_preset: Option<String>` (изменяем) |
| `Session` | `id`, `workspace_id: Option<Uuid>`, `cwd: PathBuf` (immutable), `preset: SessionPresetRef`, `created_at` |

**REST:**

| Метод | Путь | Тело → ответ | Ошибки |
|---|---|---|---|
| `POST` | `/v1/workspaces` | `{ "path": "…", "title"?: "…" }` → `200/201 { workspace, created }` | `400 workspace/invalid-path`, `409 name-conflict` |
| `GET` | `/v1/workspaces` | → `{ items: [Workspace] }` (порядок = позиция) | — |
| `PATCH` | `/v1/workspaces/{id}` | `{ "title": "…" }` → `{ workspace }` | `404 workspace/not-found`, `409 name-conflict`, `400` пустой title |
| `DELETE` | `/v1/workspaces/{id}` | → `{ deleted: true }` | `404 workspace/not-found` |
| `POST` | `/v1/workspaces/{id}/sessions` | `{ "session_id": "…" }` → `{ workspace }` | `404`, `409 session/cwd-mismatch` |
| `GET` | `/v1/presets?kind=agent` | → `{ presets: [Preset], authorable: bool }` | — |
| `POST` | `/v1/sessions` | `{ workspace_id?, cwd?, agent_preset?, permission_preset? }` → `201 { session_id, agent_preset, cwd }` | `400 gateway/bad-request` (оба поля), `404 workspace/not-found` / `agent-preset/not-found`, `422 agent-preset/invalid`, `409 session/workspace-attach-failed` |
| `PATCH` | `/v1/sessions/{id}/preset` | `{ "agent_preset": "…" }` → `{ agent_preset }` | `409 agent-preset/locked` (есть turn), `404`, `422` |

Коды — из DSH-словаря (`workspace/*`, `session/*`, `agent-preset/*`, `gateway/bad-request`): `not-found → 404`,
`invalid-path|bad-request → 400`, `invalid → 422`, `name-conflict|locked|move-invalid|cwd-mismatch → 409`.

**Инварианты.** I1 `path` — `realpath`-канон, unique по строке. I2 сессия в ≤1 воркспейсе, членство = `session.cwd ==
workspace.path` (проверять при attach, не доверять телу). I3 `POST /workspaces` идемпотентен по канону и возвращает
`created`. I4 `session.cwd` неизменяем после создания. I5 `agent_preset` резолвится до записи и после первого turn не
меняется. I6 id пресета — `^[a-z0-9][a-z0-9-]*$` (иначе path traversal). I7 `DELETE /workspaces` не удаляет ни каталог,
ни сессии. I8 удаление пресета не ломает уже запущенные на нём сессии.

**Риски.** R1 TOCTOU: между `realpath` и `stat` каталог может исчезнуть или стать симлинком — канонизировать один раз и
хранить, `status` считать отдельно. R2 Файлы пресетов меняются под работающей сессией: нужен штамп (`mtime+size`) и
фиксация поколения на сессию, иначе рестарт даст другую композицию. R3 `agentPreset` в header и проекции могут
расходиться (смена до первого turn) — читать одно поле, писать оба. R4 Sandbox-политика не per-workspace:
пользователь ждёт «политику на проект», получает глобальный дефолт + сессионный override. R5 Нет версий пресета —
прогон невоспроизводим после правки файла; нужен хотя бы хеш композиции в сессии. R6 AGENTS.md читается с диска при
создании сессии: правка меняет промпт без смены пресета, большой файл режется бюджетом. R7 Пресет = доверие уровня
shell (его строки исполняют код): user-пресеты нельзя давать недоверенным пользователям. R8 `follow()` не имеет
durable-курсора: для REST-клиента нужен snapshot + `updated_at`/ETag и явная семантика переподключения.
