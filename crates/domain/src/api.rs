use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::errors::{ApiError, StorageError};
use crate::metrics::DropletMetricsSnapshot;

/// DigitalOcean size with its monthly plan price.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub slug: String,
    pub vcpus: u32,
    pub memory_mb: u32,
    pub disk_gb: u32,
    pub price_monthly_usd: Decimal,
    pub regions: Vec<String>,
    pub available: bool,
}

/// DigitalOcean region.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Region {
    pub slug: String,
    pub name: String,
    pub available: bool,
    pub sizes: Vec<String>,
}

/// Distribution image offered by DigitalOcean.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Image {
    pub id: u64,
    pub name: String,
    pub slug: Option<String>,
    pub distribution: Option<String>,
    pub regions: Vec<String>,
    pub available: bool,
}

/// SSH key registered in the account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshKey {
    pub id: u64,
    pub name: String,
    pub fingerprint: String,
}

/// Backup belonging to a Droplet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Backup {
    pub id: u64,
    pub name: Option<String>,
    pub created_at: OffsetDateTime,
}

/// Snapshot belonging to a Droplet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub id: u64,
    pub name: String,
    pub created_at: OffsetDateTime,
}

/// Window in which the next automatic backup is expected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupWindow {
    pub start: OffsetDateTime,
    pub end: OffsetDateTime,
}

/// Backup policy for a Droplet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupPolicy {
    pub backup_enabled: bool,
    pub plan: Option<String>,
    pub next_backup_window: Option<BackupWindow>,
}

/// Status of a DigitalOcean action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionStatus {
    InProgress,
    Completed,
    Errored,
    Unknown(String),
}

/// Long-running DigitalOcean action, such as a Droplet creation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Action {
    pub id: u64,
    pub status: ActionStatus,
    pub resource_id: Option<u64>,
    pub resource_type: Option<String>,
    pub started_at: Option<OffsetDateTime>,
    pub completed_at: Option<OffsetDateTime>,
    pub action_type: Option<String>,
}

/// Result of a successful `POST /v2/droplets`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateDropletOutcome {
    pub droplet: crate::droplet::DropletSummary,
    pub action_ids: Vec<u64>,
}

/// Outcome of reconciling an ambiguous creation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreationReconciliation {
    Created(crate::droplet::DropletSummary),
    NotCreated,
    Ambiguous(Vec<crate::droplet::DropletSummary>),
}

/// Outcome of reconciling an ambiguous deletion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeletionReconciliation {
    Deleted,
    StillExists(crate::droplet::DropletSummary),
}

/// Result of a metrics read, including degradation and cache errors.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricsFetch {
    pub snapshot: DropletMetricsSnapshot,
    pub api_error: Option<ApiError>,
    pub storage_error: Option<StorageError>,
}
