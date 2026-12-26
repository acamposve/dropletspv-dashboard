use dropletspv_domain::{AlertConfig, AlertMetric, AlertRule, AppConfig, StorageError};
use serde::{Deserialize, Serialize};
use time::Duration;

#[derive(Debug, Serialize, Deserialize)]
struct StoredAppConfig {
    poll_interval_nanos: i64,
    backup_grace_nanos: i64,
    cpu: StoredAlertRule,
    memory: StoredAlertRule,
    disk: StoredAlertRule,
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredAlertRule {
    warning_threshold: f64,
    critical_threshold: f64,
    warning_release_threshold: f64,
    critical_release_threshold: f64,
    min_sustained_nanos: i64,
    clear_cooldown_nanos: i64,
    suggested_action: String,
}

impl StoredAppConfig {
    fn try_from_domain(config: &AppConfig) -> Result<Self, StorageError> {
        Ok(Self {
            poll_interval_nanos: duration_to_nanos(config.poll_interval)?,
            backup_grace_nanos: duration_to_nanos(config.backup_grace)?,
            cpu: StoredAlertRule::try_from_rule(&config.alerts.cpu)?,
            memory: StoredAlertRule::try_from_rule(&config.alerts.memory)?,
            disk: StoredAlertRule::try_from_rule(&config.alerts.disk)?,
        })
    }

    fn into_domain(self) -> AppConfig {
        AppConfig {
            poll_interval: Duration::nanoseconds(self.poll_interval_nanos),
            backup_grace: Duration::nanoseconds(self.backup_grace_nanos),
            alerts: AlertConfig {
                cpu: self.cpu.into_rule(AlertMetric::Cpu),
                memory: self.memory.into_rule(AlertMetric::Memory),
                disk: self.disk.into_rule(AlertMetric::Disk),
            },
        }
    }
}

impl StoredAlertRule {
    fn try_from_rule(rule: &AlertRule) -> Result<Self, StorageError> {
        Ok(Self {
            warning_threshold: rule.warning_threshold,
            critical_threshold: rule.critical_threshold,
            warning_release_threshold: rule.warning_release_threshold,
            critical_release_threshold: rule.critical_release_threshold,
            min_sustained_nanos: duration_to_nanos(rule.min_sustained)?,
            clear_cooldown_nanos: duration_to_nanos(rule.clear_cooldown)?,
            suggested_action: rule.suggested_action.clone(),
        })
    }

    fn into_rule(self, metric: AlertMetric) -> AlertRule {
        AlertRule {
            metric,
            warning_threshold: self.warning_threshold,
            critical_threshold: self.critical_threshold,
            warning_release_threshold: self.warning_release_threshold,
            critical_release_threshold: self.critical_release_threshold,
            min_sustained: Duration::nanoseconds(self.min_sustained_nanos),
            clear_cooldown: Duration::nanoseconds(self.clear_cooldown_nanos),
            suggested_action: self.suggested_action,
        }
    }
}

fn duration_to_nanos(duration: Duration) -> Result<i64, StorageError> {
    i64::try_from(duration.whole_nanoseconds()).map_err(|error| StorageError::InvalidData {
        message: error.to_string(),
    })
}

pub(crate) fn encode(config: &AppConfig) -> Result<String, StorageError> {
    config
        .validate()
        .map_err(|error| StorageError::InvalidData {
            message: error.to_string(),
        })?;

    let stored = StoredAppConfig::try_from_domain(config)?;
    serde_json::to_string(&stored).map_err(|error| StorageError::InvalidData {
        message: error.to_string(),
    })
}

pub(crate) fn decode(payload: &str) -> Result<AppConfig, StorageError> {
    let stored: StoredAppConfig =
        serde_json::from_str(payload).map_err(|error| StorageError::InvalidData {
            message: error.to_string(),
        })?;
    let config = stored.into_domain();
    config
        .validate()
        .map_err(|error| StorageError::InvalidData {
            message: error.to_string(),
        })?;

    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_roundtrips_through_json() {
        let config = AppConfig::default();
        let encoded = encode(&config).unwrap();
        let decoded = decode(&encoded).unwrap();

        assert_eq!(config, decoded);
    }

    #[test]
    fn custom_thresholds_and_intervals_roundtrip() {
        let mut config = AppConfig {
            poll_interval: Duration::seconds(120),
            backup_grace: Duration::hours(2),
            ..AppConfig::default()
        };
        config.alerts.cpu.warning_threshold = 65.0;
        config.alerts.cpu.critical_threshold = 92.0;
        config.alerts.cpu.warning_release_threshold = 60.0;
        config.alerts.cpu.critical_release_threshold = 87.0;
        config.alerts.cpu.min_sustained = Duration::milliseconds(4500);
        config.alerts.cpu.clear_cooldown = Duration::milliseconds(1250);
        config.alerts.cpu.suggested_action = "Acción de prueba".to_owned();

        let encoded = encode(&config).unwrap();
        let decoded = decode(&encoded).unwrap();

        assert_eq!(config, decoded);
    }

    #[test]
    fn invalid_json_is_rejected() {
        assert!(matches!(
            decode("not json"),
            Err(StorageError::InvalidData { .. })
        ));
    }

    #[test]
    fn invalid_config_is_not_encoded() {
        let mut config = AppConfig::default();
        config.alerts.cpu.warning_threshold = config.alerts.memory.critical_threshold;

        assert!(matches!(
            encode(&config),
            Err(StorageError::InvalidData { .. })
        ));
    }
}
