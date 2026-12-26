use time::Duration;

use crate::alerting::AlertConfig;
use crate::errors::DomainError;

/// User-configurable application settings persisted in SQLite.
#[derive(Debug, Clone, PartialEq)]
pub struct AppConfig {
    pub poll_interval: Duration,
    pub backup_grace: Duration,
    pub alerts: AlertConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            poll_interval: Duration::seconds(60),
            backup_grace: Duration::hours(6),
            alerts: AlertConfig::default(),
        }
    }
}

impl AppConfig {
    /// Validates polling, backup grace and alert thresholds.
    pub fn validate(&self) -> Result<(), DomainError> {
        if self.poll_interval <= Duration::ZERO {
            return Err(DomainError::InvalidAppConfig {
                reason: "poll interval must be positive",
            });
        }
        if self.backup_grace < Duration::ZERO {
            return Err(DomainError::InvalidAppConfig {
                reason: "backup grace must not be negative",
            });
        }

        self.alerts.validate()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_spec() {
        let config = AppConfig::default();

        assert_eq!(config.poll_interval, Duration::seconds(60));
        assert_eq!(config.backup_grace, Duration::hours(6));
        assert!(config.validate().is_ok());
    }

    #[test]
    fn poll_interval_must_be_positive() {
        let config = AppConfig {
            poll_interval: Duration::ZERO,
            ..AppConfig::default()
        };

        assert!(matches!(
            config.validate(),
            Err(DomainError::InvalidAppConfig { .. })
        ));
    }

    #[test]
    fn backup_grace_may_be_zero_but_not_negative() {
        let zero_grace = AppConfig {
            backup_grace: Duration::ZERO,
            ..AppConfig::default()
        };
        assert!(zero_grace.validate().is_ok());

        let negative_grace = AppConfig {
            backup_grace: Duration::seconds(-1),
            ..AppConfig::default()
        };
        assert!(matches!(
            negative_grace.validate(),
            Err(DomainError::InvalidAppConfig { .. })
        ));
    }

    #[test]
    fn invalid_alert_configuration_is_reported() {
        let mut config = AppConfig::default();
        config.alerts.cpu.warning_threshold = config.alerts.cpu.critical_threshold;

        assert!(matches!(
            config.validate(),
            Err(DomainError::InvalidAlertRule { .. })
        ));
    }
}
