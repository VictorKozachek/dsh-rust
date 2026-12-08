//! SRE-контур: метрики хоста, пороги и инциденты с дедупликацией (ADR-0016).
//!
//! Правила **детерминированные** — это не работа модели: если диск кончился или очередь встала,
//! узнаём об этом от кода, а не от «наблюдательного» агента. Модель (роль `sre`) подключается только
//! к разбору инцидента и предложению remediation.
//!
//! Инциденты дедуплицируются по отпечатку: пока инцидент открыт, повторные срабатывания увеличивают
//! `occurrences`, а не создают новые и не спамят в каналы уведомлений.

use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Пороги правил.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Thresholds {
    /// Доля загрузки CPU на ядро (0.85 = 85%).
    pub load_ratio: f32,
    /// Минимальная доля свободного места на диске данных.
    pub disk_free_min: f32,
    /// Максимальная доля занятой памяти.
    pub memory_used_max: f32,
    /// Максимальная длина очереди сессий.
    pub queue_depth_max: usize,
    /// Максимальная доля израсходованного бюджета.
    pub budget_used_max: f32,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            load_ratio: 0.85,
            disk_free_min: 0.10,
            memory_used_max: 0.90,
            queue_depth_max: 50,
            budget_used_max: 0.90,
        }
    }
}

/// Снимок метрик хоста и сервиса.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostMetrics {
    /// Средняя загрузка за 1 минуту.
    pub load_1: f64,
    /// Число ядер.
    pub cpu_cores: usize,
    /// Доля занятой памяти 0..1.
    pub memory_used: f32,
    /// Доля свободного места на диске данных 0..1.
    pub disk_free: f32,
    /// Длина очереди сессий.
    pub queue_depth: usize,
    /// Доля израсходованного бюджета 0..1.
    pub budget_used: f32,
}

impl HostMetrics {
    /// Загрузка на ядро.
    #[must_use]
    pub fn load_per_core(&self) -> f64 {
        if self.cpu_cores == 0 {
            self.load_1
        } else {
            self.load_1 / self.cpu_cores as f64
        }
    }
}

/// Уровень инцидента.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Информация: следим.
    Info,
    /// Предупреждение: пора действовать.
    Warning,
    /// Критично: работа вот-вот встанет.
    Critical,
}

/// Состояние инцидента.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IncidentStatus {
    /// Открыт.
    Open,
    /// Принят (кто-то разбирается).
    Acked,
    /// Закрыт.
    Resolved,
}

/// Инцидент.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Incident {
    /// Идентификатор.
    pub id: String,
    /// Отпечаток для дедупликации (правило + цель).
    pub fingerprint: String,
    /// Правило, которое сработало.
    pub rule: String,
    /// Уровень.
    pub severity: Severity,
    /// Заголовок.
    pub title: String,
    /// Подробности (значения метрик).
    pub detail: String,
    /// Состояние.
    pub status: IncidentStatus,
    /// Сколько раз срабатывало.
    pub occurrences: u32,
    /// Открыт, ms UNIX.
    pub opened_at_ms: i64,
    /// Обновлён, ms UNIX.
    pub updated_at_ms: i64,
}

/// Ошибка SRE.
#[derive(Debug, thiserror::Error)]
pub enum SreError {
    /// Инцидент не найден.
    #[error("инцидент не найден: {0}")]
    NotFound(String),
}

/// SRE-контур: правила и журнал инцидентов в памяти.
#[derive(Debug)]
pub struct Sre {
    thresholds: Thresholds,
    incidents: Mutex<Vec<Incident>>,
}

impl Sre {
    /// Создать контур с порогами.
    #[must_use]
    pub fn new(thresholds: Thresholds) -> Self {
        Self {
            thresholds,
            incidents: Mutex::new(Vec::new()),
        }
    }

    /// Текущие пороги.
    #[must_use]
    pub fn thresholds(&self) -> &Thresholds {
        &self.thresholds
    }

