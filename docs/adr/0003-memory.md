# ADR-0003: подсистема памяти

- Статус: accepted
- Дата: 2026-12-07
- Основание: `docs/notes/memory-contract.md` (разбор плагина `dsh-memory` и его SQLite-схемы).

## Контекст

В референсе память — отдельный плагин поверх SQLite: `entries` + `entry_sources`, FTS5 (сырой + лемматизированный
+ trigram-fallback), статусы `draft|verified|stale`, namespace = один файл БД, `shared.db` на все воркспейсы.
Память пишет модель (`memory_write`), верифицирует человек/reviewer/verifier (`memory_verify`), поиск —
`bm25`, TTL по типу записи, `stale` отсекается в SQL.

Это хорошая основа, но у неё есть известные дыры: `verified_by` в схеме нет (аудит верификации невозможен),
нет версии/аудита правок, `stale` через 30 дней уезжает в `archive`, а не помечается, namespace = имя файла
жёстко привязан к воркспейсу, эмбеддинги — отдельный пакет с неопределённым контрактом.

## Решение

### 1. Границы: память — сервис, а не файл рядом

`dsh-memory` — крейт сервиса с явным API; ни модель, ни инструменты не ходят в SQLite напрямую.
Инструменты (`memory_write`, `memory_search`) — тонкие адаптеры над сервисом, как и REST-эндпоинты.

### 2. Модель данных

```sql
entries(id TEXT PK, namespace TEXT NOT NULL, kind TEXT NOT NULL, title TEXT NOT NULL,
        text TEXT NOT NULL, status TEXT NOT NULL,      -- draft|verified|stale
        confidence REAL NOT NULL,                       -- 0..1
        class TEXT NOT NULL,                            -- cards|facts|decisions
        author TEXT NOT NULL,                           -- model|human|indexer
        verified_by TEXT, verified_at INTEGER,          -- ← то, чего нет в DSH
        superseded_by TEXT, stale_reason TEXT,
        created_at INTEGER, updated_at INTEGER,
        hash TEXT NOT NULL,                             -- sha256(kind|title|text)
        UNIQUE(namespace, hash))

entry_sources(entry_id TEXT, path TEXT, ref TEXT, line_start INTEGER, line_end INTEGER,
              PRIMARY KEY(entry_id, path, ref))
entry_history(entry_id TEXT, version INTEGER, title TEXT, text TEXT, status TEXT,
              changed_by TEXT, changed_at INTEGER)      -- ← версии записей
```

Правила:

- `verified_by` хранится и обязателен при `status='verified'`; допустимые значения — `human`, `reviewer:*`,
  `verifier:*`, `tester:*`. Без провенанса верификация невозможна.
- Источники (`sources`) — множество, а не одно поле: запись может опираться на несколько файлов/ссылок.
  Запись без источников может существовать только как `draft` с `confidence < 0.5`.
- `hash` считается по нормализованным `kind|title|text`; дубль в том же namespace обновляет
  `updated_at` и источники, но не создаёт новую запись.
- `stale` — статус, а не архив: запись остаётся в БД, но исчезает из поиска и может быть пере-верифицирована.

### 3. Пространства

- Файл БД на namespace: `<data>/memory/<namespace>.db`, WAL, `user_version` для миграций.
- `namespace` = id воркспейса (не basename пути — путь может быть переименован).
- `shared.db` — единственное исключение: namespace `shared`, только `kind ∈ {fact, decision}`
  и только `verified`. Документы и код в shared не попадают никогда (валидация на записи).
- Поиск может объединять namespace'ы (`namespaces=[...]`, по умолчанию текущий + shared) с RRF-слиянием.

### 4. Поиск

- FTS5: `entries_fts` (raw), `entries_fts_lex` (нормализация/стемминг для русского и английского),
  `entries_fts_trigram` (fallback для опечаток и частичных слов), всегда с фильтром `status != 'stale'`
  и `superseded_by IS NULL`.
- Ранжирование: `bm25` (меньше — лучше) → нормализованный score 0..1; при включённых эмбеддингах — RRF
  (`1/(60+rank)`), веса по типу запроса.
- Контракт поиска: `k` (по умолчанию 10), сниппет ≤ 300 символов с подсветкой, возвращаем `score` **и** `rank`
  (место), чтобы клиенты не зависели от несравнимых score между реализациями.
- Инъекция в промпт: `top_k=3`, бюджет ~600 токенов, таймаут 500 мс, никогда не блокирует ход
  (пустой результат — не ошибка).
- TTL: `decision` 180 дн., `fact` 60, `answer` 30, `cards` 21 — ленивая проверка при чтении, перевод в `stale`
  с `stale_reason='ttl'`.

### 5. Жизненный цикл

```text
write (model)      → draft, confidence ≤ 0.6, sources обязательны для confidence ≥ 0.5
verify (human/rev) → verified + verified_by + verified_at  (только при наличии sources)
invalidate         → stale + stale_reason (path/ref изменился, TTL, ручное)
re-verify          → verified (история сохраняется)
```

- Модель не может верифицировать собственные записи: `author='model'` + `verified_by` модели → отказ.
- Инвалидация по `path`: изменение файла-источника помечает зависящие записи `stale`
  (событие `fs.changed` → подписчик памяти), но только если `ref` указывает на изменённый файл.
- Квота: 200 записей за 24 ч на namespace, проверка в той же транзакции, что и вставка.

### 6. API (дополняет ADR-0002)

| Метод | Путь | Назначение |
|---|---|---|
| POST | `/v1/memory/search` | `{query, namespaces?, kinds?, k?, include_drafts?}` → `{items:[{id,title,snippet,score,rank,kind,status}]}` |
| POST | `/v1/memory/entries` | создать draft |
| PATCH | `/v1/memory/entries/{id}` | правка (пишет `entry_history`) |
| POST | `/v1/memory/entries/{id}/verify` | верификация с `verified_by` |
| POST | `/v1/memory/entries/{id}/invalidate` | перевод в `stale` |
| GET | `/v1/memory/stats` | размеры, квота, распределение по статусам |
| GET | `/v1/memory/conflicts` | записи с одинаковым hash в разных namespace / противоречия |

События: `memory.written`, `memory.verified`, `memory.invalidated` — в поток воркспейса (для UI и канбана).

## Последствия

- (+) Аудит: кто и когда верифицировал, и на основании чего — восстановим.
- (+) Версии записей делают правку безопасной и дают базу для «diff знаний».
- (−) Больше таблиц и кода, чем в референсе (история, три FTS-индекса) — принимаем: поиск и доверие к памяти
  и есть продуктовая ценность.
- (−) Namespace по id воркспейса требует миграции, если воркспейс пересоздаётся с тем же путём — решается
  стабильным `workspace.id` и запретом пересоздания.
- Риск: паритет стеммера для русского языка — тестируем на корпусе, фиксируем эталонный набор запросов.
