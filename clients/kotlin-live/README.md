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

## UI на Kotlin (Swing)

Окно «кто работает» на том же ядре: сводка, воркспейсы, сессии с состоянием, обновление из потока.

```sh
clients/kotlin-live/build.sh
DSH_ADDRESS=http://127.0.0.1:7900 DSH_TOKEN=$(cat ../../.demo-data/server/token) \
  java -cp .build/app.jar:/tmp/jna.jar:/tmp/kotlinx-coroutines.jar \
       -Djna.library.path=../../target/release UiMainKt
```

Проверка без экрана (headless-рендер того же экрана в PNG):

```sh
... UiMainKt --render /tmp/ui.png
```

![UI на Kotlin](../docs/images/kotlin-ui.png)

По пути пришлось заменить регулярки настоящим мини-парсером JSON (`src/Json.kt`): регулярки
находили заголовок и счётчики, но список сессий оставался пустым — UI выглядел рабочим и врал.

## Чего нет

- **Android-приложения нет**: это JVM-клиент (консоль + Swing), а не приложение для телефона.
  Для Android нужен Android SDK и Gradle; биндинги uniffi для Android собираются из того же `dsh-ffi`.
- Только наблюдение (обзор). Доска и чат — в десктопном и веб-клиентах.
