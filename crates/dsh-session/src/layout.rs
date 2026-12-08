//! Раскладка журнала сессии на диске.
//!
//! ```text
//! sessions/<id>/
//!   meta.json            заголовок сессии
//!   index.json           сегменты: {number, first_seq, last_seq, bytes, events}
//!   seg-000001.jsonl     по строке на событие
//!   projection-000123.json  чекпоинт проекции (upto_seq)
//!   artifacts/<sha256>   крупные результаты инструментов
//! ```
//!
//! `index.json` и `meta.json` переписываются атомарно (temp + rename), поэтому падение в момент
//! записи не оставляет полуфайл. Сегменты — append-only: их никто не редактирует задним числом.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::SessionError;

/// Текущая версия формата журнала.
pub const FORMAT_VERSION: u32 = 1;

/// Заголовок сессии (`meta.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMeta {
    /// Идентификатор сессии.
    pub id: String,
    /// Модель, с которой работает сессия.
    pub model: String,
    /// Время создания, миллисекунды UNIX.
    pub created_at_ms: i64,
    /// Версия формата журнала.
    pub format_version: u32,
    /// В хвосте журнала был недописанный обрыв (краш во время записи).
    #[serde(default)]
    pub truncated_tail: bool,
    /// Воркспейс сессии (ADR-0012: сессия = роль в воркспейсе).
    #[serde(default)]
    pub workspace_id: Option<String>,
    /// Роль сессии в воркспейсе.
    #[serde(default)]
    pub role: Option<String>,
    /// Уникальное имя сессии в воркспейсе (ADR-0008): `@analyst`, `worker-1`.
    #[serde(default)]
    pub name: Option<String>,
    /// Человеческий заголовок.
    #[serde(default)]
    pub title: Option<String>,
    /// Пресет, из которого создана сессия.
    #[serde(default)]
    pub preset_id: Option<String>,
    /// Зафиксированная версия пресета (неизменяема на всю жизнь сессии).
    #[serde(default)]
    pub preset_version: Option<u32>,
    /// Время архивации, ms UNIX.
    #[serde(default)]
    pub archived_at_ms: Option<i64>,
}

/// Описание одного сегмента.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentInfo {
    /// Номер сегмента с единицы.
    pub number: u64,
    /// Первый `seq` в сегменте.
    pub first_seq: u64,
    /// Последний `seq` в сегменте.
    pub last_seq: u64,
    /// Размер файла в байтах.
    pub bytes: u64,
    /// Число событий.
    pub events: u64,
}

/// Индекс сегментов (`index.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalIndex {
    /// Сегменты в порядке номеров.
    #[serde(default)]
    pub segments: Vec<SegmentInfo>,
}

impl JournalIndex {
    /// Последний записанный `seq` (0, если событий нет).
    #[must_use]
    pub fn last_seq(&self) -> u64 {
        self.segments.last().map_or(0, |segment| segment.last_seq)
    }

    /// Сегменты, в которых могут быть события с `seq > since`.
    #[must_use]
    pub fn segments_after(&self, since: u64) -> Vec<&SegmentInfo> {
        self.segments
            .iter()
            .filter(|segment| segment.last_seq > since)
            .collect()
    }
}

/// Пути внутри каталога сессии.
#[derive(Debug, Clone)]
pub struct SessionPaths {
    root: PathBuf,
}

impl SessionPaths {
    /// Пути для каталога сессии.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Корневой каталог сессии.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Файл заголовка.
    #[must_use]
    pub fn meta(&self) -> PathBuf {
        self.root.join("meta.json")
    }

    /// Файл индекса сегментов.
    #[must_use]
    pub fn index(&self) -> PathBuf {
        self.root.join("index.json")
    }

    /// Файл сегмента с указанным номером.
    #[must_use]
    pub fn segment(&self, number: u64) -> PathBuf {
        self.root.join(format!("seg-{number:06}.jsonl"))
    }

    /// Файл чекпоинта проекции.
    #[must_use]
    pub fn projection(&self, seq: u64) -> PathBuf {
        self.root.join(format!("projection-{seq:09}.json"))
    }

