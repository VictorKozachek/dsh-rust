//! Секрет (API-ключ): доступ по явному запросу, безопасные `Debug`/`Display` и маска в выводе.
//!
//! Ключ никогда не попадает в `Debug`, `Display`, логи и JSON: [`Secret::expose`] — единственный
//! способ получить исходное значение, поэтому все места утечки видны поиском по имени метода.
//! Сериализация (`serde`) намеренно отдаёт **маску**, а не значение: вывод `dsh config show --json`
//! безопасен по построению, а не по договорённости. Обратное преобразование из JSON потеряет ключ —
//! это осознанное свойство write-only секрета (см. `docs/adr/0001-architecture.md`, п. 6).

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Маска, которая печатается вместо секрета.
pub const MASK: &str = "***";

/// Сколько первых символов секрета остаётся видимым в маске.
const VISIBLE_PREFIX: usize = 3;

/// Сколько последних символов секрета остаётся видимым в маске.
const VISIBLE_SUFFIX: usize = 4;

/// Минимальная длина секрета, для которой печатается частичная маска (`sk-…abcd`).
///
/// Для более коротких значений любая часть уже составляет слишком большую долю секрета.
const MIN_PARTIAL_MASK_LEN: usize = 12;

/// Секретное строковое значение (API-ключ, токен).
///
/// * [`Secret::expose`] — вернуть значение (единственный способ прочитать его);
/// * [`Secret::masked`] — маска для печати: первые [`VISIBLE_PREFIX`] и последние
///   [`VISIBLE_SUFFIX`] символа, если длина не меньше [`MIN_PARTIAL_MASK_LEN`], иначе [`MASK`];
/// * `Debug` → `Secret(***)`, `Display` → `***`, `Serialize` → маска.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// Обернуть значение в секрет.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Вернуть исходное значение.
    ///
    /// Вызывать только там, где секрет действительно нужен (HTTP-заголовок `Authorization`),
    /// и никогда — при печати и логировании.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Пустое значение: секрет не задан ни файлом, ни окружением.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Маска для вывода: `sk-…abcd` для длинных значений, [`MASK`] для коротких и пустых.
    ///
    /// Секрет длиной меньше [`MIN_PARTIAL_MASK_LEN`] символов маскируется полностью.
    pub fn masked(&self) -> String {
        let chars: Vec<char> = self.0.chars().collect();
        if chars.len() < MIN_PARTIAL_MASK_LEN {
            return MASK.to_owned();
        }
        let prefix: String = chars[..VISIBLE_PREFIX].iter().collect();
        let suffix: String = chars[chars.len() - VISIBLE_SUFFIX..].iter().collect();
        format!("{prefix}…{suffix}")
    }
}

impl fmt::Debug for Secret {
    /// Печатает только факт наличия секрета: `Secret(***)`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(")?;
        f.write_str(MASK)?;
        f.write_str(")")
    }
}

impl fmt::Display for Secret {
    /// Печатает маску [`MASK`]; исходное значение не выводится никогда.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(MASK)
    }
}

impl From<String> for Secret {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for Secret {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl Serialize for Secret {
    /// Сериализуется маска, а не значение — JSON-вывод не может утечь ключ.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.masked())
    }
}

impl<'de> Deserialize<'de> for Secret {
    /// Принимает строку как есть: ключ читается из файла конфига или env.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Длинный ключ: видимы первые 3 и последние 4 символа.
    const LONG: &str = "sk-0123456789abcdef";

    #[test]
    fn debug_and_display_never_contain_key() {
        let secret = Secret::new(LONG);
        assert_eq!(format!("{secret:?}"), "Secret(***)");
        assert_eq!(format!("{secret}"), "***");
        assert!(!format!("{secret:?}").contains("abcdef"));
        assert!(!format!("{secret}").contains("abcdef"));
    }

    #[test]
    fn expose_returns_original_value() {
        assert_eq!(Secret::new(LONG).expose(), LONG);
        assert!(Secret::default().is_empty());
        assert!(!Secret::new(LONG).is_empty());
    }

    #[test]
    fn masked_keeps_edges_for_long_values() {
        assert_eq!(Secret::new(LONG).masked(), "sk-…cdef");
    }

    #[test]
    fn masked_hides_short_values_completely() {
        // 11 символов — на один меньше порога частичной маски.
        for raw in ["", "a", "sk-short", "01234567890"] {
            assert_eq!(Secret::new(raw).masked(), MASK, "значение {raw:?}");
        }
    }

    #[test]
    fn masked_uses_char_boundaries() {
        // 12 символов кириллицы: срез по байтам упал бы на границе символа.
        let secret = Secret::new("ключключключ");
        assert_eq!(secret.masked(), "клю…ключ");
    }

    #[test]
    fn serialize_is_masked() {
        let secret = Secret::new(LONG);
        let json = serde_json::to_string(&secret).expect("секрет сериализуется");
        assert_eq!(json, "\"sk-…cdef\"");
        assert!(!json.contains("0123456789"));
    }

    #[test]
    fn deserialize_accepts_plain_string() {
        let secret: Secret = serde_json::from_str("\"sk-0123456789abcdef\"").expect("строка");
        assert_eq!(secret.expose(), LONG);
    }
}
