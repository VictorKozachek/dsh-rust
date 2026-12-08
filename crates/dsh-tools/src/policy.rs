//! Политика доступа к файлам воркспейса.
//!
//! Инструменты не выходят за корень воркспейса: путь канонизируется, `..` и абсолютные пути
//! отклоняются, символические ссылки наружу перехватываются канонизацией. Политика — отдельный тип,
//! а не набор `if` внутри инструментов (ADR-0001 §4).

use std::path::{Component, Path, PathBuf};
use std::sync::RwLock;

use dsh_core::ToolError;

/// Политика доступа инструментов к файловой системе.
#[derive(Debug)]
pub struct ToolPolicy {
    root: PathBuf,
    allow_write: bool,
    max_output_bytes: usize,
    /// Дополнительные корни, выданные capability с TTL (ADR-0015 §4).
    extra_roots: RwLock<Vec<PathBuf>>,
}

impl ToolPolicy {
    /// Создать политику для существующего каталога.
    ///
    /// # Errors
    ///
    /// Возвращает [`ToolError::NotFound`], если корень не существует, и [`ToolError::Io`],
    /// если его не удалось канонизировать.
    pub fn new(root: impl Into<PathBuf>) -> Result<Self, ToolError> {
        Self::with_options(root, true, 64 * 1024)
    }

    /// Создать политику с явными опциями: разрешена ли запись и предел вывода.
    ///
    /// # Errors
    ///
    /// Возвращает ошибку, если корень не существует или не канонизируется.
    pub fn with_options(
        root: impl Into<PathBuf>,
        allow_write: bool,
        max_output_bytes: usize,
    ) -> Result<Self, ToolError> {
        let root = root.into();
        let canonical = std::fs::canonicalize(&root).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                ToolError::NotFound(format!("корень воркспейса не найден: {}", root.display()))
            } else {
                ToolError::Io(error)
            }
        })?;
        Ok(Self {
            root: canonical,
            allow_write,
            max_output_bytes: max_output_bytes.max(1),
            extra_roots: RwLock::new(Vec::new()),
        })
    }

    /// Канонический корень воркспейса.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Разрешена ли запись.
    #[must_use]
    pub fn allow_write(&self) -> bool {
        self.allow_write
    }

    /// Предел размера вывода инструмента в байтах.
    #[must_use]
    pub fn max_output_bytes(&self) -> usize {
        self.max_output_bytes
    }

    /// Добавить разрешённые корни (capability). Пути канонизируются; несуществующие игнорируются.
    pub fn add_extra_roots(&self, roots: &[PathBuf]) {
        let mut guard = self
            .extra_roots
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for root in roots {
            if let Ok(canonical) = std::fs::canonicalize(root)
                && !guard.contains(&canonical)
            {
                guard.push(canonical);
            }
        }
    }

    /// Текущие дополнительные корни.
    #[must_use]
    pub fn extra_roots(&self) -> Vec<PathBuf> {
        self.extra_roots
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Разрешить путь существующего файла или каталога.
    ///
    /// # Errors
    ///
    /// [`ToolError::Denied`] — путь абсолютный, содержит `..` или уводит за корень
    /// (в том числе через символическую ссылку); [`ToolError::NotFound`] — пути нет.
    pub fn resolve_existing(&self, path: &str) -> Result<PathBuf, ToolError> {
        let relative = self.relative_path(path)?;
        let candidate = self.root.join(relative);
        let canonical = std::fs::canonicalize(&candidate).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                ToolError::NotFound(format!("путь не найден: {path}"))
            } else {
                ToolError::Io(error)
            }
        })?;
        self.ensure_inside(&canonical, path)?;
        Ok(canonical)
    }

    /// Разрешить путь для записи: родительские каталоги создаются внутри корня.
    ///
    /// # Errors
    ///
    /// [`ToolError::Denied`] — запись запрещена политикой или путь уводит за корень.
    pub fn resolve_for_write(&self, path: &str) -> Result<PathBuf, ToolError> {
        if !self.allow_write {
            return Err(ToolError::Denied(
                "запись в воркспейс запрещена политикой".to_owned(),
            ));
        }
        let relative = self.relative_path(path)?;
        let file_name = relative
            .file_name()
            .ok_or_else(|| ToolError::InvalidArgs(format!("некорректный путь: {path}")))?
            .to_owned();

        let parent = relative.parent().unwrap_or_else(|| Path::new(""));
        let parent_abs = self.root.join(parent);
        // Ближайший существующий предок: он должен быть внутри корня.
        let mut existing = parent_abs.clone();
        while !existing.exists() {
            existing = existing
                .parent()
                .map(Path::to_path_buf)
                .ok_or_else(|| ToolError::Denied("путь уводит за корень воркспейса".to_owned()))?;
        }
        let canonical = std::fs::canonicalize(&existing).map_err(ToolError::Io)?;
        self.ensure_inside(&canonical, path)?;
        std::fs::create_dir_all(&parent_abs).map_err(ToolError::Io)?;

        Ok(parent_abs.join(file_name))
    }

    /// Проверить, что путь лежит внутри корня или выданного capability-корня.
    fn ensure_inside(&self, canonical: &Path, original: &str) -> Result<(), ToolError> {
        let extra = self.extra_roots();
        if canonical.starts_with(&self.root) || extra.iter().any(|root| canonical.starts_with(root))
        {
            Ok(())
        } else {
            Err(ToolError::Denied(format!(
                "путь выходит за пределы воркспейса: {original}"
            )))
        }
    }

    /// Путь относительно корня без выхода наружу.
    fn relative_path(&self, path: &str) -> Result<PathBuf, ToolError> {
        if path.trim().is_empty() {
            return Err(ToolError::InvalidArgs(
                "путь не может быть пустым".to_owned(),
            ));
        }
        let candidate = Path::new(path);
        if candidate.is_absolute() {
            // Абсолютный путь допустим только внутри выданного capability-корня.
            // Канонизируем: на macOS `/var` — симлинк на `/private/var`, и корни хранятся каноническими.
            let canonical =
                std::fs::canonicalize(candidate).unwrap_or_else(|_| candidate.to_path_buf());
            let extra = self.extra_roots();
            if extra.iter().any(|root| canonical.starts_with(root)) {
                return Ok(canonical);
            }
            return Err(ToolError::Denied(format!(
                "ожидается путь относительно воркспейса, получен абсолютный: {path}"
            )));
        }
        for component in candidate.components() {
            match component {
                Component::ParentDir => {
                    return Err(ToolError::Denied(format!(
                        "выход за пределы воркспейса через `..`: {path}"
                    )));
                }
                Component::RootDir | Component::Prefix(_) => {
                    return Err(ToolError::Denied(format!("некорректный путь: {path}")));
                }
                Component::CurDir | Component::Normal(_) => {}
            }
        }
        Ok(candidate.to_path_buf())
    }
}

