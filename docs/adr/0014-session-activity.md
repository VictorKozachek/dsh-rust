# ADR-0014: живое состояние сессии — активность, фильтры и индексы

- Статус: accepted
- Дата: 2026-12-08
- Основание: наблюдение пользователя: в дереве понятны только три состояния (спиннер при стриме, зелёная точка
  «закончила», жёлтая «спрашивает»), всё остальное неоднозначно — «кажется, сессия ничего не делает».
  Плюс: чтобы проанализировать сессии, клиенты тянут полный список и фильтруют в памяти.

## Решение

### 1. Две ортогональные оси, а не один enum

Одна ось не может ответить на оба вопроса («жива ли» и «что делает»), поэтому:

```rust
pub enum Lifecycle { Starting, Working, Waiting, Idle, Stalled, Orphaned, Restarting, Quarantined, Dead, Archived }

pub enum Activity {
    Thinking,    // запрос к модели в полёте, включая reasoning
    Asking,      // вопрос человеку / запрос разрешения — ждёт ответа
    Editing,     // запись файлов: код, конфиги, документы
    Running,     // команды, сборки, тесты
    Reporting,   // стримит финальный ответ пользователю
    Waiting,     // ждёт зависимость: карточку, канал, слот, лимит
    Done,        // завершила ход/элемент, ждёт следующего задания (≤ done_window)
    Idle,        // работы нет
}
```

| Вопрос пользователя | Ответ |
|---|---|
| «Работает?» | `Lifecycle::Working` + `Activity` |
| «Что именно делает?» | `Activity` + `activity_detail` |
| «Сколько уже?» | `since` (когда началась текущая активность) |
| «Закончила?» | `Activity::Done` (недавно закрыла ход и ждёт наряда) |
| «Простаивает?» | `Activity::Idle` + `Lifecycle::Idle` |
| «Сломалась?» | `Stalled/Orphaned/Quarantined/Dead` |

### 2. Активность выводится из событий, а не выставляется руками

- Деривация на сервере: `model_request_started`/`reasoning_delta`/`text_delta` → `Thinking`;
  `tool_call(tool ∈ {write, edit, apply_patch, write_config})` → `Editing`; `tool_call(bash/cargo/test)` → `Running`;
  `tool_call(read/grep/glob)` → `Running` c деталью `read`; `ask_user`/`approval_requested` → `Asking`;
  `turn_finished(ok)` → `Done`; пустая очередь + свободный слот → `Idle`; блокировка на зависимости → `Waiting`.
- Каждый переход пишется событием `activity_changed {from, to, reason, tool?, target?, since}` — UI и аудит
  читают журнал, а не догадываются.
- `activity_detail`: `{tool?, target?, model?, queue_position?}` — «пишет `crates/api/src/lib.rs`»,
  «думает (deepseek-chat)», «в очереди №3».

### 3. «Закончила» и «idle» — разные вещи

- `Done` — сессия только что закрыла ход/элемент и ждёт следующего назначения (`done_window`, 10 мин).
  Для пользователя это «ещё в работе, вот-вот получит следующую задачу».
- `Idle` — работы нет: очередь пуста, слот прогревается. Это «делать нечего», а не «зависла».
- Правило: в дереве `Done` показывается галочкой с временем, `Idle` — серой точкой. Смешивать нельзя:
  именно это смешение и рождало вопрос «почему никто не работает».

### 4. Неоднозначности нет по построению

У живой сессии **всегда** есть `activity` и `since`. Если активности нет — это `Idle`, а не «пусто».
UI может показать «думает 2 мин», «спросила 5 мин назад», «пишет конфиг 12 с» — и человек больше
не гадает.

Дополнительно `stale_after` на активность: `Thinking` без дельт > 3 мин, `Editing` > 10 мин,
`Asking` > 15 мин — UI помечает «возможно, застряло», а `Lifecycle` уходит в `Stalled` по ADR-0013.

### 5. Фильтры на сервере, а не в клиенте

```http
GET /v1/sessions?lifecycle=working&activity=editing&role=worker&preset_id=role/worker
                 &preset_version=3&workspace=ws_dsh&updated_since=...&q=api&cursor=&limit=50
GET /v1/sessions/summary?<те же фильтры>          # лёгкие поля, ≤5 КБ, ETag
GET /v1/sessions/stats?group_by=lifecycle,activity,role   # агрегаты для дерева/дашборда
```

- `stats` возвращает счётчики (`working: 4, asking: 1, idle: 2`), без выборки строк — дерево не грузит список,
  чтобы нарисовать бейджи.
- `q` ищет по `name`/`title` (индекс), не по телу журнала.
- Курсорная пагинация обязательна; «весь список» не отдаётся никогда.
- Ответ содержит `lifecycle`, `activity`, `activity_detail`, `since`, `last_activity_at`, `heartbeat_age_ms` —
  достаточно для отрисовки без второго запроса.

### 6. Индексы и требование к плану запроса

```sql
CREATE INDEX sessions_live_ws_activity  ON sessions(workspace_id, activity)         WHERE archived_at IS NULL;
CREATE INDEX sessions_live_lifecycle    ON sessions(lifecycle, last_activity_at DESC) WHERE archived_at IS NULL;
CREATE INDEX sessions_live_role         ON sessions(workspace_id, role)            WHERE archived_at IS NULL;
CREATE INDEX sessions_live_preset       ON sessions(preset_id, preset_version)     WHERE archived_at IS NULL;
```

Тест в CI: `EXPLAIN QUERY PLAN` для каждого фильтра не содержит `SCAN sessions` (только `SEARCH ... USING INDEX`).
Требование: время фильтра — O(совпавших), а не O(реестра).

### 7. Маппинг в UI (контракт для клиентов)

| Activity | Индикатор | Подпись |
|---|---|---|
| `Thinking` | пульсирующая синяя | «думает · 2м» |
| `Asking` | жёлтая | «спрашивает · 5м» |
| `Editing` | зелёная | «пишет `path` · 12с» |
| `Running` | бирюзовая | «выполняет `cmd` · 40с» |
| `Reporting` | зелёная пульсирующая | «отвечает» |
| `Done` | зелёная галочка | «завершила · 1м» |
| `Idle` | серая | «простаивает» |
| `Waiting` | оранжевая | «ждёт очередь/зависимость» |
| `Stalled/Orphaned/Quarantined/Dead` | красная | «застряла · N мин» |

## Последствия

- (+) Человек видит смысл, а не пустоту: «думает», «пишет конфиг», «спросила», «закончила», «простаивает».
- (+) Клиент перестаёт сканировать полный список: фильтры и агрегаты считает SQL.
- (−) Деривация активности — источник расхождений, если сделать её в двух местах. Правило: только сервер,
  только из журнала; клиент — рендер.
- (−) Больше состояний — нужна легенда в UI; решено маппингом в 9 индикаторов.
- Риск: `Done` и `Idle` легко снова смешать в реализации. Тест на переход: ход закрыт, очередь пуста →
  сначала `Done` (≤10 мин), затем `Idle`, и это видно в событиях.
