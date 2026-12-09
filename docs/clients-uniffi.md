# Клиенты на общем ядре (uniffi)

Ядро для нативных клиентов — крейт `dsh-ffi`. Он не переопределяет протокол, а оборачивает `/v1`:
авторизация, пути, ошибки, JSON. UI нативный (Swift/Kotlin), логика протокола одна.

## Что экспортируется

`DshClient(baseUrl, token)` с методами (все асинхронные, возвращают JSON-строку):

| Метод | Что делает |
|---|---|
| `health()` | проверка сервиса |
| `overview()` | снимок «кто работает»: сессии по воркспейсам, счётчики |
| `boards()` / `board(id)` | доски и доска с карточками |
| `move_card(cardId, to, actor)` | перемещение карточки (правила проверяет сервер) |
| `claim(boardId, role, owner)` | взять следующую работу роли |
| `sessions()` | сессии |
| `teams()` / `team_status(id)` | команды и статус команды |
| `send_message(workspaceId, from, to, body)` | сообщение по имени сессии |
| `watch_overview(listener)` | живой поток обзора через SSE; возвращает `OverviewWatch` |

Ошибки типизированы: `FfiError.Network` (нет сети/таймаут), `FfiError.Http {status, detail}`
(problem+json от сервера), `FfiError.Config` (пустой или неверный адрес). У ошибки есть `code()`:
`network`, `http_<status>`, `config` — клиент решает, что делать, не разбирая текст.

**Почему JSON-строки, а не десятки FFI-типов:** контракт — это протокол `/v1` (ADR-0002). Каждое новое
поле в протоколе не должно требовать правки FFI-слоя и пересборки всех клиентов; кроме того, JSON —
единственный формат, который одинаково читается Swift, Kotlin и вебом.

## Генерация биндингов

```sh
bin/bindings.sh            # kotlin + swift в ./bindings
bin/bindings.sh kotlin
```

Нужен только при сборке нативных приложений: демон и веб-клиент от биндингов не зависят.

## Kotlin (Android)

```kotlin
val client = DshClient("http://192.168.1.52:7822", token)
val overview = Json.parseToJsonElement(client.overview())
```

Сгенерированный интерфейс: `uniffi.dsh_ffi.DshClientInterface` — методы `suspend`, читаются из `Dispatchers.IO`.

## Swift (iOS/macOS)

```swift
let client = try DshClient(baseUrl: "http://192.168.1.52:7822", token: token)
let json = try await client.overview()
```

В Xcode: добавить `dsh_ffiFFI.xcframework` (из `libdsh_ffi.a`) и сгенерированный `dsh_ffi.swift`.

## Чего ещё нет

- SSE-потока в FFI (`/v1/overview/events`): сейчас клиенту нужно опрашивать `overview()`.
  Следующий шаг — `watch_overview(callback)` через uniffi-callbacks.
- Загрузки файлов/артефактов и стриминга текста хода.
