# dsh-kotlin — Kotlin-клиент на общем ядре (JVM)

Проверяет то, что раньше было только обещанием: **сгенерированные Kotlin-биндинги uniffi действительно
вызывают нативное ядро**. Клиент подключается к демону, читает обзор (suspend-вызов) и печатает кадры
из SSE-потока.

## Сборка и запуск

Нужны: `kotlinc` (Kotlin 2.1), JNA, kotlinx-coroutines, собранная `libdsh_ffi.dylib`.

```sh
cargo build --release -p dsh-ffi
KOTLINC=/path/to/kotlinc JNA_JAR=/path/to/jna.jar COROUTINES_JAR=/path/to/kotlinx-coroutines.jar \
  clients/kotlin-live/build.sh run
```

Переменные: `DSH_ADDRESS` (по умолчанию `http://127.0.0.1:7900`), `DSH_TOKEN`.

## Проверено

```
$ DSH_ADDRESS=http://127.0.0.1:7900 DSH_TOKEN=$(cat .demo-data/server/token) \
    java -cp app.jar:jna.jar:kotlinx-coroutines.jar -Djna.library.path=target/release MainKt
overview(): сессий 2
подключено к http://127.0.0.1:7900
кадр: сессий 2, имена: demo, backend, backend, backend
остановлено
```

Два разных пути через одно ядро: `runBlocking { overview() }` (suspend-биндинг) и `watchOverview`
(колбэк из нативного потока).

## Чего нет

- **Android-приложения нет**: это JVM-клиент, а не UI для телефона. Для Android нужен Android SDK
  и Gradle; биндинги uniffi для Android собираются из того же `dsh-ffi`.
- Только наблюдение (обзор). Доска и чат — в десктопном и веб-клиентах.
