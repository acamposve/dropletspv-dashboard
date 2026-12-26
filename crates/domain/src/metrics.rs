use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::errors::DomainError;

/// One-minute, five-minute and fifteen-minute load averages.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LoadAverage {
    pub one: f64,
    pub five: f64,
    pub fifteen: f64,
}

impl LoadAverage {
    /// Validates that every load average is finite and non-negative.
    pub fn validate(&self) -> Result<(), DomainError> {
        for (field, value) in [
            ("load_avg.one", self.one),
            ("load_avg.five", self.five),
            ("load_avg.fifteen", self.fifteen),
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err(DomainError::InvalidMetricValue {
                    field,
                    reason: "must be finite and non-negative",
                });
            }
        }
        Ok(())
    }
}

/// Freshness of a metrics snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Staleness {
    Fresh,
    Stale,
    Unavailable,
}

/// Latest known telemetry for one Droplet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DropletMetricsSnapshot {
    pub cpu_percent: Option<f64>,
    pub memory_percent: Option<f64>,
    pub disk_percent: Option<f64>,
    pub load_avg: Option<LoadAverage>,
    pub fetched_at: OffsetDateTime,
    pub staleness: Staleness,
}

impl DropletMetricsSnapshot {
    /// Validates that every present metric is finite and within its domain.
    pub fn validate(&self) -> Result<(), DomainError> {
        for (field, value) in [
            ("cpu_percent", self.cpu_percent),
            ("memory_percent", self.memory_percent),
            ("disk_percent", self.disk_percent),
        ] {
            if let Some(value) = value {
                if !value.is_finite() || !(0.0..=100.0).contains(&value) {
                    return Err(DomainError::InvalidMetricValue {
                        field,
                        reason: "percentage must be finite and within 0..=100",
                    });
                }
            }
        }

        if let Some(load_avg) = &self.load_avg {
            load_avg.validate()?;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use time::OffsetDateTime;

    use super::*;

    fn sample_metrics() -> DropletMetricsSnapshot {
        DropletMetricsSnapshot {
            cpu_percent: Some(42.5),
            memory_percent: Some(61.0),
            disk_percent: Some(77.25),
            load_avg: Some(LoadAverage {
                one: 0.25,
                five: 0.50,
                fifteen: 0.75,
            }),
            fetched_at: OffsetDateTime::UNIX_EPOCH,
            staleness: Staleness::Fresh,
        }
    }

    #[test]
    fn sample_metrics_are_valid() {
        assert!(sample_metrics().validate().is_ok());
    }

    #[test]
    fn percentages_reject_non_finite_and_out_of_range_values() {
        for invalid in [f64::NAN, f64::INFINITY, -0.1, 100.1] {
            let mut metrics = sample_metrics();
            metrics.cpu_percent = Some(invalid);

            assert!(
                matches!(
                    metrics.validate(),
                    Err(DomainError::InvalidMetricValue {
                        field: "cpu_percent",
                        ..
                    })
                ),
                "should reject {invalid:?}"
            );
        }
    }

    #[test]
    fn absent_metric_values_are_allowed() {
        let mut metrics = sample_metrics();
        metrics.cpu_percent = None;
        metrics.memory_percent = None;
        metrics.disk_percent = None;
        metrics.load_avg = None;
        metrics.staleness = Staleness::Unavailable;

        assert!(metrics.validate().is_ok());
    }

    #[test]
    fn load_average_rejects_negative_and_non_finite_values() {
        for invalid in [f64::NAN, f64::INFINITY, -1.0] {
            let mut metrics = sample_metrics();
            metrics.load_avg = Some(LoadAverage {
                one: invalid,
                five: 0.50,
                fifteen: 0.75,
            });

            assert!(
                matches!(
                    metrics.validate(),
                    Err(DomainError::InvalidMetricValue {
                        field: "load_avg.one",
                        ..
                    })
                ),
                "should reject {invalid:?}"
            );
        }
    }

    #[test]
    fn metrics_serialize_and_deserialize() {
        let metrics = sample_metrics();
        let encoded = serde_json::to_string(&metrics).unwrap();
        let decoded: DropletMetricsSnapshot = serde_json::from_str(&encoded).unwrap();

        assert_eq!(metrics, decoded);
    }

    #[test]
    fn staleness_serializes_with_contract_variant_names() {
        assert_eq!(
            serde_json::to_value(Staleness::Fresh).unwrap(),
            json!("Fresh")
        );
        assert_eq!(
            serde_json::to_value(Staleness::Stale).unwrap(),
            json!("Stale")
        );
        assert_eq!(
            serde_json::to_value(Staleness::Unavailable).unwrap(),
            json!("Unavailable")
        );
    }
}
