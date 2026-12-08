# ADR-0002: протокол клиент ↔ сервис v1 (HTTP/REST + SSE)

- Статус: accepted
- Дата: 2026-12-07
- Решение человека: локальный демон + LAN, HTTP/REST+SSE, токен-аутентификация, без аккаунтов.

## Контекст

Клиенты разные (CLI, десктоп, веб, мобильный), сети разные (localhost, Wi-Fi, плохой мобильный канал),
сессии долгие (агентский ход — минуты, поток — токены). Нужен контракт, который:
переживает обрыв без потери событий, работает из curl, не требует спец-библиотек на мобильном,
и не тащит JS-рантайм.

SSE выбран вместо WebSocket: однонаправленного потока событий достаточно (ввод — отдельным POST),
он проходит через прокси и мобильные сети, поддерживает `Last-Event-ID` и реконнект на уровне браузера/URLSession.

## Решения

### 1. Транспорт и формат

- HTTP/1.1, `Content-Type: application/json; charset=utf-8` для запросов/ответов.
- Потоки — `text/event-stream` (SSE). Каждое событие: `id: <seq>`, `event: <type>`, `data: <json>`, пустая строка.
- Базовый путь `/v1`. Версия в пути; внутри — только аддитивные изменения.
- `GET /v1/server` — возможности сервера:

```json
{ "protocol": "1.0", "server_version": "0.1.0",
  "features": ["sessions", "workspaces", "presets", "memory", "kanban", "tls"],
  "limits": { "max_body_bytes": 4194304, "max_streams_per_token": 8, "sse_heartbeat_secs": 15 } }
```

### 2. Аутентификация

- `Authorization: Bearer <token>`. Токен — 32 случайных байта (base64url), хранится `~/.dsh-rust/server/token`, права 0600.
- Клиентские токены именованные (`dsh token create --name iphone`), отзываются по одному; в журнале хранится только `token_id` (хеш).
- Токен не попадает в URL, логи и события. Все эндпоинты, кроме `GET /v1/health`, требуют токен.
- Bind по умолчанию `127.0.0.1`; `--bind 0.0.0.0` — осознанное действие, печатает предупреждение.

### 3. Ресурсы и эндпоинты

| Метод, путь | Назначение |
|---|---|
| `GET /v1/health` | живость, версия, uptime (без токена) |
| `GET /v1/server` | возможности и лимиты |
| `POST /v1/workspaces` | добавить воркспейс `{path, name?, preset_id?}` |
| `GET /v1/workspaces` · `GET /v1/workspaces/{id}` · `DELETE /v1/workspaces/{id}` | список/детали/архивация |
| `GET /v1/presets` · `POST /v1/presets` · `GET /v1/presets/{id}` · `PATCH /v1/presets/{id}` | пресеты, версии |
| `POST /v1/sessions` | создать сессию `{workspace_id, preset_id?, title?, model?}` |
| `GET /v1/sessions?workspace_id=&status=&limit=&cursor=` | список |
| `GET /v1/sessions/{id}` | метаданные + статус + расход |
| `GET /v1/sessions/{id}/messages?after_seq=&limit=` | история (проекция) |
| `POST /v1/sessions/{id}/messages` | ввод `{content:[...], idempotency_key?}` → `202 {turn_id, seq}` |
| `GET /v1/sessions/{id}/events?since=` | **SSE** поток событий сессии (с `Last-Event-ID`) |
| `POST /v1/sessions/{id}/cancel` | отмена текущего хода |
| `POST /v1/sessions/{id}/archive` · `DELETE /v1/sessions/{id}` | архив/удаление |
| `POST /v1/memory/search` · `POST /v1/memory/entries` · `PATCH /v1/memory/entries/{id}` · `POST /v1/memory/entries/{id}/verify` | память |
| `GET /v1/boards` · `POST /v1/boards` · `GET /v1/boards/{id}` | доски |
| `POST /v1/boards/{id}/cards` · `PATCH /v1/cards/{id}` · `GET /v1/boards/{id}/events` | карточки (SSE для доски) |

### 4. Поток событий = журнал

SSE-поток не «живой канал», а **проекция журнала сессии**: каждое событие уже записано в журнал с `seq`,
и поток отдаёт `seq > since`. Это даёт бесплатный reconnect, несколько подписчиков и «догон» после сна телефона.

```text
id: 41
event: text_delta
data: {"seq":41,"turn_id":"t-7","type":"text.delta","delta":"Привет","ts":"2026-12-07T19:20:11.412Z"}
```

Типы событий v1 (единый словарь с журналом, snake_case): `session_created`, `turn_started`, `user_message`,
`assistant_message`, `text_delta`, `reasoning_delta`, `tool_call_requested`, `tool_call_finished`,
`turn_finished`, `session_updated`, `memory_written`, `card_updated`, `error`.

