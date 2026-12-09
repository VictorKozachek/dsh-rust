#!/usr/bin/env bash
# Генерация биндингов для мобильных и десктопных клиентов (uniffi).
#
#   bin/bindings.sh [kotlin|swift|all]
#
# Собирает cdylib/staticlib и генерирует биндинги в ./bindings/<язык>.
# Нужны только для сборки нативных приложений; сам демон от них не зависит.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
LANG_KIND="${1:-all}"

case "$(uname -s)" in
  Darwin) LIB="target/release/libdsh_ffi.dylib" ;;
  Linux) LIB="target/release/libdsh_ffi.so" ;;
  *) echo "неизвестная платформа: $(uname -s)" >&2; exit 1 ;;
esac

cargo build --release -p dsh-ffi
[ -f "$LIB" ] || { echo "не нашёл $LIB" >&2; exit 1; }

generate() {
  local language="$1"; local out="$2"
  mkdir -p "$out"
  cargo run -q -p dsh-ffi --features bindgen --bin uniffi-bindgen -- \
    generate --library "$LIB" --language "$language" --out-dir "$out"
  echo "готово: $out"
}

if [ "$LANG_KIND" = "kotlin" ] || [ "$LANG_KIND" = "all" ]; then generate kotlin bindings/kotlin; fi
if [ "$LANG_KIND" = "swift" ] || [ "$LANG_KIND" = "all" ]; then generate swift bindings/swift; fi
