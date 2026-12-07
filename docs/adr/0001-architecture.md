# ADR-0001: архитектура dsh-rust

- Статус: accepted
- Дата: 2026-12-07
- Контекст: перенос ядра DeepSeek Harness (TS) на Rust, «сделать идеальным» — то есть маленькое ядро,
  строгие контракты, без легаси-компромиссов.

## Контекст и силы

Референс `deepseek-harness` — ~50 пакетов на Cordis-плагинах: всё есть плагин, есть профили/бандлы,
событийная модель (session events / agent events / capability events), sandbox, approvals, суб-агенты.
Полный перенос такой структуры на старте даст пустой каркас без работающего сценария.

Нужен вертикальный срез, который *работает*: пользователь пишет промпт, модель стримит ответ,
вызывает инструменты, сессия сохраняется и воспроизводится.

## Решение

### 1. Модульный монолит из крейтов (Cargo workspace)

```
crates/
  dsh-core        домен: сообщения, инструменты, события, трейты LlmProvider/Tool/SessionStore, агентский цикл
  dsh-config      TOML + env + пути, валидация, дефолты
  dsh-llm         провайдеры: OpenAI-совместимый (DeepSeek) со SSE-стримингом, MockProvider для тестов
  dsh-tools       встроенные инструменты + политика доступа (workspace scope, approval hook)
  dsh-session     append-only журнал сессии на диске (JSONL + meta.json), replay, листинг
  dsh-cli         бинарь `dsh`: run / chat / sessions / resume
apps/            (позже) dsh-web — HTTP API
```

Почему не один крейт: контракты (`dsh-core`) должны быть независимы от I/O, чтобы провайдеров, хранилищ
и инструментов можно было добавлять не трогая цикл. Почему не 30 крейтов сразу: преждевременная нарезка
ломает сборку на каждом шаге.

### 2. Провайдер-агностичное ядро

```rust
#[async_trait]
pub trait LlmProvider: Send + Sync {
    async fn stream(&self, req: LlmRequest, sink: &mut dyn LlmSink) -> Result<LlmUsage, CoreError>;
}

pub enum LlmEvent {                 // sink получает поток
    TextDelta(String),
    ReasoningDelta(String),
    ToolCallDelta { index: usize, id: Option<String>, name: Option<String>, args_delta: String },
    Usage(LlmUsage),                                              // может прийти до Done
    Done { reason: FinishReason, usage: LlmUsage },               // терминальное событие, всегда с usage
}
```

Правка 2026-12-07 (по итогам `reference-mapping` §2 и ревью K-001): `Done` несёт `usage` — иначе расход
теряется при рестарте, а `Usage` остаётся опциональным дублем для стриминговых клиентов.
Отдельного `LlmError` нет: провайдер возвращает `CoreError`, варианты которого различают источник.

Цикл агента ничего не знает про HTTP и SSE: он собирает `Vec<Message>`, получает события, аккумулирует
tool-calls и продолжает шаг, пока модель их возвращает.

### 3. Append-only журнал сессии

Каждый факт — запись в `events.jsonl` (`SessionEvent`), состояние — проекция журнала. Это даёт бесплатный
replay, устойчивость к падению (недописанная строка отбрасывается), и будущий `/session` API без миграций.
SQLite/индекс — следующий шаг (M4), когда появится запрос «найти сессии по…».

Формат записи (правка 2026-12-07, ревью K-001): конверт `SessionEventEnvelope { seq, time, event }` —
`seq` монотонный и без дыр, `time` в RFC3339; внутри — плоский `SessionEvent` с тегом `type` (snake_case).
Шаговые события несут `turn_id` и `step`; `TurnFinished { turn_id, reason: TurnEndReason, usage }` —
причина (`completed|cancelled|blocked|max_steps|error|interrupted`) и расход токенов за ход живут в журнале,
а не только в памяти процесса. Явных `StepStarted/StepFinished` нет: границы шага восстанавливаются
по паре `(turn_id, step)`, а незакрытый шаг при replay достраивается синтетикой (`Interrupted`).
Формат закрепляется golden-JSON тестом с литеральной строкой — иначе дрейф тегов не заметен.

### 4. Инструменты как объекты с JSON-схемой и политикой

```rust
#[async_trait]
pub trait Tool: Send + Sync {
    fn spec(&self) -> ToolSpec;                       // name, description, parameters (JSON Schema)
    async fn call(&self, args: Value, cx: &ToolContext) -> Result<ToolOutput, ToolError>;
}
```

Выполнение проходит через `ToolPolicy`: разрешённые пути (workspace), запрет выхода за корень,
таймаут, хука подтверждения (для будущего interactive approval). Политика — отдельный тип, не `if` внутри тулов.

### 5. Отмена и таймауты — сквозные

`CancellationToken` (tokio-util) в `AgentLoop`, у инструментов — свои дедлайны; Ctrl-C в CLI отменяет шаг,
но сессия остаётся консистентной (журнал уже содержит то, что произошло).

### 6. Ошибки

Библиотеки: `thiserror`-enum на крейт, без `anyhow` в публичных API. Бинарь: `anyhow` для контекста.
Никаких `unwrap`/`expect` вне тестов. Практика K-001: один `CoreError` на `dsh-core` (варианты `Provider`,
`Tool(#[from] ToolError)`, `InvalidArgument`, `Serde`, `Cancelled`, `Sink`, `NotImplemented`) плюс отдельный
`ToolError` для инструментов — обёртка `#[from]` не теряет контекст.

Ретраи модели — не в провайдере и не в цикле, а политикой на границе шага: ошибка стрима возвращается
событием `agent/request-error`, решатель отвечает `retry` (тот же шаг, тот же turn) или `fail`.
Ключ ретрая — стабильный код ошибки (`EMPTY_RESPONSE|RATE_LIMIT|SERVER|TIMEOUT|TRANSPORT`), `Retry-After`
приоритетнее backoff. Встроенного лимита шагов нет (как в DSH): лимит приходит из конфига и фиксируется
`TurnEndReason::MaxSteps`.

## Зависимости (зафиксировано)

| Задача | Крейт |
|---|---|
| runtime | `tokio` (rt-multi-thread, macros, process, fs, io-util, time, sync) |
| сериализация | `serde`, `serde_json` |
| ошибки | `thiserror`; `anyhow` только в `dsh-cli` |
| HTTP/SSE | `reqwest` (stream, json, rustls-tls), `futures-util` |
| CLI | `clap` (derive), `tokio::io` |
| конфиг | `toml`, `dirs` |
| логи | `tracing`, `tracing-subscriber` |
| отмена | `tokio-util` |
| тесты | `wiremock` или ручной axum-заглушка для SSE, `tempfile` |

Edition 2024, MSRV — актуальный stable (проверяется CI).

## Не-цели v0 (M0–M2)

- Веб-GUI, HTTP API, SDK-серверы.
- Плагины/динамическая композиция, профили и бандлы.
- Суб-агенты, память, skills, kanban-интеграция, MCP.
- Мультипровайдерность сверх OpenAI-совместимого контракта.
- Sandbox уровня ОС (Landlock/seatbelt) — только path-policy.

## Последствия

- (+) Работающий вертикальный срез быстро; контракты стабильны; каждая замена (провайдер, хранилище) — за трейтом.
- (−) Часть семантики DSH (событийная шина, capability events) появится позже и потребует рефакторинга цикла;
  поэтому `SessionEvent`/`AgentEvent` вводим сразу, даже если потребителей пока мало.
- (−) JSONL-журнал не даёт запросов по метаданным — принимаем до M4.
