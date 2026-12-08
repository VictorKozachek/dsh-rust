#!/usr/bin/env bash
# Зарегистрировать доску проекта в конфиге плагина dsh-kanban (DSH Web).
#
#   bin/kanban-register.sh [путь-к-проекту]
#
# Плагин берёт список досок из `boards:` в ~/.dsh/cordis.patch.yml — проект, которого там нет,
# не попадает в обход досок (наряды, сводки), даже если `.kanban/tasks` у него есть.
# Скрипт идемпотентен: если путь уже в списке — ничего не меняет. Перед правкой делает бэкап.
set -euo pipefail

PROJECT="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"
CONFIG="${KANBAN_CONFIG:-$HOME/.dsh/cordis.patch.yml}"

[ -f "$CONFIG" ] || { echo "нет $CONFIG" >&2; exit 1; }
[ -d "$PROJECT/.kanban/tasks" ] || { echo "нет $PROJECT/.kanban/tasks — нечего регистрировать" >&2; exit 1; }

python3 - "$PROJECT" "$CONFIG" <<'PY'
import sys, shutil, time, pathlib
project, config = sys.argv[1], pathlib.Path(sys.argv[2])
text = config.read_text()
if project in text:
    print(f"уже зарегистрировано: {project}")
    sys.exit(0)
lines = text.split("\n")
try:
    start = next(i for i, line in enumerate(lines) if line.strip() == "- id: ui-kanban")
except StopIteration:
    print("в конфиге нет ряда `- id: ui-kanban`", file=sys.stderr)
    sys.exit(2)
# вставляем в конец списка boards: последняя строка с отступом "- /..." до строки с меньшим отступом
in_boards = False
insert_at = None
for i in range(start, len(lines)):
    stripped = lines[i].strip()
    if stripped.startswith("boards:"):
        in_boards = True
        continue
    if in_boards:
        if stripped.startswith("- /"):
            insert_at = i + 1
            continue
        break
if insert_at is None:
    print("не нашёл список `boards:` рядом с ui-kanban", file=sys.stderr)
    sys.exit(3)
backup = config.with_suffix(config.suffix + f".bak-{time.strftime('%Y%m%d-%H%M%S')}")
shutil.copyfile(config, backup)
lines.insert(insert_at, f"      - {project}")
config.write_text("\n".join(lines))
print(f"добавлено в boards: {project}")
print(f"бэкап: {backup}")
print("перезапусти DSH Web, чтобы плагин перечитал конфиг")
PY
