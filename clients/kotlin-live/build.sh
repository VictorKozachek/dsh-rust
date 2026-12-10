#!/usr/bin/env bash
# Сборка и запуск Kotlin-клиента на общем ядре (uniffi + JNA).
#
# Нужны: kotlinc (Kotlin compiler), JNA, собранная libdsh_ffi.dylib.
#
#   clients/kotlin-live/build.sh          — собрать app.jar
#   clients/kotlin-live/build.sh run      — собрать и запустить (DSH_ADDRESS/DSH_TOKEN)
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
HERE="$ROOT/clients/kotlin-live"
BUILD="$HERE/.build"
JNA="${JNA_JAR:-/tmp/jna.jar}"
COROUTINES="${COROUTINES_JAR:-/tmp/kotlinx-coroutines.jar}"
KOTLINC="${KOTLINC:-kotlinc}"

mkdir -p "$BUILD"
[ -f "$JNA" ] || { echo "нет JNA: скачай jna-5.14.0.jar в $JNA или задай JNA_JAR" >&2; exit 1; }
# Биндинги uniffi используют kotlinx-coroutines (suspendCancellableCoroutine) для асинхронных вызовов.
[ -f "$COROUTINES" ] || { echo "нет kotlinx-coroutines: задай COROUTINES_JAR" >&2; exit 1; }

cargo run -q -p dsh-ffi --features bindgen --bin uniffi-bindgen -- \
  generate --library "$ROOT/target/release/libdsh_ffi.dylib" --language kotlin --out-dir "$BUILD/kt" >/dev/null
LIB="$ROOT/target/release/libdsh_ffi.dylib"
[ -f "$LIB" ] || { echo "нет $LIB — собери: cargo build --release -p dsh-ffi" >&2; exit 1; }

if ! "$KOTLINC" -cp "$JNA:$COROUTINES" "$BUILD/kt/uniffi/dsh_ffi/dsh_ffi.kt" "$HERE/src/Main.kt" "$HERE/src/UiMain.kt" "$HERE/src/Json.kt" \
  -include-runtime -d "$BUILD/app.jar" >"$BUILD/kotlinc.log" 2>&1; then
  grep -v "^warning:" "$BUILD/kotlinc.log" | tail -20 >&2
  echo "компиляция не удалась (полный лог: $BUILD/kotlinc.log)" >&2
  exit 1
fi
echo "собрано: $BUILD/app.jar"

if [ "${1:-}" = "run" ]; then
  java -cp "$BUILD/app.jar:$JNA:$COROUTINES" -Djna.library.path="$ROOT/target/release" MainKt
fi
