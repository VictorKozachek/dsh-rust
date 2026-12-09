//! Пресеты: версионируемые снимки параметров сессии (ADR-0005 §2).
//!
//! Правка пресета создаёт **новую версию**; старая остаётся неизменной, потому что сессия
//! фиксирует пару `(preset_id, version)`. Это то, чего нет в референсе и что даёт
//! воспроизводимость: сессия через месяц поднимается с теми же настройками.
//!
//! Хранение: `presets/<id>/meta.json` + `presets/<id>/v<NNNNNN>.json`, запись атомарная.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Ошибка работы с пресетами.
#[derive(Debug, thiserror::Error)]
pub enum PresetError {
    /// Ошибка ввода-вывода.
    #[error("ошибка ввода-вывода: {0}")]
    Io(#[from] std::io::Error),
    /// Ошибка JSON.
    #[error("ошибка JSON: {0}")]
    Serde(#[from] serde_json::Error),
    /// Пресет или версия не найдены.
    #[error("пресет не найден: {0}")]
    NotFound(String),
    /// Некорректное имя или содержимое пресета.
    #[error("некорректный пресет: {0}")]
    Invalid(String),
}

/// Правило делегирования: инструмент исполняет не эта роль, а дежурная.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delegation {
    /// Инструмент, который делегируется.
    pub tool: String,
    /// Роль, которой передаётся действие.
    pub to_role: String,
}

/// Параметры, которые снимок пресета задаёт сессии.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PresetSpec {
    /// Модель; `None` — из конфигурации сервиса.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Температура.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    /// Лимит токенов ответа.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    /// Предел шагов агента.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_steps: Option<u32>,
    /// Разрешённые инструменты (пусто — все доступные роли).
    #[serde(default)]
    pub tools_allow: Vec<String>,
    /// Запрещённые инструменты (приоритетнее разрешённых).
    #[serde(default)]
    pub tools_deny: Vec<String>,
    /// Инструменты, действие которых передаётся дежурной роли (ADR-0011).
    #[serde(default)]
    pub delegations: Vec<Delegation>,
    /// Секция промпта: персона/роль.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persona: Option<String>,
}

impl PresetSpec {
    /// Проверить простые инварианты.
    ///
    /// # Errors
    ///
    /// [`PresetError::Invalid`], если температура или пределы вне допустимого диапазона.
    pub fn validate(&self) -> Result<(), PresetError> {
        if let Some(temperature) = self.temperature
            && !(0.0..=2.0).contains(&temperature)
        {
            return Err(PresetError::Invalid(format!(
                "температура {temperature} вне диапазона 0..2"
            )));
        }
        if let Some(steps) = self.max_steps
            && steps == 0
        {
            return Err(PresetError::Invalid(
                "предел шагов должен быть больше нуля".to_owned(),
            ));
        }
        for tool in &self.tools_allow {
            if tool.trim().is_empty() {
                return Err(PresetError::Invalid(
                    "пустое имя инструмента в tools_allow".to_owned(),
                ));
            }
        }
        Ok(())
    }
}

/// Пресет (без версий).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preset {
    /// Идентификатор (стабилен, не меняется при правках).
    pub id: String,
    /// Имя для людей.
    pub name: String,
    /// Последняя версия.
    pub latest_version: u32,
    /// Время создания, ms UNIX.
    pub created_at_ms: i64,
}

/// Конкретная версия пресета (неизменяема).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetVersion {
    /// Пресет.
    pub preset_id: String,
    /// Номер версии (с 1).
    pub version: u32,
    /// Снимок параметров.
    pub spec: PresetSpec,
    /// Контрольная сумма снимка.
    pub checksum: String,
    /// Время создания версии, ms UNIX.
    pub created_at_ms: i64,
}

/// Хранилище пресетов.
#[derive(Debug, Clone)]
pub struct PresetStore {
    dir: PathBuf,
}

