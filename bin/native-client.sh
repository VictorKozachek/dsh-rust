#!/usr/bin/env bash
# Нативный клиент (Swift) поверх общего ядра dsh-ffi.
#
#   bin/native-client.sh build         — сгенерировать биндинги и собрать
#   bin/native-client.sh run <url>     — запустить против сервиса (токен из bin/dsh-board.sh token)
#
# Собираем через swiftc, а не SwiftPM: SwiftPM пишет кэши в ~/Library и /var/folders, что в
# песочнице запрещено. Модульный кэш clang держим внутри репозитория.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
CLIENT="$ROOT/clients/macos-live"
LIB="$ROOT/target/release/libdsh_ffi.a"
OUT="${DSH_CLIENT_OUT:-$CLIENT/.build/dsh-live}"

build() {
  cargo build --release -p dsh-ffi
  [ -f "$LIB" ] || { echo "нет $LIB" >&2; exit 1; }
  local tmp; tmp="$(mktemp -d)"
  cargo run -q -p dsh-ffi --features bindgen --bin uniffi-bindgen -- \
    generate --library target/release/libdsh_ffi.dylib --language swift --out-dir "$tmp" >/dev/null
  cp "$tmp"/* "$CLIENT/FFI/"
  rm -rf "$tmp"
  mkdir -p "$CLIENT/.build/clang-cache"
  CLANG_MODULE_CACHE_PATH="$CLIENT/.build/clang-cache" swiftc -O \
    -I "$CLIENT/FFI" -Xcc -fmodule-map-file="$CLIENT/FFI/dsh_ffiFFI.modulemap" \
    "$CLIENT/Sources/dsh-live/main.swift" "$CLIENT/Sources/dsh-live/signal.swift" \
    "$CLIENT/FFI/dsh_ffi.swift" "$LIB" \
    -framework Security -framework CoreFoundation \
    -o "$OUT"
  echo "собрано: $OUT"
}

case "${1:-build}" in
  build) build ;;
  run)
    shift
    [ -x "$OUT" ] || build
    URL="${1:-http://127.0.0.1:7822}"
    TOKEN="${DSH_TOKEN:-$(cat "${DSH_RUST_HOME:-$ROOT/.dsh-data}/server/token" 2>/dev/null || true)}"
    [ -n "$TOKEN" ] || { echo "нет токена: bin/dsh-board.sh token" >&2; exit 1; }
    DSH_TOKEN="$TOKEN" "$OUT" "$URL" ;;
  *) echo "использование: $0 [build|run <url>]" >&2; exit 2 ;;
esac
