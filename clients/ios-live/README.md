# dsh-live (iOS) — мобильный клиент на общем ядре

Экран «кто работает»: воркспейсы и сессии с состоянием, счётчики, обновление из SSE-потока
`/v1/overview/events` через `dsh-ffi` (uniffi).

## Сборка

```sh
rustup target add aarch64-apple-ios-sim
clients/ios-live/build.sh          # .app для симулятора
clients/ios-live/build.sh --run    # собрать, поставить и запустить в симуляторе
```

Адрес и токен вводятся в приложении (кнопка «Настройки») и сохраняются в `UserDefaults`.
Для телефона на LAN: `bin/dsh-board.sh start` (демон на `0.0.0.0:7822`) и токен из `bin/dsh-board.sh token`.

## Проверка (сделана на реальном симуляторе)

```sh
export PATH="/tmp/dsh-rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"   # toolchain с rust-std для iOS
clients/ios-live/build.sh
xcrun simctl boot "iPhone 18 Pro"
xcrun simctl install booted clients/ios-live/.build/dsh-live.app
SIMCTL_CHILD_DSH_TOKEN="$(cat .demo-data/server/token)" \
SIMCTL_CHILD_DSH_ADDRESS="http://127.0.0.1:7900" \
  xcrun simctl launch booted local.dsh.live
xcrun simctl io booted screenshot /tmp/ios.png
```

Приложение в симуляторе подключилось к демо-стенду и показало картину:

![Мобильный клиент в симуляторе](../docs/images/ios-client.png)

Адрес и токен можно задать окружением (`DSH_ADDRESS`, `DSH_TOKEN` — через `SIMCTL_CHILD_*`) или
ввести в приложении (кнопка «Настройки», сохраняется в `UserDefaults`).

**Почему нет CI-джоба:** он был добавлен, но на macOS-раннере GitHub запуски отменяются через секунду
(раннер недоступен для этого аккаунта). Держать постоянно «отменённую» проверку хуже, чем её отсутствие:
сборка проверяется локально по шагам выше, результат — на скриншоте.

## Ограничения

- Только наблюдение: доска и чат — в вебе и десктопном клиенте.
- Только iOS; Android (Kotlin) — биндинги есть, приложения нет.
