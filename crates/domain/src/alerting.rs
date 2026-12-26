use time::{Duration, OffsetDateTime};

use crate::errors::DomainError;

/// Metrics governed by the saturation alert engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlertMetric {
    Cpu,
    Memory,
    Disk,
}

impl AlertMetric {
    /// Every metric with an alert rule in the MVP.
    pub const ALL: [Self; 3] = [Self::Cpu, Self::Memory, Self::Disk];
}

/// Current severity of an alert.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlertLevel {
    Ok,
    Warning,
    Critical,
}

impl AlertLevel {
    /// Whether the level represents an active alert.
    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Ok)
    }
}

/// Public state of an alert, suitable for rendering in the UI.
#[derive(Debug, Clone, PartialEq)]
pub struct AlertState {
    pub metric: AlertMetric,
    pub level: AlertLevel,
    pub current_value: Option<f64>,
    pub threshold: Option<f64>,
    pub window: Duration,
    pub active_since: Option<OffsetDateTime>,
    pub last_sample_at: Option<OffsetDateTime>,
    pub suggested_action: Option<String>,
}

impl AlertState {
    /// Whether the alert is currently active.
    pub const fn is_active(&self) -> bool {
        self.level.is_active()
    }
}

/// Configurable thresholds and timers for one alert metric.
#[derive(Debug, Clone, PartialEq)]
pub struct AlertRule {
    pub metric: AlertMetric,
    pub warning_threshold: f64,
    pub critical_threshold: f64,
    pub warning_release_threshold: f64,
    pub critical_release_threshold: f64,
    pub min_sustained: Duration,
    pub clear_cooldown: Duration,
    pub suggested_action: String,
}

impl AlertRule {
    /// Validates thresholds, ordering, timers and the suggested action.
    pub fn validate(&self) -> Result<(), DomainError> {
        for threshold in [
            self.warning_threshold,
            self.critical_threshold,
            self.warning_release_threshold,
            self.critical_release_threshold,
        ] {
            if !threshold.is_finite() || !(0.0..=100.0).contains(&threshold) {
                return Err(DomainError::InvalidAlertRule {
                    reason: "thresholds must be finite and within 0..=100",
                });
            }
        }

        if self.warning_threshold >= self.critical_threshold {
            return Err(DomainError::InvalidAlertRule {
                reason: "critical threshold must be greater than warning threshold",
            });
        }
        if self.warning_release_threshold >= self.warning_threshold {
            return Err(DomainError::InvalidAlertRule {
                reason: "warning release threshold must be lower than warning threshold",
            });
        }
        if self.critical_release_threshold >= self.critical_threshold {
            return Err(DomainError::InvalidAlertRule {
                reason: "critical release threshold must be lower than critical threshold",
            });
        }
        if self.warning_release_threshold > self.critical_release_threshold {
            return Err(DomainError::InvalidAlertRule {
                reason: "warning release threshold must not exceed critical release threshold",
            });
        }
        if self.min_sustained <= Duration::ZERO {
            return Err(DomainError::InvalidAlertRule {
                reason: "minimum sustained window must be positive",
            });
        }
        if self.clear_cooldown <= Duration::ZERO {
            return Err(DomainError::InvalidAlertRule {
                reason: "clear cooldown must be positive",
            });
        }
        if self.suggested_action.trim().is_empty() {
            return Err(DomainError::InvalidAlertRule {
                reason: "suggested action must not be empty",
            });
        }

        Ok(())
    }
}

/// Default and user-configurable alert rules for CPU, memory and disk.
#[derive(Debug, Clone, PartialEq)]
pub struct AlertConfig {
    pub cpu: AlertRule,
    pub memory: AlertRule,
    pub disk: AlertRule,
}

impl AlertConfig {
    /// Returns the rules for all MVP metrics.
    pub fn rules(&self) -> impl Iterator<Item = &AlertRule> + '_ {
        [&self.cpu, &self.memory, &self.disk].into_iter()
    }

    /// Returns the rule for a specific metric.
    pub fn rule(&self, metric: AlertMetric) -> &AlertRule {
        match metric {
            AlertMetric::Cpu => &self.cpu,
            AlertMetric::Memory => &self.memory,
            AlertMetric::Disk => &self.disk,
        }
    }

    /// Validates every rule and the metric associated with each one.
    pub fn validate(&self) -> Result<(), DomainError> {
        if self.cpu.metric != AlertMetric::Cpu {
            return Err(DomainError::InvalidAlertRule {
                reason: "cpu rule must target the CPU metric",
            });
        }
        if self.memory.metric != AlertMetric::Memory {
            return Err(DomainError::InvalidAlertRule {
                reason: "memory rule must target the memory metric",
            });
        }
        if self.disk.metric != AlertMetric::Disk {
            return Err(DomainError::InvalidAlertRule {
                reason: "disk rule must target the disk metric",
            });
        }

        self.cpu.validate()?;
        self.memory.validate()?;
        self.disk.validate()?;

        Ok(())
    }
}

