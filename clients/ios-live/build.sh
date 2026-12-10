#!/usr/bin/env bash
# Сборка iOS-приложения (симулятор) на общем ядре dsh-ffi.
#
# Требуется Xcode и rust-std для iOS-симулятора:
#   rustup target add aarch64-apple-ios-sim
#
#   clients/ios-live/build.sh            — собрать .app для симулятора
#   clients/ios-live/build.sh --run      — собрать, поставить в симулятор и запустить
#
# Скрипт ничего не подписывает по-настоящему: ad-hoc подпись достаточна для симулятора.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
HERE="$ROOT/clients/ios-live"
TARGET="${DSH_IOS_TARGET:-aarch64-apple-ios-sim}"
BUILD="$HERE/.build"
APP="$BUILD/dsh-live.app"
SDK="$(xcrun --sdk iphonesimulator --show-sdk-path)"

mkdir -p "$BUILD"

echo "== ядро: dsh-ffi для $TARGET"
cargo build --release -p dsh-ffi --target "$TARGET"
LIB="$ROOT/target/$TARGET/release/libdsh_ffi.a"
[ -f "$LIB" ] || { echo "нет $LIB — установлен ли rust-std?" >&2; exit 1; }

echo "== биндинги Swift"
rm -rf "$HERE/FFI"; mkdir -p "$HERE/FFI"
cargo run -q -p dsh-ffi --features bindgen --bin uniffi-bindgen -- \
  generate --library "$ROOT/target/$TARGET/release/libdsh_ffi.dylib" \
  --language swift --out-dir "$HERE/FFI" >/dev/null

echo "== сборка приложения"
rm -rf "$APP"; mkdir -p "$APP"
CLANG_MODULE_CACHE_PATH="$BUILD/clang-cache" swiftc -O \
  -sdk "$SDK" -target "${TARGET/aarch64-apple-ios-sim/arm64-apple-ios18.0-simulator}" \
  -I "$HERE/FFI" -Xcc -fmodule-map-file="$HERE/FFI/dsh_ffiFFI.modulemap" \
  "$HERE/Sources/DshLiveApp.swift" "$HERE/FFI/dsh_ffi.swift" "$LIB" \
  -framework SwiftUI -framework UIKit -framework Security -framework CoreFoundation \
  -o "$APP/dsh-live"
cp "$HERE/Info.plist" "$APP/Info.plist"
codesign --force --sign - "$APP" >/dev/null 2>&1 || true
echo "готово: $APP"

if [ "${1:-}" = "--run" ]; then
  DEVICE="${DSH_IOS_DEVICE:-iPhone 18 Pro}"
  xcrun simctl boot "$DEVICE" 2>/dev/null || true
  xcrun simctl install booted "$APP"
  xcrun simctl launch booted local.dsh.live
  echo "запущено в симуляторе «$DEVICE»"
fi
