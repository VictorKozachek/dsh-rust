#!/usr/bin/env bash
# Что видит плагин dsh-kanban в этой рабочей директории.
#
#   bin/kanban-doctor.sh [каталог]
#
# Печатает: есть ли .kanban/tasks, сколько .md, сколько карточек разбирается
# парсером плагина (если рядом лежит его исходник), распределение по колонкам.
set -euo pipefail

ROOT="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"
TASKS="$ROOT/.kanban/tasks"
PLUGIN="${DSH_KANBAN_PLUGIN:-$HOME/projects/dsh-kanban/dsh-kanban/lib/watcher-core.js}"

echo "рабочая директория: $ROOT"
if [ -d "$TASKS" ]; then
  COUNT=$(find "$TASKS" -maxdepth 1 -name '*.md' | wc -l | tr -d ' ')
  echo "каталог карточек:   $TASKS ($COUNT .md)"
else
  echo "каталог карточек:   ОТСУТСТВУЕТ ($TASKS)"
  [ -d "$ROOT/.kanban/cards" ] && echo "  но есть .kanban/cards — плагин его не читает, переименуй в tasks"
  exit 1
fi
[ -f "$ROOT/.kanban/board.json" ] && echo "board.json:         $(tr -d '\n ' < "$ROOT/.kanban/board.json")" || echo "board.json:         нет (minTodo=1 по умолчанию)"

if [ ! -f "$PLUGIN" ]; then
  echo "парсер плагина:     не найден ($PLUGIN) — пропускаю разбор"
  exit 0
fi

node --input-type=module - "$TASKS" "$PLUGIN" <<'JS'
import fs from "node:fs";
import path from "node:path";
const [dir, plugin] = process.argv.slice(2);
const { parseCard, normalizeStatus } = await import(plugin);
const counts = {};
const broken = [];
for (const name of fs.readdirSync(dir).filter((n) => n.endsWith(".md")).sort()) {
  const card = parseCard(fs.readFileSync(path.join(dir, name), "utf8"));
  if (card.broken) { broken.push(name); continue; }
  const status = typeof normalizeStatus === "function" ? normalizeStatus(card.status) : card.status;
  counts[status] = (counts[status] || 0) + 1;
}
const total = Object.values(counts).reduce((a, b) => a + b, 0);
console.log(`разобрано карточек: ${total}${broken.length ? `, битых: ${broken.length}` : ""}`);
console.log("по колонкам:", JSON.stringify(counts));
if (broken.length) console.log("битые:", broken.join(", "));
JS
