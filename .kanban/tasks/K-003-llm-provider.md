---
id: K-003
title: LLM-провайдер OpenAI-совместимый (SSE) + MockProvider
status: in-progress
owner: worker-llm
depends: [K-001]
touches: [crates/dsh-llm]
---

## Цель

Крейт `dsh-llm`: провайдер, работающий с OpenAI-совместимым Chat Completions API (DeepSeek) поверх SSE-стриминга,
и `MockProvider` для детерминированных тестов без сети.

## Критерии приёмки

- [ ] `OpenAiCompatProvider::new(base_url, api_key, http: reqwest::Client)` реализует `LlmProvider`.
- [ ] Стриминг: тело запроса `stream: true`; события `data: {...}` парсятся инкрементально (не буферизуя весь ответ),
      `data: [DONE]` завершает поток; неизвестные поля игнорируются; невалидный JSON — `LlmError::Protocol`, не паника.
- [ ] Маппинг: `choices[0].delta.content` → `TextDelta`; `reasoning_content` → `ReasoningDelta`;
      `tool_calls[i]` → `ToolCallDelta` с `index/id/name/args_delta` (дельты склеиваются по index);
      `finish_reason` → `Done(FinishReason)`; `usage` → `Usage`.
- [ ] Сборка запроса: `messages` (system/user/assistant/tool), `tools` в формате `{"type":"function","function":{...}}`,
      `tool_choice: "auto"` при наличии инструментов. Пустой список инструментов — поле `tools` не отправляется.
- [ ] Заголовки: `Authorization: Bearer <key>`, `Content-Type: application/json`; ключ не логируется.
- [ ] Таймауты: connect/overall из конфига, `reqwest::Client` переиспользуется.
- [ ] Ошибки: 401/403 → `LlmError::Auth`, 429 → `LlmError::RateLimited{retry_after}`, 5xx → `LlmError::Server`,
      обрыв потока → `LlmError::Stream`, отмена через `CancellationToken` → `LlmError::Cancelled`.
- [ ] `MockProvider`: программируемая последовательность `LlmEvent` (очередь шагов), записывает полученные `LlmRequest`
      для ассертов; поддерживает сценарий «tool_call, затем финальный текст».
- [ ] Интеграционные тесты против локального mock-SSE сервера (axum или wiremock): полный поток, разбитые чанки,
      `[DONE]`, 429, обрыв; тест на склейку tool-call дельт.
- [ ] Никаких `unwrap` вне тестов; `cargo fmt/clippy -D warnings/test` зелёные.

## Заметки

- Требования из разбора референса (docs/notes/reference-mapping.md §2): провайдер обязан собирать tool-call
  через `ToolCall::from_raw` (сырая строка аргументов сохраняется побайтно), `usage` приходит до `finish`
  и откладывается до терминального события; неизвестный `finish_reason` → `FinishReason::Other(code)`,
  а не паника. Ретраи — не в провайдере: политика на границе шага, стабильные коды ошибок
  (`EMPTY_RESPONSE|RATE_LIMIT|SERVER|TIMEOUT|TRANSPORT`), `Retry-After` приоритетнее backoff.

- API-key берётся из `dsh-config` (K-002), но провайдер принимает его параметром — крейт не читает env сам.
- Reasoning-контент (DeepSeek `reasoning_content`) опционален: если провайдер его не отдаёт — просто нет событий.
- Не тащить `async-openai`: нужен контроль над SSE и маппингом ошибок.

## Итог (2026-12-08)
Крейт `dsh-llm`: `OpenAiCompatProvider` (SSE-стриминг, reasoning-дельты, tool-call дельты, usage,
терминальное `Done{reason,usage}`), `SseParser` (инкрементальный, устойчив к разрезанию чанков и UTF-8),
`ToolCallAccumulator` (`ToolCall::from_raw`, сырые аргументы побайтно, невалидный JSON сохраняется),
`MockProvider` (очередь шагов, запись запросов). Ошибки: 401/403, 429, 5xx, таймаут, обрыв, невалидный чанк.

Решения по ходу:
- `api_key: String` в конфиге провайдера (вызывающая сторона передаёт `Secret::expose()`), чтобы не тянуть
  `dsh-config` в зависимость крейта; в K-005 это свяжет CLI;
- порядок событий в чанке: дельты → usage → Done (usage приходит с финальным чанком);
- изображения в сообщениях пока не поддерживаются (`InvalidArgument`), это осознанное ограничение до M3.

Тесты: 26 unit + 2 doctest, включая интеграционные против wiremock (полный поток, tool-call, 429,
невалидный чанк, наличие/отсутствие `tools` в теле запроса). Всего в workspace 138 тестов.
