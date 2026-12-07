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