impl Clone for ToolPolicy {
    fn clone(&self) -> Self {
        Self {
            root: self.root.clone(),
            allow_write: self.allow_write,
            max_output_bytes: self.max_output_bytes,
            extra_roots: RwLock::new(self.extra_roots()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(dir: &Path) -> ToolPolicy {
        ToolPolicy::new(dir).expect("политика создаётся")
    }

    #[test]
    fn resolves_existing_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("a.txt"), "hi").expect("файл");
        let resolved = policy(dir.path()).resolve_existing("a.txt").expect("путь");
        assert!(resolved.ends_with("a.txt"));
        assert!(resolved.is_absolute());
    }

    #[test]
    fn rejects_parent_dir_escape() {
        let dir = tempfile::tempdir().expect("tempdir");
        let error = policy(dir.path())
            .resolve_existing("../outside.txt")
            .expect_err("выход запрещён");
        assert!(matches!(error, ToolError::Denied(_)));
    }

    #[test]
    fn rejects_absolute_paths() {
        let dir = tempfile::tempdir().expect("tempdir");
        let error = policy(dir.path())
            .resolve_existing("/etc/hosts")
            .expect_err("абсолютный путь запрещён");
        assert!(matches!(error, ToolError::Denied(_)));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_pointing_outside() {
        let outside = tempfile::tempdir().expect("outside");
        std::fs::write(outside.path().join("secret.txt"), "secret").expect("файл");
        let dir = tempfile::tempdir().expect("workspace");
        std::os::unix::fs::symlink(
            outside.path().join("secret.txt"),
            dir.path().join("link.txt"),
        )
        .expect("симлинк");

        let error = policy(dir.path())
            .resolve_existing("link.txt")
            .expect_err("симлинк наружу запрещён");
        assert!(matches!(error, ToolError::Denied(_)));
    }

    #[test]
    fn rejects_write_when_policy_disallows() {
        let dir = tempfile::tempdir().expect("tempdir");
        let read_only = ToolPolicy::with_options(dir.path(), false, 1024).expect("политика");
        let error = read_only
            .resolve_for_write("a.txt")
            .expect_err("запись запрещена");
        assert!(matches!(error, ToolError::Denied(_)));
    }

    #[test]
    fn resolves_for_write_and_creates_parent_dirs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let resolved = policy(dir.path())
            .resolve_for_write("nested/deep/a.txt")
            .expect("путь для записи");
        let root = dir.path().canonicalize().expect("канонический корень");
        assert!(
            resolved.starts_with(&root),
            "{resolved:?} должен быть внутри {root:?}"
        );
        assert!(resolved.parent().expect("родительский каталог").exists());
    }

    #[test]
    fn extra_roots_allow_outside_paths() {
        let outside = tempfile::tempdir().expect("outside");
        std::fs::write(outside.path().join("shared.txt"), "общий").expect("файл");
        let dir = tempfile::tempdir().expect("workspace");
        let policy = ToolPolicy::new(dir.path()).expect("политика");

        // До capability — отказ.
        assert!(matches!(
            policy.resolve_existing("shared.txt"),
            Err(ToolError::NotFound(_))
        ));

        // После выдачи корня — доступ по абсолютному пути и по относительному из корня.
        policy.add_extra_roots(&[outside.path().to_path_buf()]);
        assert!(policy.extra_roots().len() == 1);
        let resolved = policy
            .resolve_existing(outside.path().to_str().expect("utf8"))
            .expect("capability-корень");
        assert!(resolved.is_absolute());
    }

    #[test]
    fn rejects_missing_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let error = policy(dir.path())
            .resolve_existing("absent.txt")
            .expect_err("файла нет");
        assert!(matches!(error, ToolError::NotFound(_)));
    }
}
