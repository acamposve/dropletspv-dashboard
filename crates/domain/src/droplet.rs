use std::net::Ipv4Addr;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::cost::validate_monthly_cost_usd;
use crate::errors::DomainError;

/// DigitalOcean Droplet identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DropletId(pub u64);

/// Known DigitalOcean Droplet states, plus a forward-compatible unknown value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DropletStatus {
    New,
    Active,
    Off,
    Archive,
    Unknown(String),
}

/// Backup health derived from the backup policy and the latest backup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BackupStatus {
    Disabled,
    Pending,
    Current,
    Overdue,
    Unknown,
}

/// Cached summary of a Droplet shown in the dashboard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DropletSummary {
    pub id: DropletId,
    pub name: String,
    pub status: DropletStatus,
    pub region: String,
    pub size_slug: String,
    pub vcpus: u32,
    pub memory_mb: u32,
    pub disk_gb: u32,
    pub ip_v4: Option<Ipv4Addr>,
    pub tags: Vec<String>,
    pub monthly_cost_usd: Decimal,
    pub backup_status: BackupStatus,
    pub last_backup_at: Option<OffsetDateTime>,
    pub last_snapshot_at: Option<OffsetDateTime>,
}

/// Last cached list of Droplets and the instant at which it was fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedDropletList {
    pub droplets: Vec<DropletSummary>,
    pub fetched_at: OffsetDateTime,
}

impl DropletSummary {
    /// Validates the scalar fields that must be present for a usable summary.
    pub fn validate(&self) -> Result<(), DomainError> {
        if self.id.0 == 0 {
            return Err(DomainError::InvalidDropletSummary {
                reason: "droplet id must be positive",
            });
        }
        if self.name.trim().is_empty() {
            return Err(DomainError::InvalidDropletSummary {
                reason: "droplet name must not be empty",
            });
        }
        if self.region.trim().is_empty() {
            return Err(DomainError::InvalidDropletSummary {
                reason: "region must not be empty",
            });
        }
        if self.size_slug.trim().is_empty() {
            return Err(DomainError::InvalidDropletSummary {
                reason: "size slug must not be empty",
            });
        }
        if self.vcpus == 0 {
            return Err(DomainError::InvalidDropletSummary {
                reason: "vcpus must be positive",
            });
        }
        if self.memory_mb == 0 {
            return Err(DomainError::InvalidDropletSummary {
                reason: "memory must be positive",
            });
        }
        if self.disk_gb == 0 {
            return Err(DomainError::InvalidDropletSummary {
                reason: "disk must be positive",
            });
        }

        validate_monthly_cost_usd(self.monthly_cost_usd)?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use rust_decimal::Decimal;
    use time::{Duration, OffsetDateTime};

    use super::*;

    fn sample_summary() -> DropletSummary {
        DropletSummary {
            id: DropletId(123),
            name: "web-01.example.com".to_owned(),
            status: DropletStatus::Active,
            region: "nyc3".to_owned(),
            size_slug: "s-1vcpu-1gb".to_owned(),
            vcpus: 1,
            memory_mb: 1024,
            disk_gb: 25,
            ip_v4: Some(Ipv4Addr::new(203, 0, 113, 10)),
            tags: vec!["web".to_owned(), "env:prod".to_owned()],
            monthly_cost_usd: Decimal::new(600, 2),
            backup_status: BackupStatus::Current,
            last_backup_at: Some(OffsetDateTime::UNIX_EPOCH + Duration::hours(2)),
            last_snapshot_at: Some(OffsetDateTime::UNIX_EPOCH + Duration::days(1)),
        }
    }

    #[test]
    fn sample_summary_is_valid() {
        assert!(sample_summary().validate().is_ok());
    }

    #[test]
    fn summary_rejects_invalid_scalar_fields() {
        let mut summary = sample_summary();
        summary.id = DropletId(0);
        assert!(matches!(
            summary.validate(),
            Err(DomainError::InvalidDropletSummary { .. })
        ));

        let mut summary = sample_summary();
        summary.name = "   ".to_owned();
        assert!(matches!(
            summary.validate(),
            Err(DomainError::InvalidDropletSummary { .. })
        ));

        let mut summary = sample_summary();
        summary.vcpus = 0;
        assert!(matches!(
            summary.validate(),
            Err(DomainError::InvalidDropletSummary { .. })
        ));

        let mut summary = sample_summary();
        summary.monthly_cost_usd = Decimal::new(-1, 2);
        assert_eq!(summary.validate(), Err(DomainError::NegativeMonthlyCost));
    }

    #[test]
    fn summary_serializes_and_deserializes() {
        let summary = sample_summary();
        let encoded = serde_json::to_string(&summary).unwrap();
        let decoded: DropletSummary = serde_json::from_str(&encoded).unwrap();

        assert_eq!(summary, decoded);
    }
}
