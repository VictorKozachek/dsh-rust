//! Веб-клиент DSH: статические файлы, встроенные в бинарь (M10).
//!
//! Без сборки и без npm: три файла (`index.html`, `app.js`, `styles.css`) компилируются внутрь демона и
//! отдаются по `/app`. Клиент ходит только по `/v1`, токен держит в `localStorage`.

/// Страница приложения.
pub const INDEX_HTML: &str = include_str!("../web/index.html");

/// Версия ассетов: короткий хэш их содержимого. Меняется при правке файлов — браузер не отдаёт старое.
#[must_use]
pub fn asset_version() -> &'static str {
    static VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    VERSION.get_or_init(|| {
        fn hash(bytes: &[u8]) -> u64 {
            let mut value: u64 = 0xcbf2_9ce4_8422_2325;
            for byte in bytes {
                value ^= u64::from(*byte);
                value = value.wrapping_mul(0x0000_0100_0000_01b3);
            }
            value
        }
        let mut acc = hash(APP_JS.as_bytes()) ^ hash(STYLES_CSS.as_bytes());
        acc ^= hash(INDEX_HTML.as_bytes());
        format!("{acc:016x}")
    })
}

/// Страница с проставленной версией ассетов (вместо плейсхолдера `__ASSET_VERSION__`).
#[must_use]
pub fn index_html() -> String {
    INDEX_HTML.replace("__ASSET_VERSION__", asset_version())
}
/// Скрипт приложения.
pub const APP_JS: &str = include_str!("../web/app.js");
/// Стили приложения.
pub const STYLES_CSS: &str = include_str!("../web/styles.css");
