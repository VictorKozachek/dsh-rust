//! Веб-клиент DSH: статические файлы, встроенные в бинарь (M10).
//!
//! Без сборки и без npm: три файла (`index.html`, `app.js`, `styles.css`) компилируются внутрь демона и
//! отдаются по `/app`. Клиент ходит только по `/v1`, токен держит в `localStorage`.

/// Страница приложения.
pub const INDEX_HTML: &str = include_str!("../web/index.html");
/// Скрипт приложения.
pub const APP_JS: &str = include_str!("../web/app.js");
/// Стили приложения.
pub const STYLES_CSS: &str = include_str!("../web/styles.css");