impl Default for AlertConfig {
    fn default() -> Self {
        Self {
            cpu: AlertRule {
                metric: AlertMetric::Cpu,
                warning_threshold: 75.0,
                critical_threshold: 90.0,
                warning_release_threshold: 70.0,
                critical_release_threshold: 85.0,
                min_sustained: Duration::minutes(3),
                clear_cooldown: Duration::minutes(5),
                suggested_action:
                    "Revisar procesos y considerar redimensionar el Droplet o distribuir la carga."
                        .to_owned(),
            },
            memory: AlertRule {
                metric: AlertMetric::Memory,
                warning_threshold: 80.0,
                critical_threshold: 95.0,
                warning_release_threshold: 75.0,
                critical_release_threshold: 90.0,
                min_sustained: Duration::minutes(3),
                clear_cooldown: Duration::minutes(5),
                suggested_action:
                    "Revisar consumo, swap y memoria disponible; considerar redimensionar."
                        .to_owned(),
            },
            disk: AlertRule {
                metric: AlertMetric::Disk,
                warning_threshold: 80.0,
                critical_threshold: 95.0,
                warning_release_threshold: 75.0,
                critical_release_threshold: 90.0,
                min_sustained: Duration::minutes(3),
                clear_cooldown: Duration::minutes(5),
                suggested_action:
                    "Revisar logs, archivos temporales y snapshots; considerar ampliar el disco."
                        .to_owned(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_rule() -> AlertRule {
        AlertRule {
            metric: AlertMetric::Cpu,
            warning_threshold: 75.0,
            critical_threshold: 90.0,
            warning_release_threshold: 70.0,
            critical_release_threshold: 85.0,
            min_sustained: Duration::minutes(3),
            clear_cooldown: Duration::minutes(5),
            suggested_action: "Revisar la carga.".to_owned(),
        }
    }

    #[test]
    fn default_config_is_valid_and_matches_spec() {
        let config = AlertConfig::default();
        assert!(config.validate().is_ok());

        assert_eq!(config.cpu.warning_threshold, 75.0);
        assert_eq!(config.cpu.critical_threshold, 90.0);
        assert_eq!(config.memory.warning_threshold, 80.0);
        assert_eq!(config.disk.critical_threshold, 95.0);
        assert_eq!(config.cpu.min_sustained, Duration::minutes(3));
        assert_eq!(config.cpu.clear_cooldown, Duration::minutes(5));
        assert_eq!(config.rules().count(), 3);
        assert_eq!(config.rule(AlertMetric::Memory).metric, AlertMetric::Memory);
    }

    #[test]
    fn valid_rule_passes_validation() {
        assert!(valid_rule().validate().is_ok());
    }

    #[test]
    fn threshold_ordering_is_enforced() {
        let mut rule = valid_rule();
        rule.critical_threshold = rule.warning_threshold;
        assert!(matches!(
            rule.validate(),
            Err(DomainError::InvalidAlertRule { .. })
        ));

        let mut rule = valid_rule();
        rule.warning_release_threshold = rule.warning_threshold;
        assert!(matches!(
            rule.validate(),
            Err(DomainError::InvalidAlertRule { .. })
        ));

        let mut rule = valid_rule();
        rule.critical_release_threshold = rule.critical_threshold;
        assert!(matches!(
            rule.validate(),
            Err(DomainError::InvalidAlertRule { .. })
        ));

        let mut rule = valid_rule();
        rule.warning_release_threshold = 86.0;
        assert!(matches!(
            rule.validate(),
            Err(DomainError::InvalidAlertRule { .. })
        ));
    }

    #[test]
    fn thresholds_must_be_finite_and_within_zero_to_one_hundred() {
        for invalid in [f64::NAN, f64::INFINITY, -1.0, 100.1] {
            let mut rule = valid_rule();
            rule.warning_threshold = invalid;
            assert!(
                matches!(rule.validate(), Err(DomainError::InvalidAlertRule { .. })),
                "should reject {invalid:?}"
            );
        }
    }

    #[test]
    fn durations_must_be_positive() {
        let mut rule = valid_rule();
        rule.min_sustained = Duration::ZERO;
        assert!(matches!(
            rule.validate(),
            Err(DomainError::InvalidAlertRule { .. })
        ));

        let mut rule = valid_rule();
        rule.clear_cooldown = Duration::ZERO;
        assert!(matches!(
            rule.validate(),
            Err(DomainError::InvalidAlertRule { .. })
        ));
    }

    #[test]
    fn suggested_action_must_not_be_empty() {
        let mut rule = valid_rule();
        rule.suggested_action = "   ".to_owned();
        assert!(matches!(
            rule.validate(),
            Err(DomainError::InvalidAlertRule { .. })
        ));
    }

    #[test]
    fn config_rejects_rules_with_wrong_metric() {
        let mut config = AlertConfig::default();
        config.cpu.metric = AlertMetric::Memory;
        assert!(matches!(
            config.validate(),
            Err(DomainError::InvalidAlertRule { .. })
        ));
    }

    #[test]
    fn alert_level_reports_activity() {
        assert!(!AlertLevel::Ok.is_active());
        assert!(AlertLevel::Warning.is_active());
        assert!(AlertLevel::Critical.is_active());
    }
}