impl PresetStore {
    /// Хранилище в каталоге данных.
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// Каталог пресетов.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.dir
    }

    /// Каталог конкретного пресета.
    #[must_use]
    pub fn preset_dir(&self, id: &str) -> PathBuf {
        self.dir.join(id)
    }

    /// Создать пресет (версия 1).
    ///
    /// # Errors
    ///
    /// [`PresetError::Invalid`], если имя пустое или снимок невалиден.
    pub async fn create(
        &self,
        name: &str,
        spec: PresetSpec,
    ) -> Result<(Preset, PresetVersion), PresetError> {
        if name.trim().is_empty() {
            return Err(PresetError::Invalid(
                "имя пресета не может быть пустым".to_owned(),
            ));
        }
        spec.validate()?;
        let id = format!("pr-{}-{}", now_ms(), self.count().await?);
        let preset = Preset {
            id: id.clone(),
            name: name.to_owned(),
            latest_version: 1,
            created_at_ms: now_ms(),
        };
        self.save_preset(&preset).await?;
        let version = self.append_version(&preset, spec).await?;
        Ok((preset, version))
    }

    /// Добавить новую версию существующего пресета (старые не меняются).
    ///
    /// # Errors
    ///
    /// [`PresetError::NotFound`], если пресета нет.
    pub async fn add_version(
        &self,
        id: &str,
        spec: PresetSpec,
    ) -> Result<PresetVersion, PresetError> {
        spec.validate()?;
        let mut preset = self
            .get(id)
            .await?
            .ok_or_else(|| PresetError::NotFound(id.to_owned()))?;
        preset.latest_version += 1;
        self.save_preset(&preset).await?;
        self.append_version(&preset, spec).await
    }

    /// Все пресеты.
    ///
    /// # Errors
    ///
    /// Ошибки чтения каталога.
    pub async fn list(&self) -> Result<Vec<Preset>, PresetError> {
        let mut presets = Vec::new();
        let mut entries = match tokio::fs::read_dir(&self.dir).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(presets),
            Err(error) => return Err(PresetError::Io(error)),
        };
        while let Some(entry) = entries.next_entry().await? {
            if !entry.path().is_dir() {
                continue;
            }
            if let Ok(bytes) = tokio::fs::read(entry.path().join("meta.json")).await
                && let Ok(preset) = serde_json::from_slice::<Preset>(&bytes)
            {
                presets.push(preset);
            }
        }
        presets.sort_by_key(|preset| preset.created_at_ms);
        Ok(presets)
    }

    /// Пресет по идентификатору.
    ///
    /// # Errors
    ///
    /// Ошибки чтения файла.
    pub async fn get(&self, id: &str) -> Result<Option<Preset>, PresetError> {
        match tokio::fs::read(self.preset_dir(id).join("meta.json")).await {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(PresetError::Io(error)),
        }
    }

    /// Конкретная версия пресета.
    ///
    /// # Errors
    ///
    /// [`PresetError::NotFound`], если версии нет.
    pub async fn version(&self, id: &str, version: u32) -> Result<PresetVersion, PresetError> {
        let path = self.version_path(id, version);
        match tokio::fs::read(&path).await {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Err(PresetError::NotFound(format!("{id}@{version}")))
            }
            Err(error) => Err(PresetError::Io(error)),
        }
    }

    /// Последняя версия пресета.
    ///
    /// # Errors
    ///
    /// [`PresetError::NotFound`], если пресета нет.
    pub async fn latest(&self, id: &str) -> Result<PresetVersion, PresetError> {
        let preset = self
            .get(id)
            .await?
            .ok_or_else(|| PresetError::NotFound(id.to_owned()))?;
        self.version(id, preset.latest_version).await
    }

    /// Путь к файлу версии.
    #[must_use]
    pub fn version_path(&self, id: &str, version: u32) -> PathBuf {
        self.preset_dir(id).join(format!("v{version:06}.json"))
    }

    /// Сохранить метаданные пресета.
    async fn save_preset(&self, preset: &Preset) -> Result<(), PresetError> {
        let dir = self.preset_dir(&preset.id);
        tokio::fs::create_dir_all(&dir).await?;
        let path = dir.join("meta.json");
        let tmp = path.with_extension("json.tmp");
        tokio::fs::write(&tmp, serde_json::to_vec_pretty(preset)?).await?;
        tokio::fs::rename(&tmp, path).await?;
        Ok(())
    }

    /// Записать новую версию снимка.
    async fn append_version(
        &self,
        preset: &Preset,
        spec: PresetSpec,
    ) -> Result<PresetVersion, PresetError> {
        let checksum = checksum(&spec)?;
        let version = PresetVersion {
            preset_id: preset.id.clone(),
            version: preset.latest_version,
            spec,
            checksum,
            created_at_ms: now_ms(),
        };
        let path = self.version_path(&preset.id, version.version);
        let tmp = path.with_extension("json.tmp");
        tokio::fs::write(&tmp, serde_json::to_vec_pretty(&version)?).await?;
        tokio::fs::rename(&tmp, path).await?;
        Ok(version)
    }

    /// Сколько пресетов уже есть (для уникальных идентификаторов).
    async fn count(&self) -> Result<usize, PresetError> {
        Ok(self.list().await?.len())
    }
}

