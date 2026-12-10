#!/usr/bin/env bash
# Демо-стенд: демон на синтетических проектах, реальные каталоги не трогаются.
#
#   bin/demo.sh start    — поднять демо (fixtures/demo) на 127.0.0.1:7900
#   bin/demo.sh stop     — остановить
#   bin/demo.sh status   — жив ли
#   bin/demo.sh reset    — снести демо-данные и поднять заново
#
# Данные — .demo-data (в .gitignore), проекты — fixtures/demo. Переменные:
#   DSH_DEMO_PORT (7900), DSH_DEMO_DATA (.demo-data).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PORT="${DSH_DEMO_PORT:-7900}"
DATA="${DSH_DEMO_DATA:-$ROOT/.demo-data}"
FIXTURES="$ROOT/fixtures/demo"
BIN="$ROOT/target/debug/dsh-server"
LOG="$DATA/server.log"
PID="$DATA/server.pid"

start() {
  [ -x "$BIN" ] || cargo build -p dsh-server
  mkdir -p "$DATA"
  : > "$LOG"
  DSH_RUST_HOME="$DATA" DSH_PROJECTS_ROOT="$FIXTURES" \
    nohup "$BIN" --bind "127.0.0.1:$PORT" >>"$LOG" 2>&1 &
  echo $! > "$PID"
  for _ in $(seq 1 100); do
    if curl -s --max-time 1 "http://127.0.0.1:$PORT/v1/health" >/dev/null 2>&1; then
      echo "демо поднято: http://127.0.0.1:$PORT/app"
      echo "проекты: $FIXTURES (backend, frontend)"
      echo "данные:  $DATA"
      python3 "$ROOT/bin/demo-seed.py" "http://127.0.0.1:$PORT" "$(cat "$DATA/server/token")" >/dev/null 2>&1 || true
      return 0
    fi
    sleep 0.2
  done
  echo "не поднялось, смотри $LOG" >&2
  tail -20 "$LOG" >&2
  return 1
}

case "${1:-start}" in
  start) start ;;
  reset)
    [ -f "$PID" ] && kill "$(cat "$PID")" 2>/dev/null || true
    pkill -f "dsh-server --bind 127.0.0.1:$PORT" 2>/dev/null || true
    rm -rf "$DATA"; start ;;
  stop)
    if [ -f "$PID" ] && kill "$(cat "$PID")" 2>/dev/null; then echo "остановлено";
    else pkill -f "dsh-server --bind 127.0.0.1:$PORT" 2>/dev/null && echo "остановлено" || echo "не запущено"; fi
    rm -f "$PID" ;;
  status) curl -s --max-time 2 "http://127.0.0.1:$PORT/v1/health" && echo || echo "не отвечает" ;;
  *) echo "использование: $0 [start|stop|status|reset]" >&2; exit 2 ;;
esac
