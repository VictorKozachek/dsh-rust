//! Генератор биндингов uniffi (Kotlin/Swift):
//!
//! ```sh
//! cargo run -p dsh-ffi --features bindgen --bin uniffi-bindgen -- \
//!   generate --library target/debug/libdsh_ffi.dylib --language kotlin --out-dir out/kotlin
//! ```

fn main() {
    uniffi::uniffi_bindgen_main();
}