/// Контрольная сумма снимка: считаем по стабильному JSON.
fn checksum(spec: &PresetSpec) -> Result<String, PresetError> {
    let bytes = serde_json::to_vec(spec)?;
    Ok(hex::encode(Sha256::digest(&bytes)))
}

/// Текущее время в миллисекундах UNIX.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(model: &str) -> PresetSpec {
        PresetSpec {
            model: Some(model.to_owned()),
            temperature: Some(0.2),
            ..PresetSpec::default()
        }
    }

    #[tokio::test]
    async fn creates_preset_with_version_one() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = PresetStore::new(dir.path());
        let (preset, version) = store.create("worker", spec("m")).await.expect("создание");

        assert_eq!(preset.latest_version, 1);
        assert_eq!(version.version, 1);
        assert_eq!(version.spec.model.as_deref(), Some("m"));
        assert!(!version.checksum.is_empty());

        let listed = store.list().await.expect("список");
        assert_eq!(listed.len(), 1);
    }

    #[tokio::test]
    async fn new_version_does_not_change_previous() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = PresetStore::new(dir.path());
        let (preset, first) = store.create("worker", spec("m1")).await.expect("создание");

        let second = store
            .add_version(&preset.id, spec("m2"))
            .await
            .expect("версия");
        assert_eq!(second.version, 2);

        let stored_first = store.version(&preset.id, 1).await.expect("старая версия");
        assert_eq!(stored_first, first, "старая версия неизменяема");
        assert_eq!(stored_first.spec.model.as_deref(), Some("m1"));

        let latest = store.latest(&preset.id).await.expect("последняя");
        assert_eq!(latest.spec.model.as_deref(), Some("m2"));
    }

    #[tokio::test]
    async fn checksum_is_stable_for_same_spec() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = PresetStore::new(dir.path());
        let (_, first) = store.create("a", spec("m")).await.expect("создание");
        let (_, second) = store.create("b", spec("m")).await.expect("создание");
        assert_eq!(first.checksum, second.checksum);
    }

    #[tokio::test]
    async fn invalid_spec_is_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = PresetStore::new(dir.path());

        let hot = PresetSpec {
            temperature: Some(5.0),
            ..PresetSpec::default()
        };
        assert!(matches!(
            store.create("bad", hot).await,
            Err(PresetError::Invalid(_))
        ));

        assert!(matches!(
            store.create("  ", PresetSpec::default()).await,
            Err(PresetError::Invalid(_))
        ));
    }

    #[tokio::test]
    async fn unknown_preset_is_not_found() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = PresetStore::new(dir.path());
        assert!(store.get("nope").await.expect("чтение").is_none());
        assert!(matches!(
            store.latest("nope").await,
            Err(PresetError::NotFound(_))
        ));
        assert!(matches!(
            store.version("nope", 1).await,
            Err(PresetError::NotFound(_))
        ));
    }
}
