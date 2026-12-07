# Контракт канбана и диспетчеризации DSH → Rust-сервис

Дата: 2026-12-07. Источники читаны только на чтение: `~/projects/dsh-kanban`, `~/projects/dsh-dispatcher`,
`~/projects/deepseek-harness/packages`. Пути — от корня соответствующего репозитория.

## 0. Карта референса

- Протокол ролей/переходов: `dsh-dispatcher/AGENTS.md` (§Роли, §Карточки, §Жизненный цикл, §Параллелизм) и его
  копия в `dsh-kanban/AGENTS.md`; правила роли — `dsh-kanban/.agents/skills/kanban/SKILL.md`.
- Формат карточки: `.kanban/tasks/README.md`; исполняемая правда переходов — `bin/task-move.sh`.
- Сторож/наряды: `dsh-kanban/dsh-kanban/lib/{watcher-core,backlog-notices,stale,index}.js`; отчёты дня —
  `lib/day-report.js` + `bin/checkin.sh`, `bin/checkout.sh`.
- Уже Rust: `dsh-kanban/hub/src/main.rs` (axum + rusqlite); провалы эксплуатации — `.kanban/specs/001.md`.
  Наша цель — `AGENTS.md`, `.kanban/board.md`, `.kanban/cards/K-*.md`, `docs/roadmap.md` (M6).
- `dsh-dispatcher` — копия того же набора плюс `docs/CONCEPT.md`, `relay/`, `dsh-remote/`; скиллов checkin/
  checkout и `bin/checkin.sh`/`bin/checkout.sh` там **нет** (не найдено в `bin/`, `docs/`).

## 1. Модель данных

**Доска** — не сущность, а каталог проекта `.kanban/` (`tasks/`, `specs/`, `.locks/`, `.checkin/`,
`.checkout/`); конфиг `.kanban/board.json`: `{"minTodo": 3}`. Мультидоска — `boards:`/`roots:` в
`dsh-kanban/dsh-kanban/cordis.patch.yml` плюс манифест детей `.kanban/children.json`.

**Колонки/статусы** — 8, канон в двух местах: `COLUMN_IDS` (`watcher-core.js:114`) и `STATUSES`
(`task-move.sh:37`): `backlog | todo | in-progress | in-review | testing | ready | merged | blocked`.
`backlog` — отдельный статус («лог нарезанных задач»), не синоним `todo`; `dropped` есть только в спеке 001,
в коде отсутствует (spec 001, «Статус боевых фиксов»: BOARD.md, archive, board-lock, dropped не заведены).
Нормализация — `STATUS_ALIASES` (`watcher-core.js:124-159`): `wip/doing/в-работе`→`in-progress`,
`code-review/ревью`→`in-review`, `done/готово`→`ready`, `closed/влито`→`merged`, `hold/заблокировано`→
`blocked`; неизвестное молча становится `todo` (spec 001 п.2 — признанный дефект).

**Карточка** — файл `.kanban/tasks/<id>.md`, front matter между первыми `---`. Читаемые поля (`FIELDS`,
`watcher-core.js:100`): `id`, `title`, `status`, `owner`, `role`, `spec`, `updated`, `note`, `branch`,
`worktree`, `tokens`, `since`; пишутся ещё `tokens_<роль>` и сумма `tokens` (`task-move.sh:358-383`).
Смысл: `owner` — id сессии **исполнителя** (`$DSH_SESSION_ID`), ставится при взятии и не меняется; `role` —
роль, держащая карточку сейчас (`worker|reviewer|verifier|dispatcher`); `since` — с какого времени у текущей
роли; `updated` — ISO-8601 UTC, ключ дедупликации нарядов; `branch`/`worktree` — ветка `task/<id>`/
`feature/<id>` и абс. путь дерева.

Тело: `## Задача`, `## Критерии готовности` (`- [ ]`), `## Заметки`, затем **история**: каждый `--note`
дописывает `- <ISO> [<status>]` + текст в 2 пробела (`task-move.sh:404-410`) → `comments[]` (`board-service.js:38-56`).

