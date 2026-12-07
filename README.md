# dsh-rust

Rust-реализация ядра [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness): агентский рантайм
(агентский цикл, провайдеры моделей, инструменты, сессии), CLI/headless, позже — HTTP API и расширения.

Референс архитектуры: `/Users/victor/projects/deepseek-harness` (TS-монорепо, Cordis-плагины).
Мы переносим *семантику*, а не буквальную структуру: сначала компактное ядро из нескольких крейтов,
затем расширяемость.

## Документы

- [Дорожная карта](docs/roadmap.md) — вехи M0…M6 и критерии готовности.
- [ADR-0001: архитектура](docs/adr/0001-architecture.md) — крейты, интерфейсы, зависимости, не-цели.
- [AGENTS.md](AGENTS.md) — протокол работы агентов, роли, definition of done.

## Быстрый старт (после M0)

```sh
cargo build
cargo test
cargo run -p dsh-cli -- --help
```

## Статус

M0 (каркас) — в работе.
