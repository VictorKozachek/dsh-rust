# Журнал сессии в референсном DSH: чтение, проекция, память

Источник: `~/projects/deepseek-harness/packages` (только чтение). Пути ниже — от корня этого репозитория. Дата: 2026-12-07.

## 1. Чтение лога и память
- Файл читается ЦЕЛИКОМ в память: `readStableFile` → `readFile(path)` + двойной `stat` ради стабильной ревизии (`session/session-persistence-jsonl/src/index.ts:302-314`), вызывается из `loadStored → readPrefix` (`:219-226`, `:320-355`).
- События накапливаются целиком: `SessionLogScanner` держит `events: SessionEvent[]` всех строк (`session-persistence-jsonl/src/format.ts:305-411`).
- Потолков нет: grep `maxEvents|MAX_EVENTS|maxBytes|MAX_LOG|sizeLimit` по `session/session-persistence*`, `core/session`, `api/session-controller` — совпадений нет (не найдено). Итог для 100k событий/500 МБ: Buffer файла + все события JS-объектами, предохранителя до OOM нет.
- Потоково читается только заголовок: `readFirstLine`/`readFirstZstdLine` по 8 КиБ (`index.ts:729-790`), поэтому `list()` логи не парсит (`:462-465`).
- SQLite-бэкенд: `loadStored` тянет ВСЕ строки через `.all()` (`session/session-persistence-sqlite/src/store.ts:128-146`); сик-способный `loadStoredFrom` (`:160-173`) задействован только в `readFrom` (`session-persistence/src/coordinator.ts:929-951`).
- `readRaw` копирует plaintext всех кадров и склеивает в строку — 3 копии содержимого (`session-persistence-jsonl/src/index.ts:262-292`).

## 2. zstd / буферизация
- Распаковка кадровая, не пофайловая: декодер — генератор по кадрам (`zstd.ts:137-`), приватный вариант переиспользует один 1 МиБ буфер (`zstd-private-decoder.ts:105-110`), распакованное целиком НЕ держится.
- НО сжатый файл лежит в памяти одним Buffer: `scanZstdFrames(buffer)` структурно сканирует весь файл ради границ кадров (`zstd.ts:47-...`), лимит `maxFrames` есть только для метаданных.
- Размер кадра = один durable-батч записи (`encodeEventBatch`, `index.ts:648-651`), а батч ограничен ВРЕМЕНЕМ: `writeBatchMaxDelayMs` = 200 мс (`session-persistence/src/coordinator.ts:31`), потолка по байтам нет.

## 3. Проекция и кэш
- Surface инкрементальна: `_processDelta` обрабатывает только новые события, `nodes` — массив seq (`core/session/src/surface.ts:398-459`).
- `deriveMessages` кэшируется по узлам (`derived`, `derivedNodes`, `derivedGeneration`); при `replace` (растёт `replaceGeneration`) кэш сбрасывается и пересчитывается ПОЛНОСТЬЮ (`core/session/src/index.ts:699-745`).
- Цена замены: `replacementRange` ищет `nodes.indexOf` — O(nodes) на replace (`core/session/src/surface.ts:246-266`) плюс deep-equal JSON для tool/result (`:273-318`).
- Кэш surface/deriveMessages живёт только в памяти, на диск не пишется (не найдено).
- Дисковый кэш — только состояния доменных проекций: домен `session_projcache`, layout `per-record`, строки `(key → {ver, seq, val})` (`session/session-projection-cache/src/spec.ts:15-70`); пишется на создании, `turn/end`, disposal + пороги `writeEveryEvents`/`writeIntervalMs` (`session-projection-cache/src/index.ts:38-60`); инвалидация по `ver` и identity `{createdAt, cwd}` (`spec.ts:38-47`).
- Реестр проекций — память без вытеснения: «Registry cells live in memory only», «No cache-side cold refold» (`session/session-projection/README.md`, `session-projection-cache/README.md`, Known Limitations).
- `restoreFloor` = один event ниже минимального watermark; отсутствующая/несозвучная строка тянет floor в 0 → полный пересчёт (`docs/subsystems/session-projection.md:255-270`).

## 4. Память рантайма и лимиты вывода
- Каждая дельта стрима — отдельное событие лога: `session.append('assistant/chunk', ...)` (`core/agent-loop/src/agent.ts:368`); упаковка в `*-chunks` — только на границе хранения/транспорта, в `Session.events` дельты остаются по одной (`core/session/src/chunk-rows.ts:1-20`).
- `session.events` — копия массива, инвалидируется каждым append (`core/session/src/index.ts:548-560`, `:641`); `deriveMessages()` отдаёт новую копию массива на каждый вызов (`:744`) и вызывается ежешагово (`core/agent-loop/src/agent.ts:355`).
- Write-behind: `structuredClone(event)` в очередь (`session-persistence/src/write-behind.ts:52`), затем `snapshotJsonValue(events)` в `coordinator.append` (`coordinator.ts:699`) — 2 лишние глубокие копии на батч.
- LRU подготовленных сессий: capacity 5 ЗАПИСЕЙ (не байт), каждая — целая Session со всеми событиями (`coordinator.ts:28`; вытеснение по счётчику — `preparations.ts:342-352`).
- Spill: `maxInlineBytes: 50000` (`bundle/base/cordis.patch.yml:393-396`), без настройки плагин — no-op (`spill/spill-policy/src/index.ts:111-121`), полный текст в файл, в контекст — превью (`:1-20`).
- Прунер tool-результатов: 8192 / head 4096 / tail 1024 (`cordis.patch.yml:404-409`), результат — `replace`-событие.
- `read`: 2000 символов на строку, 50 КиБ на вызов (`fs/tool-fs/src/read-render.ts:11-14`); `output-retention`: head/tail/headTail в байтах, окно ≈ `prefixCap + tailBytes + чанк` (`util/output-retention/src/index.ts:238-244`).
- Inbox в памяти — только непотреблённые сообщения, восстанавливаются из `agent/inbox/spliced` (`core/agent/src/inbox.ts:31-44`).

