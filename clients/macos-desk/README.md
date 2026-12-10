# dsh-desk — десктопный клиент (macOS, AppKit)

Окно «кто работает» на общем ядре `dsh-ffi` (uniffi): список воркспейсов и сессий с состоянием,
счётчики сверху, обновление из SSE-потока `/v1/overview/events`.

## Сборка и запуск

```sh
cargo build --release -p dsh-ffi                 # статическая библиотека ядра
bin/native-client.sh build                       # биндинги Swift + клиент macos-live
CLANG_MODULE_CACHE_PATH=$PWD/.build/clang-cache swiftc -O \
  -I FFI -Xcc -fmodule-map-file=FFI/dsh_ffiFFI.modulemap \
  Sources/dsh-desk/main.swift FFI/dsh_ffi.swift ../../target/release/libdsh_ffi.a \
  -framework AppKit -framework Security -framework CoreFoundation -o .build/dsh-desk

DSH_TOKEN=$(bin/demo.sh status >/dev/null && cat .demo-data/server/token) \
  .build/dsh-desk --url http://127.0.0.1:7900
```

## Проверка без дисплея

```sh
DSH_TOKEN=$(cat .demo-data/server/token) .build/dsh-desk --url http://127.0.0.1:7900 --self-check
# кадр обзора: сессий 2
#   backend: worker-1[idle] lead[idle]
```

`--self-check` не создаёт окно: подключается к сервису, ждёт первый кадр обзора, печатает и выходит.
Так клиент проверяется на машине без графической сессии (и в CI), а не «на глаз».

## Цели

Кнопка **«Цели»** в панели действий: окно со списком целей проекта и кнопками **утвердить**, **ПОЕХАЛИ**,
**стоп-кран**, «обновить». Проверка без окна:

```sh
.build/dsh-desk --url http://127.0.0.1:7900 --token "$(cat ../../.demo-data/server/token)" --goals-check
# цель: Пагинация [draft]
# утверждение: ok
# старт: ok
# стоп-кран: ok
```

## Действия (не только наблюдение)

```sh
.build/dsh-desk --url http://127.0.0.1:7900 --token "$(cat ../../.demo-data/server/token)" --action-check
# взял карточку: #004 Пагинация в GET /orders [in-progress]
# переместил: колонка теперь in-review
# доска: merged:#001 … | in-progress:#002 … | in-review:#004 …
```

`--action-check` проходит путь целиком через ядро: доски → `claim` (сервер проверяет WIP) → `move_card`
(сервер проверяет переход) → повторное чтение доски.

В окне то же самое — нижняя панель: «Взять работу», «Дальше», «Влить», «Назад» (действуют на выбранную
карточку справа).

## Чат с сессией

Выбери сессию слева → кнопка **«Чат»**: окно с историей (роль, текст, вызовы инструментов) и полем ввода.
История обновляется раз в 2 секунды.

Проверка без окна:

```sh
.build/dsh-desk --url http://127.0.0.1:7900 --token "$(cat ../../.demo-data/server/token)" --chat-check
# сессия s-…: истории до — 0
# отправлено: {"accepted":true, …}
# вид чата после отправки:
# [user] проверка связи
```

## Известные ограничения

- Окно **не проверено визуально** в этой среде: `screencapture` недоступен (нет прав на захват экрана).
  Сборка, запуск и получение кадров проверены через `--self-check`.
- Только macOS; Windows/Linux потребуют своего UI поверх того же `dsh-ffi`.
- Ответ ассистента появится только при настроенном провайдере: сейчас демо без ключа, ход завершается ошибкой провайдера, и в истории остаётся сообщение пользователя.
