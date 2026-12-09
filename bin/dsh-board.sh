#!/usr/bin/env bash
# Запуск демона с доской: сборка при необходимости, ожидание health, вывод адреса.
#
#   bin/dsh-board.sh          — запустить (в фоне) и напечатать URL
#   bin/dsh-board.sh status   — жив ли
#   bin/dsh-board.sh stop     — остановить
#   bin/dsh-board.sh logs     — последние строки лога
#   bin/dsh-board.sh token    — напечатать токен демона
#   bin/dsh-board.sh copy-token — скопировать токен в буфер обмена
#
# Каталог данных — .dsh-data внутри репозитория (в .gitignore), чтобы не трогать ~/Library
# и не мешать «настоящему» демону. Проекты для автосинхронизации — $DSH_PROJECTS_ROOT
# или ~/projects по умолчанию.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DATA="${DSH_BOARD_DATA:-$ROOT/.dsh-data}"
PORT="${DSH_BOARD_PORT:-7822}"
BIN="$ROOT/target/debug/dsh-server"
LOG="$DATA/server.log"
PIDFILE="$DATA/server.pid"
TOKENFILE="$DATA/server/token"

start() {
  if curl -s --max-time 1 "http://127.0.0.1:$PORT/v1/health" >/dev/null 2>&1; then
    echo "демон уже слушает http://127.0.0.1:$PORT"
    echo "доска: http://127.0.0.1:$PORT/board"
    return 0
  fi
  [ -x "$BIN" ] || cargo build -p dsh-server
  mkdir -p "$DATA"
  : > "$LOG"
  DSH_RUST_HOME="$DATA" nohup "$BIN" --bind "127.0.0.1:$PORT" >>"$LOG" 2>&1 &
  echo $! > "$PIDFILE"
  for _ in $(seq 1 100); do
    if curl -s --max-time 1 "http://127.0.0.1:$PORT/v1/health" >/dev/null 2>&1; then
      echo "демон слушает http://127.0.0.1:$PORT"
      echo "доска:  http://127.0.0.1:$PORT/board"
      echo "токен:  $TOKENFILE (для доски не нужен: localhost получает cookie)"
      echo "данные: $DATA"
      return 0
    fi
    sleep 0.2
  done
  echo "не поднялся за 20 c, смотри $LOG" >&2
  tail -20 "$LOG" >&2
  return 1
}

case "${1:-start}" in
  start) start ;;
  stop)
    if [ -f "$PIDFILE" ] && kill "$(cat "$PIDFILE")" 2>/dev/null; then
      echo "остановлен"
    else
      pkill -f "dsh-server --bind 127.0.0.1:$PORT" 2>/dev/null && echo "остановлен" || echo "не запущен"
    fi
    rm -f "$PIDFILE" ;;
  token)
    if [ -f "$TOKENFILE" ]; then
      cat "$TOKENFILE"
    else
      echo "токена нет: запусти $0 start" >&2
      exit 1
    fi ;;
  copy-token)
    if [ -f "$TOKENFILE" ]; then
      if command -v pbcopy >/dev/null 2>&1; then pbcopy < "$TOKENFILE" && echo "токен скопирован в буфер"; 
      elif command -v wl-copy >/dev/null 2>&1; then wl-copy < "$TOKENFILE" && echo "токен скопирован в буфер";
      else cat "$TOKENFILE"; fi
    else
      echo "токена нет: запусти $0 start" >&2
      exit 1
    fi ;;
  status)
    curl -s --max-time 2 "http://127.0.0.1:$PORT/v1/health" && echo || echo "не отвечает" ;;
  logs) tail -40 "$LOG" ;;
  *) echo "использование: $0 [start|stop|status|logs]" >&2; exit 2 ;;
esac