    /// Проверить метрики и вернуть **новые** инциденты (повторы увеличивают `occurrences`).
    pub fn evaluate(&self, metrics: &HostMetrics) -> Vec<Incident> {
        let mut fresh = Vec::new();
        let mut incidents = self
            .incidents
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        for (fingerprint, rule, severity, title, detail) in self.signals(metrics) {
            let now = now_ms();
            if let Some(existing) = incidents.iter_mut().find(|incident| {
                incident.fingerprint == fingerprint && incident.status != IncidentStatus::Resolved
            }) {
                existing.occurrences += 1;
                existing.updated_at_ms = now;
                existing.detail.clone_from(&detail);
                continue;
            }
            // Закрытый инцидент с тем же отпечатком переоткрываем новым.
            let incident = Incident {
                id: format!("inc-{}-{}", now, incidents.len()),
                fingerprint,
                rule: rule.to_owned(),
                severity,
                title: title.to_owned(),
                detail,
                status: IncidentStatus::Open,
                occurrences: 1,
                opened_at_ms: now,
                updated_at_ms: now,
            };
            incidents.push(incident.clone());
            fresh.push(incident);
        }
        fresh
    }

    /// Правила: возвращают сигналы `(fingerprint, rule, severity, title, detail)`.
    fn signals(
        &self,
        metrics: &HostMetrics,
    ) -> Vec<(String, &'static str, Severity, &'static str, String)> {
        let mut signals = Vec::new();
        let thresholds = &self.thresholds;

        let load = metrics.load_per_core();
        if load > f64::from(thresholds.load_ratio) {
            signals.push((
                "host.load".to_owned(),
                "host.load",
                if load > 1.0 {
                    Severity::Critical
                } else {
                    Severity::Warning
                },
                "Высокая загрузка CPU",
                format!(
                    "load1={:.2}, ядер={}, на ядро={:.2} (порог {:.2})",
                    metrics.load_1, metrics.cpu_cores, load, thresholds.load_ratio
                ),
            ));
        }
        if metrics.disk_free < thresholds.disk_free_min {
            signals.push((
                "host.disk".to_owned(),
                "host.disk",
                if metrics.disk_free < 0.05 {
                    Severity::Critical
                } else {
                    Severity::Warning
                },
                "Мало места на диске данных",
                format!(
                    "свободно {:.1}% (порог {:.1}%)",
                    metrics.disk_free * 100.0,
                    thresholds.disk_free_min * 100.0
                ),
            ));
        }
        if metrics.memory_used > thresholds.memory_used_max {
            signals.push((
                "host.memory".to_owned(),
                "host.memory",
                Severity::Warning,
                "Высокое потребление памяти",
                format!(
                    "занято {:.1}% (порог {:.1}%)",
                    metrics.memory_used * 100.0,
                    thresholds.memory_used_max * 100.0
                ),
            ));
        }
        if metrics.queue_depth > thresholds.queue_depth_max {
            signals.push((
                "service.queue".to_owned(),
                "service.queue",
                Severity::Critical,
                "Очередь сессий встала",
                format!(
                    "в очереди {} (порог {})",
                    metrics.queue_depth, thresholds.queue_depth_max
                ),
            ));
        }
        if metrics.budget_used > thresholds.budget_used_max {
            signals.push((
                "service.budget".to_owned(),
                "service.budget",
                Severity::Critical,
                "Бюджет почти исчерпан",
                format!(
                    "израсходовано {:.1}% (порог {:.1}%)",
                    metrics.budget_used * 100.0,
                    thresholds.budget_used_max * 100.0
                ),
            ));
        }
        signals
    }

    /// Все инциденты.
    #[must_use]
    pub fn list(&self) -> Vec<Incident> {
        let mut incidents = self
            .incidents
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        incidents.sort_by_key(|incident| std::cmp::Reverse(incident.opened_at_ms));
        incidents
    }

    /// Открытые инциденты.
    #[must_use]
    pub fn open(&self) -> Vec<Incident> {
        self.list()
            .into_iter()
            .filter(|incident| incident.status != IncidentStatus::Resolved)
            .collect()
    }

    /// Взять инцидент в разбор.
    ///
    /// # Errors
    ///
    /// [`SreError::NotFound`].
    pub fn acknowledge(&self, id: &str) -> Result<Incident, SreError> {
        self.update(id, IncidentStatus::Acked)
    }

    /// Закрыть инцидент.
    ///
    /// # Errors
    ///
    /// [`SreError::NotFound`].
    pub fn resolve(&self, id: &str) -> Result<Incident, SreError> {
        self.update(id, IncidentStatus::Resolved)
    }

