//! Артефакты: крупные результаты инструментов вне журнала.
//!
//! Результат больше предела инлайна не попадает в журнал целиком: он сохраняется в
//! `artifacts/<sha256>`, а в журнал пишется конверт с превью, хешем и размером (ADR-0006 §5).
//! Так память и размер журнала не растут от одного большого вывода.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::SessionError;

/// Сколько байт результата попадает в превью.
pub const PREVIEW_BYTES: usize = 8 * 1024;

/// Ссылка на сохранённый артефакт.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactRef {
    /// SHA-256 содержимого (он же имя файла).
    pub sha256: String,
    /// Размер в байтах.
    pub bytes: u64,
    /// Начало содержимого для показа модели.
    pub preview: String,
}

/// Хранилище артефактов в каталоге сессии.
#[derive(Debug, Clone)]
pub struct ArtifactStore {
    dir: PathBuf,
}

impl ArtifactStore {
    /// Хранилище в указанном каталоге.
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// Каталог артефактов.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Сохранить содержимое (дедупликация по хешу) и вернуть ссылку.
    ///
    /// # Errors
    ///
    /// Ошибка ввода-вывода.
    pub async fn put(&self, bytes: &[u8]) -> Result<ArtifactRef, SessionError> {
        tokio::fs::create_dir_all(&self.dir).await?;
        let id = hex::encode(Sha256::digest(bytes));
        let path = self.dir.join(&id);
        if !path.exists() {
            let tmp = path.with_extension("tmp");
            tokio::fs::write(&tmp, bytes).await?;
            tokio::fs::rename(&tmp, &path).await?;
        }
        let preview_len = bytes.len().min(PREVIEW_BYTES);
        let preview = String::from_utf8_lossy(&bytes[..preview_len]).into_owned();
        Ok(ArtifactRef {
            sha256: id,
            bytes: bytes.len() as u64,
            preview,
        })
    }

    /// Прочитать диапазон артефакта.
    ///
    /// # Errors
    ///
    /// [`SessionError::NotFound`], если артефакта нет; ошибки ввода-вывода.
    pub async fn read(&self, id: &str, offset: u64, limit: usize) -> Result<Vec<u8>, SessionError> {
        if !id.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(SessionError::Corrupt(format!(
                "некорректный идентификатор артефакта: {id}"
            )));
        }
        let path = self.dir.join(id);
        let bytes = tokio::fs::read(&path).await.map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                SessionError::NotFound(format!("артефакт {id}"))
            } else {
                SessionError::Io(error)
            }
        })?;
        let start = usize::try_from(offset)
            .unwrap_or(usize::MAX)
            .min(bytes.len());
        let end = start.saturating_add(limit).min(bytes.len());
        Ok(bytes[start..end].to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stores_deduplicates_and_reads_ranges() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = ArtifactStore::new(dir.path().join("artifacts"));
        let payload = b"0123456789".repeat(1000);

        let first = store.put(&payload).await.expect("сохранение");
        let second = store.put(&payload).await.expect("повторное сохранение");
        assert_eq!(first.sha256, second.sha256);
        assert_eq!(first.bytes, payload.len() as u64);
        assert!(first.preview.starts_with("0123456789"));

        let chunk = store
            .read(&first.sha256, 10, 5)
            .await
            .expect("чтение диапазона");
        assert_eq!(chunk, payload[10..15].to_vec());

        let entries = std::fs::read_dir(store.dir()).expect("каталог").count();
        assert_eq!(entries, 1, "дедупликация по хешу");
    }

    #[tokio::test]
    async fn rejects_bad_id_and_missing_artifact() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = ArtifactStore::new(dir.path().join("artifacts"));
        assert!(matches!(
            store.read("../etc/passwd", 0, 10).await,
            Err(SessionError::Corrupt(_))
        ));
        assert!(matches!(
            store.read("deadbeef", 0, 10).await,
            Err(SessionError::NotFound(_))
        ));
    }
}
