//! Вычисление стандартных путей проекта.
//!
//! Базы берутся из [`dirs`] (XDG на Linux, `~/Library` на macOS, `%APPDATA%` на Windows),
//! внутрь добавляется [`APP_DIR`]. Результат всегда абсолютный: относительный путь из env
//! достраивается до текущего каталога — иначе конфигурация зависела бы от `cwd` потребителя.

use std::path::{Path, PathBuf};

/// Имя каталога проекта внутри стандартных каталогов пользователя.
pub(crate) const APP_DIR: &str = "dsh-rust";

/// Привести путь к абсолютному виду.
///
/// Относительный путь достраивается до текущего каталога. Если текущий каталог недоступен
/// (каталог удалён, нет прав), путь возвращается как есть: вызывающая сторона не должна падать
/// из-за диагностики путей.
pub(crate) fn absolutize(path: &Path) -> PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    match std::env::current_dir() {
        Ok(cwd) => cwd.join(path),
        Err(_) => path.to_path_buf(),
    }
}

/// Каталог конфигурации проекта: `dirs::config_dir()/dsh-rust`.
pub(crate) fn config_dir() -> PathBuf {
    base(dirs::config_dir()).join(APP_DIR)
}

/// Каталог данных проекта по умолчанию: `dirs::data_dir()/dsh-rust`.
pub(crate) fn data_dir() -> PathBuf {
    base(dirs::data_dir()).join(APP_DIR)
}

/// База стандартного каталога; при отсутствии (нет `HOME`) — текущий каталог.
fn base(dir: Option<PathBuf>) -> PathBuf {
    match dir {
        Some(dir) => dir,
        None => absolutize(Path::new(".")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_dir_is_platform_dir_with_app_suffix() {
        let expected = base(dirs::config_dir()).join(APP_DIR);
        assert_eq!(config_dir(), expected);
        assert!(config_dir().is_absolute(), "{:?}", config_dir());
        assert!(config_dir().ends_with(APP_DIR));
    }

    #[test]
    fn data_dir_is_platform_dir_with_app_suffix() {
        assert_eq!(data_dir(), base(dirs::data_dir()).join(APP_DIR));
        assert!(data_dir().is_absolute(), "{:?}", data_dir());
    }

    #[test]
    fn absolutize_keeps_absolute_and_expands_relative() {
        let absolute = Path::new("/tmp/dsh-config-test");
        assert_eq!(absolutize(absolute), absolute);

        let relative = absolutize(Path::new(".dsh-rust/data"));
        assert!(relative.is_absolute(), "{relative:?}");
        assert!(relative.ends_with(".dsh-rust/data"));
    }
}