    fn update(&self, id: &str, status: IncidentStatus) -> Result<Incident, SreError> {
        let mut incidents = self
            .incidents
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let incident = incidents
            .iter_mut()
            .find(|incident| incident.id == id)
            .ok_or_else(|| SreError::NotFound(id.to_owned()))?;
        incident.status = status;
        incident.updated_at_ms = now_ms();
        Ok(incident.clone())
    }
}

/// Собрать метрики хоста через `sysinfo`.
///
/// Очередь и бюджет сервиса сюда не входят: их знает демон, он и подставляет значения.
#[must_use]
pub fn collect_host_metrics(data_dir: &std::path::Path) -> HostMetrics {
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    system.refresh_cpu_usage();

    let load = sysinfo::System::load_average();
    let cores = system.cpus().len().max(1);

    let total_memory = system.total_memory();
    let used_memory = system.used_memory();
    let memory_used = if total_memory == 0 {
        0.0
    } else {
        (used_memory as f32 / total_memory as f32).clamp(0.0, 1.0)
    };

    let disks = sysinfo::Disks::new_with_refreshed_list();
    let disk_free = disks
        .list()
        .iter()
        .filter(|disk| data_dir.starts_with(disk.mount_point()))
        .max_by_key(|disk| disk.mount_point().as_os_str().len())
        .map(|disk| {
            let total = disk.total_space();
            if total == 0 {
                1.0
            } else {
                (disk.available_space() as f32 / total as f32).clamp(0.0, 1.0)
            }
        })
        .unwrap_or(1.0);

    HostMetrics {
        load_1: load.one,
        cpu_cores: cores,
        memory_used,
        disk_free,
        queue_depth: 0,
        budget_used: 0.0,
    }
}

/// Текущее время, ms UNIX.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metrics() -> HostMetrics {
        HostMetrics {
            load_1: 1.0,
            cpu_cores: 8,
            memory_used: 0.5,
            disk_free: 0.5,
            queue_depth: 0,
            budget_used: 0.1,
        }
    }

    #[test]
    fn healthy_metrics_produce_no_incidents() {
        let sre = Sre::new(Thresholds::default());
        assert!(sre.evaluate(&metrics()).is_empty());
        assert!(sre.list().is_empty());
    }

    #[test]
    fn high_load_opens_incident_once() {
        let sre = Sre::new(Thresholds::default());
        let mut bad = metrics();
        // 0.9 на ядро: выше порога 0.85, но ниже 1.0 — предупреждение, не критично.
        bad.load_1 = 7.2;

        let fresh = sre.evaluate(&bad);
        assert_eq!(fresh.len(), 1);
        assert_eq!(fresh[0].rule, "host.load");
        assert_eq!(fresh[0].severity, Severity::Warning);

        // Повтор не создаёт новый инцидент, но считает срабатывания.
        assert!(sre.evaluate(&bad).is_empty());
        let list = sre.list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].occurrences, 2);
    }

    #[test]
    fn critical_severity_on_overload() {
        let sre = Sre::new(Thresholds::default());
        let mut bad = metrics();
        bad.load_1 = 20.0;
        let fresh = sre.evaluate(&bad);
        assert_eq!(fresh[0].severity, Severity::Critical);
    }

    #[test]
    fn ack_and_resolve_change_status() {
        let sre = Sre::new(Thresholds::default());
        let mut bad = metrics();
        bad.disk_free = 0.01;
        let incident = sre.evaluate(&bad).remove(0);

        let acked = sre.acknowledge(&incident.id).expect("ack");
        assert_eq!(acked.status, IncidentStatus::Acked);
        let resolved = sre.resolve(&incident.id).expect("resolve");
        assert_eq!(resolved.status, IncidentStatus::Resolved);
        assert!(sre.open().is_empty());

        // Новое срабатывание того же правила после закрытия — новый инцидент.
        let fresh = sre.evaluate(&bad);
        assert_eq!(fresh.len(), 1);
        assert_ne!(fresh[0].id, incident.id);
    }

    #[test]
    fn unknown_incident_is_not_found() {
        let sre = Sre::new(Thresholds::default());
        assert!(matches!(
            sre.acknowledge("inc-nope"),
            Err(SreError::NotFound(_))
        ));
    }

    #[test]
    fn collect_returns_sane_values() {
        let metrics = collect_host_metrics(std::path::Path::new("."));
        assert!(metrics.cpu_cores >= 1);
        assert!((0.0..=1.0).contains(&metrics.disk_free));
        assert!((0.0..=1.0).contains(&metrics.memory_used));
    }
}