    /// Каталог артефактов.
    #[must_use]
    pub fn artifacts(&self) -> PathBuf {
        self.root.join("artifacts")
    }

    /// Прочитать заголовок сессии.
    ///
    /// # Errors
    ///
    /// [`SessionError::NotFound`], если каталог или `meta.json` отсутствуют.
    pub async fn read_meta(&self) -> Result<SessionMeta, SessionError> {
        let path = self.meta();
        let bytes = tokio::fs::read(&path).await.map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                SessionError::NotFound(self.root.display().to_string())
            } else {
                SessionError::Io(error)
            }
        })?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// Записать заголовок сессии атомарно.
    ///
    /// # Errors
    ///
    /// Ошибка ввода-вывода или сериализации.
    pub async fn write_meta(&self, meta: &SessionMeta) -> Result<(), SessionError> {
        write_json_atomic(&self.meta(), meta).await
    }

    /// Прочитать индекс сегментов; отсутствие файла — пустой индекс.
    ///
    /// # Errors
    ///
    /// Ошибка ввода-вывода или повреждённый JSON.
    pub async fn read_index(&self) -> Result<JournalIndex, SessionError> {
        match tokio::fs::read(self.index()).await {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(JournalIndex::default())
            }
            Err(error) => Err(SessionError::Io(error)),
        }
    }

    /// Записать индекс сегментов атомарно.
    ///
    /// # Errors
    ///
    /// Ошибка ввода-вывода или сериализации.
    pub async fn write_index(&self, index: &JournalIndex) -> Result<(), SessionError> {
        write_json_atomic(&self.index(), index).await
    }
}

/// Атомарно записать JSON: временный файл рядом + rename.
async fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), SessionError> {
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(value)?;
    tokio::fs::write(&tmp, bytes).await?;
    tokio::fs::rename(&tmp, path).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_stable() {
        let paths = SessionPaths::new("/tmp/sessions/s1");
        assert_eq!(paths.meta(), Path::new("/tmp/sessions/s1/meta.json"));
        assert_eq!(paths.index(), Path::new("/tmp/sessions/s1/index.json"));
        assert_eq!(
            paths.segment(7),
            Path::new("/tmp/sessions/s1/seg-000007.jsonl")
        );
        assert_eq!(
            paths.projection(42),
            Path::new("/tmp/sessions/s1/projection-000000042.json")
        );
        assert_eq!(paths.artifacts(), Path::new("/tmp/sessions/s1/artifacts"));
    }

    #[test]
    fn index_reports_last_seq_and_segments_after() {
        let index = JournalIndex {
            segments: vec![
                SegmentInfo {
                    number: 1,
                    first_seq: 1,
                    last_seq: 10,
                    bytes: 100,
                    events: 10,
                },
                SegmentInfo {
                    number: 2,
                    first_seq: 11,
                    last_seq: 20,
                    bytes: 100,
                    events: 10,
                },
            ],
        };
        assert_eq!(index.last_seq(), 20);
        assert_eq!(index.segments_after(5).len(), 2);
        assert_eq!(index.segments_after(10).len(), 1);
        assert_eq!(index.segments_after(20).len(), 0);
    }

    #[tokio::test]
    async fn meta_round_trip_and_not_found() {
        let dir = tempfile::tempdir().expect("tempdir");
        let paths = SessionPaths::new(dir.path());
        assert!(matches!(
            paths.read_meta().await,
            Err(SessionError::NotFound(_))
        ));

        let meta = SessionMeta {
            id: "s1".to_owned(),
            model: "m".to_owned(),
            created_at_ms: 1,
            format_version: FORMAT_VERSION,
            truncated_tail: false,
            workspace_id: None,
            role: None,
            name: None,
            title: None,
            preset_id: None,
            preset_version: None,
            archived_at_ms: None,
        };
        paths.write_meta(&meta).await.expect("запись");
        assert_eq!(paths.read_meta().await.expect("чтение"), meta);
    }
}