## 5. Компакция
- Триггеры: давление на границе шага (`thresholdRatio` 0.8, `compaction/compaction-basic/src/config.ts:20`), overflow провайдера, вручную `/compact` (`compaction-basic/src/index.ts:134-160`; `compaction/command-compact`).
- Пишет `compaction/start`, `compaction/summary`, затем `user/message` с `surfaceOp: {op:'replace', start, end}` и `sourceEventSeqs` (`compaction-basic/src/region.ts:436-478`).
- В логе ничего не удаляется: `replace` лишь затеняет узлы поверхности (`core/session/src/surface.ts:64-68`, `:350-379`). «Nothing deletes session files» (`session/session-persistence-jsonl/README.md`), «No deletion or historical compaction» (`session-persistence-sqlite/README.md`) — Known Limitations. Следствие: компакция УВЕЛИЧИВАЕТ лог, следующее холодное чтение читает и затенённое.
- Хвост сохраняется дословно: `retainRatio` 0.16 (`compaction-basic/src/config.ts:23`).

## 6. Отдача истории клиенту
- `page()` валидирует `throughSeq`/`beforeSeq`/`maxMessages` (по умолчанию 50 — `api/session-controller/src/history.ts:25`), затем `sourceFor → observeSession` отдаёт ПОЛНЫЙ лог (`session-query/session-query/src/observation.ts:52-120`); нарезка — уже в памяти (`paginate`, `api/session-controller/src/history.ts:290-314`). Пагинация режет транспорт, а не чтение.
- `follow` отдаёт снапшот тоже через `paginate` по полному логу, затем живой поток по seq (`api/session-controller/src/history.ts:88-172`); после снапшота cold-сессия PROMOTE-ится в живую (`:143-151`) — полный лог остаётся в памяти процесса.
- Клиент копит окно без потолка: `prepend`/rope (`api/session-controller/src/client/sessions/session.ts:350-370`, `:client/contract/events.ts:133`).
- Каждая страница — новый полный read, если prepared-кэш (LRU 5) не попал.

## 7. Known limitations (код vs рекомендация)
- Гарантировано кодом: один живой писатель на сессию; неизменяемая версия формата v0 без миграции; плоский layout не читается; zstd-лог не построчно читаем; нет API удаления; `list()` непагинирован (`session/session-persistence/README.md`, Known Limitations).
- Осознанные компромиссы (не запреты): «Exact reads replay whole logs», «Literal text scan, not full-text search» (`session-query/session-query/README.md`); «Synchronous query execution» блокирует поток, «Single-owner derived index» (`session-query/session-query-sqlite/README.md`); «Interval throttle is per-session coarse» (`session-projection-cache/README.md`).
- Не найдено: потолки байт/событий на чтение, бюджет памяти проекции, дисковый кэш surface, инкрементальное чтение хвоста JSONL. Искал: grep `maxEvents|MAX_EVENTS|maxBytes|MAX_LOG|sizeLimit` в `packages/session/**`, `packages/core/session`, `packages/api/session-controller` + Known Limitations этих README.
- Не проверено: замеры потребления (бенчмарков не читал); поведение web-фронта на тысячах страниц; `session/session-log-deepseek`, `session-stats` не разбирал; фактические размеры кадров на живой сессии не мерил.

## Что мы обязаны сделать иначе
1. Читать лог потоково (итератор по кадрам/строкам), не `readFile` целиком; жёсткий потолок байт-на-чтение с типизированной ошибкой вместо OOM.
2. Не держать полный сжатый Buffer: подавать файл в zstd-декодер блоками, сохранив кадровую распаковку.
3. Сайдкар-индекс `seq → (offset, length)` кадра, чтобы страница «до beforeSeq» читала хвост, а не весь лог (в референсе нет).
4. Бюджетировать кэши в БАЙТАХ: LRU подготовленных сессий и кэш проекции — по памяти, с потолком и метрикой.
5. Не создавать событие на каждый токен стрима: агрегировать дельты в памяти, хранить чанки упакованными и в памяти.
6. Не копировать массивы на горячем пути: `events`/`deriveMessages` без O(n)-копии на append/шаг (снапшот с версией либо разделяемый слайс).
7. Ограничивать write-behind очередь по байтам/событиям, а не только окном 200 мс; при переполнении — спил или отказ.
8. Компакция должна уменьшать носитель (перезапись/GC/чекпоинт), а не только затенять узлы; плюс лимит «лог после компакции ≤ X».
9. Пагинация API должна резать ЧТЕНИЕ: курсор = позиция кадра, запрос — суффикс лога.
10. Все потолки (log bytes on load, max events, бюджет проекции, размер кадра) — в конфиг, с проверкой на старте и метриками чтения.