Правило §4.1 (решение 2026-12-07): **имена событий потока совпадают с `type` в журнале один в один**,
алиасов и второго словаря нет. Дополнительные доменные события (`memory_written`, `card_updated`)
публикуются в поток воркспейса/доски с тем же конвертом.

Правила:
- `seq` — монотонный uint64 на сессию, без дыр; одинаков для журнала и потока.
- Текстовые дельты не пишутся в журнал по одной: в журнал — финальные сообщения, в поток — дельты с `seq`,
  привязанным к буферу; при reconnect клиент получает финальное сообщение и не дублирует дельты (правило: `message.assistant` финальный побеждает).
- Heartbeat: комментарий `: ping` каждые 15 с; сервер закрывает медленного подписчика, клиент реконнектится с `Last-Event-ID`.

### 5. Ввод, идемпотентность, порядок

- `POST /messages` возвращает `202` сразу после записи сообщения в журнал; работа модели идёт асинхронно, результат — в потоке.
- `Idempotency-Key` (или `idempotency_key` в теле): повтор с тем же ключом в течение 24 ч возвращает тот же `turn_id`, второй ход не создаётся. Нужно для мобильных сетей.
- Один активный ход на сессию: второй `POST /messages` во время работы → `409 turn_in_progress` (или очередь позже, отдельным решением).

### 6. Ошибки

RFC 9457 problem+json:

```json
{ "type": "https://dsh.local/errors/turn_in_progress", "title": "Turn already running",
  "status": 409, "detail": "...", "code": "turn_in_progress", "request_id": "..." }
```

Коды: `unauthorized`, `forbidden`, `not_found`, `invalid_request`, `turn_in_progress`, `rate_limited`,
`workspace_unavailable`, `llm_error`, `internal`. `request_id` есть в каждом ответе и в логах сервера.

### 7. Совместимость

- Мы **не** wire-совместимы с JSON-RPC SDK/ACP из DSH в v1: иная модель (REST+SSE против JSON-RPC).
- Имена событий и полей по возможности совпадают с DSH, чтобы будущий адаптер был тонким.
- Совместимость с клиентами DSH — отдельным слоем `/v1/compat/*` после M6, если понадобится; протокол v1 от этого не меняется.

## Последствия

- (+) Мобильный клиент: URLSession + SSE, переподключение бесплатно, состояние на сервере.
- (+) CLI — первый клиент протокола (dogfooding), а не отдельный путь исполнения.
- (−) REST+SSE требует аккуратной семантики порядка: `seq`, идемпотентность, 409 — обязательны, иначе дубли ввода.
- (−) Дельты и журнал расходятся по природе: нужен явный контракт «финальное сообщение побеждает», иначе клиенты будут дублировать текст.
- (−) Без TLS по LAN токен ходит открытым текстом — предупреждение в `dsh serve`, рекомендация Tailscale/локальной сети.

## Поправки по боевым урокам (2026-12-08)

- Добавить `GET /v1/sessions/summary` — дешёвый (>5 КБ, p95 <100 мс, `ETag`) список живых сессий:
  `{id, name, title, role, workspace, state, last_activity_at, current_card}`. Причина: `session/list`
  на 730+ сессиях отдавал 1.2 МБ и готовился 50–60 с, из-за чего принимались решения по устаревшему кэшу.
- Все списки — с фильтрами на сервере (`workspace`, `state`, `role`, `updated_since`) и курсором; **тихих кэшей нет**:
  ответ либо свежий, либо `stale: true` + `computed_at`. `304` при совпадении `If-None-Match`.
- В каждом событии и в каждой ошибке инструмента — `request_id` и `turn_id` (`correlation_id`), чтобы
  клиент мог связать ошибку с событием в UI.
- Занятость сессии — штатный ответ, а не ошибка: `busy` + `retry_after_ms` + идемпотентный `prompt_id`
  (повтор не задваивает наряд). Отправка наряда подтверждается `202 {accepted, message_id, queue_position}`.
- Ошибка разбора одной записи не должна превращать список в пустой: `warnings[]` + остальные элементы;
  «пусто» ≠ «нет данных» (для этого `unknown`, ADR-0012).

## Поправка 2026-12-08: фильтры и агрегаты сессий

- `GET /v1/sessions` принимает серверные фильтры: `lifecycle`, `activity`, `role`, `preset_id`, `preset_version`,
  `workspace`, `updated_since`, `q` (по `name`/`title`), `cursor`, `limit`. Полный список не отдаётся.
- `GET /v1/sessions/stats?group_by=lifecycle,activity,role` — агрегаты для бейджей дерева без выборки строк.
- В каждом элементе списка: `lifecycle`, `activity`, `activity_detail`, `since`, `last_activity_at`,
  `heartbeat_age_ms` — достаточно для отрисовки без второго запроса.
- Требование к плану запроса: ни один фильтр не сканирует таблицу целиком (`EXPLAIN QUERY PLAN` в тестах).
