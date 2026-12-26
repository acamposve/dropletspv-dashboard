//! Core domain contracts for dropletspv-dashboard.
//!
//! This crate contains no I/O, no GTK and no network dependencies. Entities, value
//! objects, validation and alert policy live here so the UI and infrastructure adapters
//! can share a single vocabulary.

pub mod alerting;
pub mod api;
pub mod audit;
pub mod catalog;
pub mod commands;
pub mod cost;
pub mod droplet;
pub mod errors;
pub mod metrics;
pub mod ports;
pub mod security;
pub mod settings;
pub mod validation;

pub use alerting::{AlertConfig, AlertLevel, AlertMetric, AlertRule, AlertState};
pub use api::{
    Action, ActionStatus, Backup, BackupPolicy, BackupWindow, CreateDropletOutcome,
    CreationReconciliation, DeletionReconciliation, Image, MetricsFetch, Region, Size, Snapshot,
    SshKey,
};
pub use audit::{AuditAction, AuditEntry, AuditOutcome};
pub use catalog::{CachedCatalog, CatalogKind};
pub use commands::{
    CreateDropletQuote, CreateDropletRequest, DeleteDropletConfirmation, DropletDeletionPreview,
};
pub use cost::{total_monthly_cost_usd, validate_monthly_cost_usd};
pub use droplet::{BackupStatus, CachedDropletList, DropletId, DropletStatus, DropletSummary};
pub use errors::{ApiError, ApiErrorKind, CredentialError, DomainError, StorageError};
pub use metrics::{DropletMetricsSnapshot, LoadAverage, Staleness};
pub use ports::{Clock, DigitalOceanApi, MetricsProvider, SecretStore, Storage, SystemClock};
pub use security::DigitalOceanToken;
pub use settings::AppConfig;
pub use validation::{
    DropletName, ImageRef, MAX_TAGS, RegionSlug, SizeSlug, SshKeyRef, validate_tags,
};
