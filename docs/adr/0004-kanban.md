# ADR-0004: подсистема канбана

- Статус: accepted
- Дата: 2026-12-07
- Основание: `docs/notes/kanban-contract.md` (разбор `dsh-kanban`, `dsh-dispatcher`, KANBAN.md).

## Контекст

В экосистеме DSH канбан — это каталог `.kanban/` в проекте: карточки как markdown с front matter в git,
чтение сливает копии из worktree по `updated`, статусов 8, переходы заданы в shell-скрипте, WIP-лимит 3
никем программно не проверяется (держит диспетчер), зависимостей и приоритетов структурно нет (текст в теле),
событий и API у доски нет. checkin/checkout — bash-скрипты, отчёты — markdown-файлы.

Для сервиса это неприемлемо: доска должна быть доступна всем клиентам, изменения — приходить потоком,
инварианты — проверяться на сервере, а не «держаться договорённостью».

## Решение

### 1. Канбан — сущность сервиса, git — экспорт

Доска, карточки и их история живут в БД (`dsh-kanban`), а не в рабочем дереве. Markdown-представление
(`.kanban/board.md`, карточки) — **проекция для git и ревью**, генерируется сервисом по запросу
(`GET /v1/boards/{id}/export?format=markdown`) и импортируется при миграции (`dsh kanban import`).
Это снимает главную проблему референса: конфликты правок между worktree.

### 2. Модель

```sql
boards(id, workspace_id, name, wip_limit INTEGER DEFAULT 3, created_at, updated_at)
columns(id, board_id, key, title, position)              -- backlog|ready|in-progress|review|done|blocked
cards(id, board_id, column_key, position, title, description,
      owner, priority INTEGER, version INTEGER,          -- optimistic concurrency (If-Match)
      session_id, branch, worktree,
      created_at, updated_at, archived_at)
card_deps(card_id, depends_on_card_id)                    -- DAG, цикл запрещён
card_touches(card_id, path)                               -- зоны файлов
card_acceptance(card_id, position, text, done)            -- критерии приёмки, чек-лист
card_events(seq, card_id, board_id, type, actor, payload, created_at)  -- журнал, источник SSE
```

Колонки: `backlog → ready → in-progress → review → done`, плюс `blocked` как боковая колонка
(вход из любой, выход — обратно в предыдущую). Восемь статусов референса сведены к шести:
`todo` = `ready`, `testing` = часть `review`, `merged` = `done` + поле `branch/merge_commit`.

### 3. Инварианты проверяются сервером

- **WIP-лимит**: переход в `in-progress` или `review` отклоняется (409 `wip_limit`), если
  `in-progress + review >= wip_limit`. Проверка и запись — в одной транзакции (`BEGIN IMMEDIATE`).
- **Переходы**: только по таблице разрешённых переходов; `done` — только с закрытыми критериями приёмки,
  заполненным `owner` и `branch`; `blocked` требует `reason` в payload события.
- **Критерии приёмки**: карточка без критериев не может войти в `review` (400 `acceptance_required`).
- **Зависимости**: карточка не входит в `ready`, пока есть незакрытые `depends_on`; цикл в DAG невозможен
  (проверка при вставке).
- **Один владелец**: карточка в `in-progress` имеет ровно один `owner`; смена владельца — событие `handoff`.
- **Версия**: `PATCH` требует `If-Match: <version>`; конфликт — 409 `version_conflict` с текущей версией.

### 4. Диспетчеризация — на сервере, а не скриптом

Эндпоинт `POST /v1/boards/{id}/claim` (аналог CAS-хаба из `dsh-dispatcher/hub`): сервер выбирает карточку
по правилу «сначала `ready` без блокеров, затем по приоритету, затем FIFO по id», атомарно ставит
`owner` + `in-progress`, возвращает карточку или `204`. Это делает выбор детерминированным и одинаковым
для всех клиентов; «кто первый встал» решается транзакцией, а не порядком запуска агентов.

Сторож застоя: карточка в `in-progress` без событий дольше N часов → событие `card.stalled` и эскалация
в поток доски; авто-действий нет.

### 5. Наряды checkin/checkout

- `POST /v1/boards/{id}/checkin` — создаёт наряд: для каждой карточки в работе «что сделано/что берётся/блокеры»,
  рассылается сессиям-владельцам как `turn` с фиксированным форматом ответа; ответы собираются в отчёт
  `.kanban/.checkin/<date>.md` (рендер сервисом).
- `POST /v1/boards/{id}/checkout` — проверяет: нет `in-progress`, нет незакоммиченных изменений (по данным
  агента-владельца), нет расхождений с трекером, нет блокеров → вердикт `ok` / `blocked: [...]`.
- Вердикт — структурированный (`{verdict: "ok"|"blocked", reasons: [...]}`), текст отчёта — рендер из него.
  Так «можно выключать компьютер» перестаёт быть мнением в прозе.

### 6. События и API

- `GET /v1/boards/{id}/events?since=` — SSE-поток `card.created|card.updated|card.moved|card.claimed|
  card.handoff|card.stalled|board.updated`, `seq` монотонный на доску (та же механика, что в журнале сессий).
- Прочие: `GET/POST /v1/boards`, `GET /v1/boards/{id}`, `POST /v1/boards/{id}/cards`, `PATCH /v1/cards/{id}`,
  `POST /v1/cards/{id}/move`, `POST /v1/cards/{id}/block`, `POST /v1/cards/{id}/link-session`.
- Связь с сессией: `card.session_id` — сессия, в которой карточка выполняется; `card.branch/worktree` —
  куда пишет worker. Это даёт клиентам «открыть сессию карточки» одним переходом.

## Последствия

- (+) WIP-лимит, переходы и критерии приёмки невозможно обойти через API — дисциплина перестаёт быть
  социальной договорённостью.
- (+) Все клиенты видят доску в реальном времени; git-проекция остаётся для истории и ревью.
- (−) Markdown-экспорт/импорт нужно поддерживать синхронным со схемой — тест на round-trip экспорт→импорт
  в CI, иначе проекция сгниёт.
- (−) Диспетчер как серверный компонент — ещё один потребитель протокола; требует аккуратной транзакционности
  (claim под нагрузкой).
- Риск: миграция существующей файловой доски референса должна быть обратимой (импорт без потери `updated`),
  иначе потеряем историю.
