# Контракт подсистемы памяти (dsh-memory) — для переноса в Rust-сервис

Статус: research-заметка (2026-12-07). Источники: `~/projects/dsh-memory`, `~/projects/deepseek-harness/packages`,
`~/.dsh/memory`. Только чтение, без изменений.

**Ключевой вывод:** память живёт **не** в `deepseek-harness/packages`, а в отдельном плагине `dsh-memory`
(ряд `- id: dsh-memory` в `~/.dsh/profiles/desktop/cordis.patch.yml`). В самом DSH подсистемы памяти нет:
`grep -ri "memory|memories|recall|embedding|fts5|bm25"` по `packages/*` даёт лишь несовместимые попадания
(`experimental/webworker-runtime` — «in-memory VFS»). Близкие по технике образцы: `session-query-sqlite` (FTS5
read-model сессий), `storage-sqlite` (KV без FTS).

## 1. Схема записи

Таблица `entries` (миграция 1 + ALTER'ы 3/6/11, идентична в локальном и shared файле — `lib/store.js`):

| Поле | Тип | Смысл |
|---|---|---|
| `id` | INTEGER PK | автоинкремент |
| `namespace` | TEXT NOT NULL | имя воркспейса (дублирует имя файла БД; каждый запрос фильтруется по нему) |
| `kind` | TEXT NOT NULL | `doc` \| `decision` \| `fact` \| `answer` \| `code-note` (`ENTRY_KINDS`, `lib/write.js:46`) |
| `title`, `text` | TEXT NOT NULL | заголовок и полный текст знания |
| `status` | TEXT DEFAULT `'draft'` | `draft` \| `verified` \| `stale` (`ENTRY_STATUSES`, `lib/store.js:62`) |
| `confidence` | REAL DEFAULT 0 | 0..1, округление до 2 знаков (`roundConfidence`) |
| `source_path`, `source_ref` | TEXT | основной провенанс: первый `path` и первый `ref` из `sources[]` |
| `author` | TEXT | кто записал: `indexer`, `model:memory_write`, `cascade:L2/L3`, `role:<name>`, `shared:<author>` |
| `created_at`, `updated_at` | INTEGER | ms epoch |
| `hash` | TEXT NOT NULL **UNIQUE** | `sha256(kind\|title\|text)` (`entryHash`, `lib/store.js:351`) |
| `title_lex`, `text_lex` | TEXT | стеммированный текст для `entries_fts_lex` (считает `insertEntry` через `stemText`) |
| `class` | TEXT DEFAULT `'facts'` | `cards` \| `facts` \| `decisions`; дефолт: `decision`→`decisions`, `answer`→`cards`, иначе `facts` |
| `version` | INTEGER DEFAULT 1 | версия решения (решения версионируются через `superseded_by`) |
| `superseded_by` | INTEGER | id более новой записи; такие записи не выдаются поиском |
| `identity` | TEXT | `sha256(normalized text, path, ref, class)` (`lib/write.js:57`), `UNIQUE(namespace, identity)` |
| `stale_reason` | TEXT | причина инвалидации (`source_changed`, `source_removed`, …) |

Провенанс полностью — в `entry_sources(entry_id, path, ref)` (`WITHOUT ROWID`, PK по трём полям, FK
`ON DELETE CASCADE`, индексы `entry_sources_path`/`entry_sources_ref`); объединяется при каждом дубле.
`verified_by` **не хранится** в схеме (осознанно, `lib/verify.js`: «след остаётся в карточке задачи/метриках»).
Пример живой записи (`~/.dsh/memory/shared.db`): `id=1, namespace='shared', kind='fact', status='verified',
confidence=0.5, source_path='README.md', source_ref='session:shared-smoke-2026-12-04', author='model:memory_write'`.

## 2. Пространства имён: local vs shared

- **Раскладка:** `db_path` (по умолчанию `~/.dsh/memory`) — каталог, файл на namespace `<db_path>/<namespace>.db` (`databaseFile`, `/` и `\` → `_`, `namespaceSlug`).
- **namespace:** `namespace: auto` — правило, а не имя: разрешается в `basename` каталога воркспейса
  (`resolveNamespace`, `lib/config.js:183`). Наблюдаемо: `dsh-rust.db`, `namespace='dsh-rust'`, `sources.workspace='/Users/victor/projects/dsh-rust'`.
- **shared:** отдельный файл `<db_path>/shared.db`, namespace `'shared'`, конфиг `shared: {enabled, namespace, db_path,
  kinds: [fact, decision], require_verified, inject, promote_on_verify}` (`lib/config.js:70-78`, `docs/shared-memory.md`);
  в профиле desktop включён (`shared.enabled: true`).
- **Видимость между воркспейсами:** `shared.db` — один файл на все воркспейсы, поэтому запись из `dsh-memory` находится
  из `dsh-rust` (наблюдаемо: `Shared memory smoke 2026-12-04` пришла в контекст этой сессии из shared). Поиск/инъекция
  ищут в local + shared, мержат по `score`, дедуп по `hash`, поле `scope: local|shared` (`mergeSharedResults`), `k` и
  600-токенный бюджет общие.
- **Что НЕ попадает в shared:** всё, кроме `fact`/`decision` — `doc`, `code-note`, `answer` (карточки/ответы), а также
  `stale`, `draft` (при `require_verified: true`) и near-дубли. Чанки индексатора (`author='indexer'`) живут только
  в локальном namespace, т.е. **документация и содержимое кода в shared не попадают**. Секретоподобные записи
  отклоняются до записи (`containsSecret`). Промоушен: `memory_verify` локальной `fact`/`decision` зеркалит её в shared
  как `verified` (`promote_on_verify: true`), повтор идемпотентен, дубль по `hash` → union `entry_sources`.

## 3. Поиск

- **Алгоритм (по умолчанию — лексический, без сети):** три FTS5-таблицы по одной `entries`
  (`content='entries', content_rowid='id'`, триггеры синхронизации): `entries_fts(title, text)` — запрос санитайзится
  (`toMatchQuery`: слова в кавычках, `matchMode` `all`/`any`); основной `entries_fts_lex(title_lex, text_lex)` —
  `buildLexMatch` даёт на слово группу `(основа1 OR основа2 …)` (Snowball-стеммер `lib/stemmer.js` + «мягкие» основы +
  синонимы из `data/synonyms.json`), между словами `AND`. Если лексика дала 0 строк — fallback `entries_fts_trigram`
  (`tokenize='trigram'`): OR триграмм, ранжир по похожести слов, порог `0.4`, кандидатов `max(k*8, 40)`, `score = -1e6 + index`.
- **Ранжирование:** `SELECT entries.*, bm25(<fts>) AS score … ORDER BY score LIMIT ?` — bm25 FTS5, **меньше — лучше**
  (`#searchFts`, `lib/store.js:1048`). Отдельный канал Q&A: `verified` `answer` с совпадением в заголовке идёт выше
  (`searchVerifiedAnswersByTitle`, синтетический `score ≈ -1e9`), работает только в лексическом движке и `status=verified`.
- **Гибрид с эмбеддингами — опция отдельного пакета** `packages/dsh-memory-embeddings` (RRF: `1/(60+rank)` на канал,
  вес канала; векторы в `embeddings(entry_id, model, dim, vector BLOB)` как `Float32Array`, brute-force косинус).
  В основном пакете сетевого кода нет; движок `unicode61` — только для сравнения (`engine: 'unicode61'`).
- **Фильтры:** `kinds[]`; `status` ∈ `verified` (дефолт) | `all` (явный `stale` — ошибка); `namespace` — только
  совпадающий с namespace хранилища, иначе пустой результат (защита от чтения чужого воркспейса); SQL всегда добавляет
  `status != 'stale'` и `superseded_by IS NULL`; TTL-отсечки по `kind`/`class` считаются в SQL (ленивое истечение:
  `decision` 180 дн., `fact` 60, `answer` 30, `cards` 21 настраиваемо, `doc`/`code-note` — без TTL).
- **Лимиты и обрезка:** `k` по умолчанию 10 (`DEFAULT_K`); сниппет ≤ 300 символов (`search.snippet_chars`,
  `DEFAULT_SNIPPET_CHARS`), строится `buildSnippet`: окно вокруг первого вхождения слова запроса, обрезка по пробелу,
  `…` по краям, юникод-безопасно. Инъекция: `top_k=3`, бюджет 600 «токенов», запрос — первые 200 символов последнего
  сообщения, `budget_ms=500`, формат строки `[memory] title — snippet (source, status)`.
- **Обновление индекса:** только триггерами `AFTER INSERT/UPDATE/DELETE ON entries` на все три FTS-таблицы — отдельной
  переиндексации нет; `title_lex`/`text_lex` пишет `insertEntry`. Инвалидация — это `UPDATE status`, поэтому запись
  остаётся в индексе, но отсекается SQL-фильтром; смена схемы/стеммера требует `INSERT INTO <fts>(<fts>) VALUES('rebuild')`.
  Ошибки: невалидный/пустой запрос → пустой массив; поломка БД/FTS → исключение (не маскируется под «не найдено»).

## 4. Жизненный цикл

- `memory_write` **всегда** `draft` (`WRITE_STATUS`; `status: "verified"` — ошибка, а не понижение). Без источника
  confidence < 0.5 (дефолт 0.3, потолок 0.49); с источником дефолт 0.5; дубль даёт `+0.1` от `max(текущая, входная)`;
  запись модели (`author` = `cascade|model|triage|role…`) ограничена `≤ 0.6` и не меняет уверенность человеческой.
- **draft → verified:** только `memory_verify({id, verified_by})`; `verified_by` обязан матчиться
  `/^(human|reviewer|verifier|tester)([-:].+)?$/` (`CONFIRMER`, `lib/verify.js:152`) — PASS ревью/теста или человек;
  голый id сессии отклоняется. По умолчанию требуется провенанс (`verify.require_source_for_verified: true`);
  `requireSource:false` разрешён только для `human`. `stale` и чанк индексатора верифицировать нельзя; повтор идемпотентен.
- **Инвалидация:** `memory_invalidate({path?, ref?})` → `status='stale'`, `stale_reason`, `updated_at`; матч по
  `entries.source_path`/`source_ref` **или** `entry_sources` (`invalidateBySource`, `lib/store.js:1315`), возврат
  `{affected}` (уже stale не считается). `reconcileSource` (файл изменён/удалён): `verified` → `stale` (+ рядом
  создаётся `draft` «… [reverify]»), `draft` → удаление/архив; записи с другим `author` индексатор не трогает.
- **Что со stale:** из выдачи исчезает навсегда (любой фильтр статуса), текст остаётся для аудита; через 30 дней
  (`STALE_RETENTION_MS`) уходит в `archive` с `reason`, `archived_at`, `sources`, `merged_into`; туда же — просроченные
  `cards` и брошенные `draft` старше 7 дней; `VACUUM` при размере > 50 МБ (`lib/maintenance.js`).
- **Дедупликация:** (1) точная — `UNIQUE(hash)` → boost confidence + union `entry_sources`, `deduped: true`; (2) по
  `identity` — обновление существующего draft по тому же пути/ref/source (`UNIQUE(namespace, identity)`, при гонке
  двух сессий — catch и update); (3) near-duplicate `lib/dedupe.js` — Jaccard по нормализованным токенам ≥ 0.9
  (`dedupe.threshold`), кандидаты через FTS (до 50), канон по `verified > draft`, числу источников, возрасту, длине;
  проигравшие → `archive.merged_into`. Решения версионируются: новое `decision` с тем же заголовком получает
  `version+1`, старое → `superseded_by` + `stale`.

## 5. Кто и когда пишет память

| Писатель | Как | kind / автор / статус |
|---|---|---|
| Модель (инструмент) | `memory_write` из тула (`lib/tools.js:379`) | `author='model:memory_write'`, `draft`, `class` по kind |
| Каскад L2/L3 | write-back после ответа (`lib/hook.js:156`, `lib/cascade.js:367`) | `answer`, `author='cascade:L2/L3'`, confidence 0.5/0.6, `sources:[{ref:'cascade:L2'}]` |
| Роли диспетчера | `memory_writeRole` (`lib/index.js:320`) | `author='role:<name>'`, `draft`, `namespace` роли или общий |
| Индексатор | markdown воркспейса → чанки по `##` (`lib/indexer.js`) | `doc`/`decision`, `author='indexer'`, `verified`, `confidence=1` |
| Человек | `memory_verify({verified_by:'human'})` | `draft` → `verified` (+ промоушен в shared) |

Правила: только факты с источником (иначе `confidence < 0.5` и запрет verify); секрет-фильтр (`lib/secrets.js`: PEM,
`ghp_`, `sk-`, `AKIA`, опасные имена файлов) → `MemorySecretError`; политика путей `.memory-policy.json`
(`canonical`/`exclude`, `lib/policy.js`) → `MemoryPolicyError` код `source_not_canonical`; квота 200 новых записей /
24 ч на воркспейс (`write_quota`, в той же транзакции, что вставка); rate-limit автозаписей 3 на карточку/ход
(`lib/autowrite.js`). Автоматической записи «после закрытия задачи/карточки» — **не найдено** (искал в `lib/hook.js`,
`lib/autowrite.js`, `lib/index.js`: автозапись только у каскада и индексатора).

## 6. Хранение

- **SQLite** через штатный `node:sqlite` (Node 24), без нативных зависимостей. При открытии: `busy_timeout` 250 мс
  для хоста / 5000 мс для worker'а (`HOST_BUSY_TIMEOUT_MS`/`WORKER_BUSY_TIMEOUT_MS`), `foreign_keys=ON`,
  `journal_mode=WAL`, `query_only=ON` для read-only; каталог `0700`, файлы `0600`; чужой read-only файл → `MEMORY_DB_READONLY`.
- **Таблицы:** `entries`, `entry_sources`, `sources(workspace, path, sha256, indexed_at, mtime)` (инкрементальность
  индексатора по sha256/mtime, PK `(workspace, path)`), `metrics(ts, event, payload)`, `archive`, `write_quota`,
  `embeddings`, плюс виртуальные `entries_fts`, `entries_fts_lex`, `entries_fts_trigram` и их `*_data/_idx/_docsize/_config`.
- **Индексы:** `entries_namespace`, `entries_namespace_status`, `entries_source_lookup(namespace, source_path, author)`,
  `entries_class`, `entries_superseded`, `entries_identity_unique` (partial, `WHERE identity IS NOT NULL`),
  `entry_sources_path`, `entry_sources_ref`, `embeddings_model`, `sources_workspace`.
- **Миграции:** массив `MIGRATIONS` в `lib/store.js`, `SCHEMA_VERSION = 12`, версия в `PRAGMA user_version`, шаг
  применяется один раз внутри транзакции; файл новее плагина → ошибка. Фактически: `user_version = 12` у всех трёх БД.
- **Конкурентный доступ:** один writer на файл (WAL), квота + вставка в одной транзакции, гонка по `identity`
  обрабатывается catch'ем UNIQUE, метрики при `SQLITE_BUSY` молча отбрасываются (ход не падает).
- **Размеры (замер):** `shared.db` 1 запись (192 КБ); `dsh-rust.db` 55 записей (45 `doc`/7 `decision` verified, 3 `stale`;
  файл 4 КБ + WAL 2.7 МБ); `dsh-memory.db` 1325 записей (1021 verified / 304 stale), 18 МБ → ≈ 13.5 КБ на запись
  с тремя FTS-индексами. Stale ≈ 23 % — планировать retention/VACUUM.

## 7. Для нашего сервиса (dsh-rust)

- **Модель данных (Rust):** `MemoryEntry { id: i64, namespace: Namespace, kind: Kind, title: String, text: String,
  status: Status, class: Class, confidence: f32, sources: Vec<Source{ path: Option<String>, ref_: Option<String> }>,
  author: Option<String>, created_at: i64, updated_at: i64, hash: [u8;32], identity: [u8;32], version: u32,
  superseded_by: Option<i64>, stale_reason: Option<String> }` + `Source` в отдельной таблице (провенанс — множество,
  не скаляр). Enum'ы `Kind{doc,decision,fact,answer,code_note}`, `Status{draft,verified,stale}`, `Class{cards,facts,
  decisions}`, `Scope{local,shared}` — сериализовать snake_case как в оригинале. Добавить `verified_by`/`verified_at`
  (аудит) и `session_id` (писатель) — иначе теряется история подтверждений.
- **Хранилище:** `rusqlite`/`sqlx` + SQLite с FTS5 (фича `bundled` даёт FTS5; проверить `trigram`-токенайзер).
  Сохранить внешний контент-FTS5 + триггеры; `PRAGMA user_version` как версия схемы; WAL + `busy_timeout`;
  стеммер (Snowball ru + мягкие основы + синонимы) — отдельный крейт, иначе лексика не совпадёт с оригиналом.
- **Транзакции:** одна транзакция на write = квота → dedupe по `hash`/`identity` → insert/update → `entry_sources` →
  (для `decision`) суперсид; одна транзакция на переиндексацию файла (пометить/удалить старые чанки + вставить новые +
  upsert `sources`); инвалидация — `UPDATE` в транзакции с записью события журнала (событие в журнале — факт, ADR-0002).
- **Эндпоинты (расширяют зафиксированные в ADR-0002):** `POST /v1/memory/search`
  `{query, k?, kinds?, status?, scope?: local|shared|both, workspace_id, cursor?}` →
  `[{id, kind, title, snippet, status, confidence, score, scope, source}]`; `GET /v1/memory/entries?workspace_id=&status=&kind=&limit=&cursor=`
  · `POST /v1/memory/entries` (create, draft; `Idempotency-Key`) · `GET|PATCH /v1/memory/entries/{id}` ·
  `POST /v1/memory/entries/{id}/verify` `{verified_by}` · `POST /v1/memory/entries/{id}/invalidate` `{path?, ref}` ·
  `POST /v1/memory/invalidate` (bulk → `{affected}`) · `GET /v1/memory/entries/{id}/sources` · `GET /v1/memory/stats` ·
  `GET /v1/memory/conflicts` (near-dupes). Событие `memory/entry_changed` — в SSE воркспейса.
- **Связь с воркспейсом и сессией:** `namespace` — производное от воркспейса (`workspace_id → slug`), не от сессии;
  сессия только проставляет `author`/`session_id`. `scope=shared` — отдельный файл, `kinds` ограничен `fact|decision`,
  `require_verified` по умолчанию true. Несовпадение namespace в выдаче — не «пустой результат», а `403/400`:
  демон мультиарендный, тихий пустой ответ маскирует ошибку клиента.

### Риски переноса

1. **Паритет токенизации.** `unicode61` + Snowball-ru + «мягкие основы» + синонимы — порт стеммера почти наверняка
   даст другие основы; сравнивать можно только по пересобранному индексу, wire-совместимости индексов нет.
2. **Семантика `score`.** Наружу отдаётся `bm25` (меньше — лучше), после гибрида — отрицательный RRF-ранг. Если API
   не нормализует направление, клиенты перевернут сортировку: зафиксировать «больше — лучше» в `/v1` и отдавать
   `rank_source`.
3. **Namespace = имя файла.** Фильтр несовпадения молча возвращает пусто; в демоне это дыра в изоляции тенантов —
   нужен явный `workspace_id` и проверка прав.
4. **`UNIQUE(hash)` / `UNIQUE(namespace, identity)`.** Записи в shared из двух проектов схлопнутся по `hash` и
   «повысят» чужую уверенность; нужна явная политика upsert и учёт `author` (модель не подтверждает человека).
5. **Три FTS-таблицы + триггеры.** Любой путь записи (bulk import, архив, VACUUM, миграция) обязан держать
   `entries_fts`, `_lex`, `_trigram` в синхроне; `trigram` не работает на словах короче 3 символов и не ранжирует.
6. **Ретеншн и латентность БД.** `stale` ≈ 23 %, запись ≈ 13.5 КБ, `archive` вместо `DELETE`, VACUUM > 50 МБ,
   `busy_timeout` 250 мс с молчаливым отбросом метрик — нужна политика блокировок и фонового обслуживания
   (в оригинале — CLI `doctor --maintain`).
7. **Отсутствие аудита подтверждений.** `verified_by` не персистится, `stale_reason` — свободный текст; требование
   «verified только после PASS ревью/теста» надо закрепить в типе (`VerifiedBy` enum) и в тестах.
8. **Секреты и политика путей.** Фильтр — эвристика по форме (PEM, `ghp_`, `sk-`, `AKIA`) и именам файлов;
   в Rust обязателен fail-closed и правило AGENTS.md: в лог/ответы — только имена переменных, не значения.

### Чего не нашёл

- Памяти в `deepseek-harness/packages` нет (искал `grep -ri "memory|memories|recall|embedding|fts5|bm25"` по `packages/*`);
  ближайший аналог по технике — `session-query-sqlite` (FTS5, `highlight()`, ранжир `match_count DESC,
  document_length ASC, time DESC`, лимит 20 / максимум 100, сниппет 240 code points), но это read-model сессий.
- Эмбеддингов в `packages/llm` нет: провайдер живёт в `dsh-memory/packages/dsh-memory-embeddings` (`lib/providers/*`).
- Файла `~/.dsh/memory-policy.json` на машине нет (действуют дефолты `DEFAULT_POLICY`, `lib/policy.js`).
- Автоматической записи памяти по завершении задачи/карточки — нет; автозапись только у каскада L2/L3 и индексатора.
