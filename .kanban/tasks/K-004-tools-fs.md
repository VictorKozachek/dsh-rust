---
id: K-004
title: Инструменты read_file / write_file / list_dir + path-policy
status: merged
owner: lead (solo)
depends: [K-001]
touches: [crates/dsh-tools]
---

## Цель

Крейт `dsh-tools`: реестр инструментов, три первых инструмента работы с файлами и политика доступа,
не позволяющая выйти за пределы workspace.

## Критерии приёмки

- [ ] `ToolRegistry` (register/lookup/specs) + `ToolPolicy { root: PathBuf, allow_write: bool, max_output_bytes: usize }`.
- [ ] `ToolContext { cwd: PathBuf, policy: &ToolPolicy, cancel: CancellationToken }` — инструменты не читают env/глобальное состояние.
- [ ] `read_file(path, offset?, limit?)`: нумерация строк в выводе, бинарный файл → ошибка `NotText`, отсутствие файла → `NotFound`,
      усечение по `max_output_bytes` с пометкой об усечении.
- [ ] `write_file(path, content)`: создаёт родительские директории, атомарная запись (temp + rename), возвращает байты/строки;
      при `allow_write=false` — ошибка `Denied`.
- [ ] `list_dir(path?)`: сортировка, размеры, пометка директорий `/`, скрытые файлы включаются с флагом.
- [ ] Политика: путь канонизируется; `..` и симлинки, ведущие за `root`, → `Denied`; выход за root в `write_file` — `Denied` даже при allow_write.
- [ ] Схемы параметров — валидный JSON Schema (`type: object`, `required`), описания по-английски, короткие.
- [ ] Тесты: happy path по каждому инструменту, отказ политики (`../`, симлинк наружу), усечение вывода, невалидные аргументы → `ToolError::InvalidArgs`.
- [ ] `cargo fmt/clippy -D warnings/test` зелёные.

## Заметки

- Ошибки: `ToolError` (thiserror): NotFound, NotText, Denied, InvalidArgs, Io, TooLarge.
- Возврат в `ToolOutput { content, is_error }` — текст для модели, без JSON-обёрток (модели так проще).

## Итог (2026-12-08)
Крейт `dsh-tools`: `ToolPolicy` (канонизация корня, отказ на `..`, абсолютные пути, симлинки наружу,
запрет записи, предел вывода), `ReadFile` (нумерация строк, offset/limit, отказ на двоичных и не-UTF8),
`WriteFile` (создание каталогов, атомарная замена через temp+rename, учёт политики), `ListDir` (сортировка,
`/` у каталогов, размеры), `ToolRegistry` (регистрация, схемы, вызов по имени).

Проверки: 20 unit + doctest, включая симлинк наружу, `..`, запись при read-only, усечение вывода,
двоичный файл, невалидные аргументы. Всего в workspace 155 тестов.
