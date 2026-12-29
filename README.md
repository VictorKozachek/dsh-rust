# dsh-rust — сервис DSH на Rust

Rust-реализация [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness) как **сервиса с открытым
протоколом**: ядро агента + демон с HTTP/REST+SSE API `/v1` + клиенты (CLI, веб, нативные через uniffi).

Отличие от референса: **правила проверяет сервер, а не договорённость**. WIP-лимит доски, переходы карточек,
переиспользование сессий по роли, бюджет токенов, пределы сессий, границы доверия к сообщениям агентов —
всё это отказ сервиса, а не «мы договорились так делать».

## Быстрый старт

```sh
cargo build -p dsh-server          # собрать демон

bin/demo.sh start                  # демо-стенд на синтетических проектах
open http://127.0.0.1:7900/app     # консоль (на localhost токен не нужен)
bin/demo.sh stop                   # остановить
```

Демо работает на фикстурах (`fixtures/demo`), **реальные каталоги не читаются**.

Рабочий режим — на своих проектах, явно:

```sh
DSH_PROJECTS_ROOT=~/projects bin/dsh-board.sh start   # демон на 127.0.0.1:7822
open http://127.0.0.1:7822/app
bin/dsh-board.sh token            # токен (для телефона/других машин)
bin/dsh-board.sh copy-token       # он же в буфер обмена
```

## Что умеет

| Слой | Возможности |
|---|---|
| Ядро агента | цикл шагов, tool_call/tool_result, политики до исполнения, отмена, восстановление после падения |
| Провайдеры | OpenAI-совместимый SSE, mock для тестов |
| Сессии | роль-центричные (одна живая на роль), пресеты с фиксацией версии, имена `@name`, состояния для UI |
| Журнал | сегменты + индекс + чекпоинты, потоковое чтение, восстановление незавершённых ходов |
| Воркспейсы | дерево (глубина 4), политика, capability на чужие корни с TTL |
| Память | SQLite+FTS5, провенанс, `verified_by`, дедупликация, TTL, общий слой `shared` |
| Канбан | WIP на сервере, claim по роли, NACK, аренда с TTL, dead-letter, SLA, события |
| Каналы | доставка в контекст хода как **данные с автором**, лимит шторма, антипетля, приоритеты, вопрос-ответ с дедлайном |
| Компания | команды (лид-оркестратор, своя доска), заявки с SLA, периоды с планом/факт, встречи с обязательными решениями, отчёты наверх, межкомандные блокеры |
| Автопилот | цель → план → карточки → наряд → ход → сбор результата → прогресс; таймер, стоп-кран, остановка по бюджету |
| Защиты | политики fail-closed, capability с TTL, стоп-кран цели, бюджет токенов, `delegate` дежурной роли, пределы сессий |

## Клиенты

| Клиент | Как |
|---|---|
| Веб | `/app` — проекты слева, чат в центре, панель (доска/сессии/команда) справа |
| Телефон | `/live` — «кто работает сейчас» по воркспейсам (адаптивно); `--bind 0.0.0.0:7822` + токен |
| CLI | `dsh run`, `dsh sessions`, `dsh resume`, `dsh serve`, `dsh config show` |
| Нативные | `dsh-ffi` (uniffi): `DshClient` с методами и SSE-потоком; биндинги Kotlin/Swift |
| Десктоп (macOS) | `clients/macos-desk` — окно «кто работает», доска с claim/move, чат; проверка `--self-check` / `--action-check` / `--chat-check` |
| Мобильный (iOS) | `clients/ios-live` — экран «кто работает» в симуляторе, проверен на живом демоне |
| Kotlin (JVM) | `clients/kotlin-live` — suspend-вызов и SSE через uniffi/JNA; биндинги проверены вживую |

## API

Все эндпоинты под `/v1`, авторизация `Authorization: Bearer <token>` (на localhost — ещё и cookie).
Ошибки — problem+json (`type`, `title`, `status`, `code`, `detail`, плюс `retry_after_ms` для занятости).

Основное: `/v1/health`, `/v1/server`, `/v1/overview` (+ `/events` SSE), `/v1/sessions` (+ `/messages`,
`/events`, `/cancel`), `/v1/workspaces`, `/v1/boards` (+ `/cards`, `/claim`, `/advance`, `/collect`,
`/events`), `/v1/cards/{id}` (+ `/move`, `/nack`, `/blockers`), `/v1/memory/*`, `/v1/teams` (+ `/requests`,
`/periods`, `/meetings`, `/report`, `/rollup`), `/v1/goals` (+ `/approve`, `/start`, `/plan`), `/v1/budget`,
`/v1/autopilot`, `/v1/incidents`, `/v1/capabilities`.

## Проверки

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace          # 372 теста, включая конформанс против ADR
```

Конформанс-сюита (`crates/dsh-server/tests/conformance.rs`) проверяет **утверждения контрактов** из ADR,
а не детали реализации.

## Документы

- [**Концепция DS Studio**](docs/ds-studio-concept.md) — продукт и платформа: движок + IDE для разработчиков и не только (на анализ)
- [Черновик DS Studio](docs/ds-studio.md) — короткий бриф продукта
- [**Концепция**](docs/concept.md) — что это, все сущности и фичи, процесс работы, клиенты, планы
- [Макет UI](docs/ui-maket.html) — референс оболочки DS Studio
- [Архитектура](docs/architecture.md) · [Дорожная карта](docs/roadmap.md) · [Состояние](docs/state.md)
- [Идеи на будущее](docs/new-features.md) — заметки владельца (разобраны в концепции, §12)
- ADR-0001…0019 в [docs/adr/](docs/adr/) — от контракта ядра до команд, целей и встреч
- [AGENTS.md](AGENTS.md) — протокол работы агентов, роли, definition of done
- [Клиенты на uniffi](docs/clients-uniffi.md)

## Чего пока нет

- Встречи с голосом и экраном (LiveKit) — не начаты.
- Мобильное приложение на **Kotlin/Android** — есть биндинги и JVM-клиент, нет Android-приложения (iOS-клиент есть).
- Проверка на живой модели: всё протестировано на mock-провайдере; нужен `base_url` + ключ.