**Приоритет, `depends`, `touches`** — структурных полей в референсе **нет** (не найдено ни в `FIELDS`, ни в
README карточек, ни в `task-move.sh`). Приоритет = FIFO по `id` (`AGENTS.md:190`: «отдельного приоритета
нет»), «зависимости» — текст в теле (`.kanban/tasks/104.md`: «приоритет P0.9», «Зависимости: #095 (lock),
#100 (BOARD)»). `depends`/`touches` — расширение нашего `AGENTS.md`.

**Спецификация** — `.kanban/specs/<NNN>.md` (номер сквозной с задачами, возможен слаг `001-backlog.md`),
связь полем `spec: "001"`. **Связи**: карточка → `owner` (сессия DSH) → `worktree` (рабочая директория
сессии) → `branch` (куда коммитятся и код, и карточка). Сессия живёт вне доски: id валидируется
`isSessionId`, карта роль→сессия — `.kanban/.watcher-roles.json`, пул — `.kanban/.workers.json` (порядок =
приоритет выдачи).

## 2. Жизненный цикл карточки

Переходы — `allowed_targets()` (`task-move.sh:41-53`); «кто» — по `AGENTS.md` §Роли/§Жизненный цикл:

| Из | В | Инициатор |
|---|---|---|
| `backlog` | `todo` (только с `--owner`) | dispatcher (асайн) или человек из GUI (`task-assign.sh`) |
| `backlog` | `blocked` | dispatcher |
| `todo` | `backlog` (снимает `owner`/`role`) | dispatcher |
| `todo` / `""` | `in-progress` (guard: `owner` == caller) | worker |
| `in-progress` | `in-review` | worker |
| `in-review` | `testing` / `in-progress` (`owner` не меняется, `role`→`worker`) | reviewer |
| `testing` | `ready` / `in-progress` | verifier |
| `ready` | `in-progress` (конфликт слияния) | dispatcher |
| `ready` | `merged` | **только** `bin/task-commit.sh` (merge `--no-ff`) |
| `backlog/todo/in-progress/in-review/testing/ready` | `blocked`; `blocked` → `in-progress` (guard: `owner` == caller) | любая роль / worker |
| любой | тот же статус | перезапись полей (`note`, `owner`, `tokens`) |

Запрещены: `backlog → in-progress` (сначала асайн, иначе наряд не уходит), `merged → *`, `todo → merged`,
`in-progress → testing` (прыжок через ревью). Отказ — код 3 и «разрешено из «…»»; обход — `--force`.

**WIP-лимит**: 3 = `in-progress + in-review + testing` (`AGENTS.md:408`). Скриптами **не проверяется**
(не найдено: `grep` по `bin/*`, `lib/*` — только тексты): держит его dispatcher, четвёртая карточка ждёт в
`todo`. Иной лимит — на агента: одна `in-progress`, `task-assign.sh` отказывает кодом 4 («все заняты,
карточка осталась в backlog»). Замок: `in-progress` берёт `.kanban/.locks/<id>.json` = `{sessionId,
worktree, since, heartbeat}`, уход из `in-progress` снимает; просроченный (`KANBAN_LOCK_TTL_MINUTES`, 720) или
замок мёртвой сессии перехватывается с предупреждением, живой чужой — только `--force`
(`task-move.sh:223-300`).

## 3. Диспетчер

- **Выбор карточки**: `bin/backlog-fill.sh` — пока `todo < minTodo`, берёт `backlog` по возрастанию `id`
  (FIFO) и асайнит; свободен тот, у кого нет `in-progress`; пул — `.kanban/.workers.json`, иначе единственный
  `worker` из `.watcher-roles.json`. Нет свободных или пуст `backlog` → стоп с причиной («нужна нарезка»).
- **Приоритет** — порядок `id` и `minTodo`; **зависимости** машинно не учитываются (не найдено): роль
  видит их текстом и уходит в `blocked`, т.е. зависимость = ручной блокер, а не ребро графа.
- **Блокеры**: `status: blocked` + однострочный `note` («Ждём: <кого/чего>…») + запись в историю. Снятие —
  `blocked → in-progress` исполнителем; карточку без владельца поднимают в два шага. Агрегация — в checkin
  (`section.blocked`) и checkout (`reasons`), т.е. блокер влияет на вердикт дня.
- **Эскалации**: `stale.js` — карточка в `in-progress/in-review/testing` старше `stale.minutes` (120) без
  открытого хода в логе сессии → напоминание роли; нет сессии/лога → эскалация `dispatcher` (kind
  `stale-escalation`, `.kanban/.watcher-stale.json`).
- **Учёт исполнителей**: карта `.kanban/.watcher-roles.json` (переживает рестарт, заполняется по событию
  `agent-preset/selected`; ручной `roles` главнее), пул `.workers.json`, нагрузка = карточки владельца в
  `in-progress + in-review + testing` (`task-assign.sh:285-345`), расход — `tokens_<роль>` (`bin/task-usage.sh`).

## 4. Наряды checkin / checkout

**checkin** (`bin/checkin.sh` → `runCheckin`): читает карточки, ничего не двигает. Секции на доску: «сделано
с прошлого раза» (`merged` с `updated > since`), «в работе» (`in-progress|in-review|testing`), `todo`,
«блокеры» (`blocked` + `note`), «спящие todo (>24ч)». Отчёт — `.kanban/.checkin/<YYYY-MM-DD>.md`, состояние
`{lastCheckinAt}` — `.kanban/.checkin/state.json`; флаги `--board DIR`, `--out`, `--json`.

**Каскад** делает manager-сессия (`skills/checkin/SKILL.md`): наряд оркестраторам, формат ответа фиксирован —
`<компонент> | вчера: … | сегодня: <ID, ID> | блокеры: … | спящие: …`; неответивших отмечают отдельно,
статусы не выдумывают. Подтверждение = ответ + совпадение с фактическим снимком доски (скрипт его не собирает).

**checkout** (`bin/checkout.sh` → `runCheckout`): по умолчанию **пушит** закоммиченные ветки (`--no-push`
отключает), грязные файлы не коммитит. Проверяет `git status --porcelain`, `git rev-list --count @{u}..HEAD`,
`blocked`, «трекер не настроен». Вердикт — точные строки `**МОЖНО ВЫКЛЮЧАТЬ КОМПЬЮТЕР**` либо
`**ВЫКЛЮЧАТЬ ПОКА НЕЛЬЗЯ:** …`; причины: «незакоммичено файлов: N», «незапушенных коммитов: N», «блокеры:
#N …». Отчёт — `.kanban/.checkout/<date>.md`. Каскад (`skills/checkout/SKILL.md`): завершить/зафиксировать,
закоммитить, запушить, синхронизировать карточки с трекером, ответ одной строкой; вердикт — отдельным
сообщением.

## 5. Хранение и согласованность

**Файлы, не БД.** Правда — `.kanban/tasks/*.md` в git; работа идёт в `worktrees/<id>` (карточка живёт в
ветке задачи и приезжает в основной чекаут слиянием). Доска читает основной `.kanban/tasks` +
`worktrees/<id>/.kanban/tasks/<id>.md` (только одноимённую карточку), копии сливает по `updated`, при
равенстве выигрывает worktree (`isNewer`, `board-service.js:94-109`); внешние деревья — манифест
`.kanban/worktrees.json`.

**Атомарность**: поля пишутся через `mktemp` + `chmod` + `mv`, YAML правится построчно, коммит — только
`.kanban/tasks/<id>.md`, сообщение `kanban(<id>): <status>`.

**Согласованность** — две ножки: `owner`-guard в `task-move.sh` и замок `.kanban/.locks/<id>.json`
(heartbeat, TTL, живость сессии по `$DSH_HOME/sessions/*`); гарантия слабая, это признано: «проверки
выдачи — забор, а не замок» (`AGENTS.md:253`). **Конфликты правок**: один писатель на карточку в единицу
времени (`owner` + замок), правки из разных worktree не видны до слияния — расхождение ловится merge'ом либо
слиянием по `updated` при чтении; single-writer замка на всю `.kanban`/BOARD нет (spec 001 п.1).

**Хаб (M0–M3)**: `hub/src/main.rs`, axum + rusqlite, WAL; таблицы `instances(project, instance, user,
last_seen)` и `cards(project, id, rev, payload, assignee, lease_instance, lease_user, lease_until,
updated_at)`; API: `PUT /v1/projects/{p}/cards/{id}` (снимок с `base_rev`, CAS → 409), `GET
/v1/projects/{p}/cards?since=`, `POST …/cards/{id}/claim|release|handoff`, `…/instances/{i}/heartbeat`,
`/readyz|/metrics`; lease TTL `KANBAN_HUB_LEASE_TTL_SECONDS` (1800). Клиент — `lib/sync.js` (конфликт →
`conflicted: true` в `.kanban/.sync/state.json`), Postgres/HA — только план (`distributed-kanban.md`).

## 6. События и уведомления

Потока событий доски **нет** (ни SSE, ни WS, ни внешнего API — spec 001, факт 12). Механика:

- сторож (`index.js`) держит `fs.watch` на `.kanban/tasks` (паузы `debounceMs`/`catchUpMs`), снимает
  **снимок** и сравнивает с предыдущим (`planNotices`, `planAssignmentNotices`);
- дедуп — `<id>:<status>:<updated>` (асайн: `<id>:todo:<updated>:<owner>`) в `.kanban/.watcher-state.json`;
  недоставленное — `.kanban/.watcher-pending.json`, повтор на старте/при появлении роли. Доставка —
  `sessionController.prompt(..., {mode:"queue"})`, т.е. сообщение в сессию с готовой командой
  `bin/task-move.sh <id> …`;
- адресаты: возврат в `in-progress` → `owner`, `in-review` → reviewer, `testing` → verifier, `ready` →
  dispatcher, `todo` с `owner` → этот исполнитель, недобор `todo` → dispatcher;
- хуки DSH: событие `agent-preset/selected` (карта ролей), Remote-службы `kanbanBoard/read`,
  `kanbanCardActions/{assign,unassign}`, `kanbanChildren`; из GUI разрешены только `backlog ↔ todo`;
  утренний «хук дня» — `autostart.js` (`.kanban/autostart.json`: `enabled`, `notBefore`, `oncePerDay`,
  `sessions`, `text`) на холодном старте; диагностика — `/tmp/dsh-kanban-watch.diag.json`.

## 7. Что нужно нашему сервису

**Сущности**: `Board` (root, name, `minTodo`, `wip_limit`, columns), `Card` (id, title, status, owner_session,
role, spec, depends[], touches[], branch, worktree, criteria[], priority, updated, since, tokens по роли),
`CardEvent` (append-only: move/note/assign/claim), `Lease` (card, session, until, heartbeat), `Actor` (session,
role, workspace, preset), `DayReport` (checkin|checkout, date, sections, verdict), `Delivery` (pending-наряд).

**Инварианты** (валидировать на сервере):
1. Таблица переходов §2 — жёсткая; `merged` только через commit/merge-операцию.
2. WIP: `count(in-progress + in-review + testing) ≤ wip_limit` (3) — сейчас не проверяется; у нас отказ с
   кодом `wip_limit`, а не совет.
3. `backlog → todo` требует `owner`; `owner` меняет только владелец либо `force`.
4. Карточка без непустых критериев приёмки не входит в `in-review`.
5. `in-progress` держит ровно один lease (замена `.locks/<id>.json`): TTL + heartbeat + перехват мёртвой
   сессии; `updated` монотонен, история append-only, операции идемпотентны по `Idempotency-Key`.
6. Один `in-progress` на сессию-исполнителя; асайн — только свободному.

**REST (черновик)**: `GET /v1/boards`; `GET /v1/boards/{b}/cards?status=&owner=&updated_after=`; `POST
/v1/boards/{b}/cards`; `GET|PATCH /v1/cards/{id}` (PATCH — всё, кроме status/owner); `POST /v1/cards/{id}/move`
`{to, actor{role,session}, owner?, note?, tokens?, force?}` → 200 | 409 `invalid_transition` | 409 `wip_limit` |
409 `held_by`; `POST /v1/cards/{id}/assign|claim|release|handoff|heartbeat`; `GET /v1/cards/{id}/events`; `GET
/v1/boards/{b}/events?since=seq` (**SSE** — в референсе нет); `GET /v1/boards/{b}/queue` (очередь, нагрузки,
WIP); `POST /v1/day/checkin|checkout`, `GET /v1/day/reports/{date}?kind=`.

**Риски переноса**:
1. **Двойная правда** файл↔БД: пока живы `bin/task-*` и карточки в git, нужен writer-эндпоинт с проекцией в
   файлы либо явный период «файлы read-only», иначе расхождения и потеря заметок (spec 001 п.1,9).
2. **Жёсткий WIP меняет протокол**: сейчас четвёртая карточка ждёт в `todo`; 409 сломает выдачу
   `backlog-fill.sh` — нужен режим «в очередь», а не только отказ.
3. **Идентичность сессии** (`$DSH_SESSION_ID`) приходит извне и не аутентифицируется; без токена guard
   владельца фиктивен.
4. **«Карточка в ветке»** = несколько копий с разными `updated`: нужна миграция со слиянием по `updated`
   (равенство → worktree) и решение, чем становятся `branch`/`worktree` (внешние ссылки).
5. **Наряды без шины** рождаются из diff снимков и теряют переходы внутри `debounceMs`; нужен журнал
   событий и доставка с retry, иначе повторим баг «наряд не дошёл».
6. **Свободный текст вместо структуры**: заметки, приоритет и зависимости живут в теле; вводя `depends`/
   `priority`/`criteria` как поля, надо сохранить чтение старых файлов, иначе скилы и `board.md` разъедутся.
7. **Размытые статусы**: неизвестное молча → `todo`, алиасы (`done`→`ready`, `closed`→`merged`) скрывают
   ошибки — сервис должен отвечать 422, миграцию делать явной.
8. **checkout пушит** по умолчанию (`--no-push` отключает), у нас `git push` — только с разрешения человека
   (`AGENTS.md` п.5): вердикт и пуш — две операции с разными правами.
