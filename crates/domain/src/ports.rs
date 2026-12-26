use async_trait::async_trait;
use time::OffsetDateTime;

use crate::api::{
    Action, Backup, BackupPolicy, CreateDropletOutcome, CreationReconciliation,
    DeletionReconciliation, Image, MetricsFetch, Region, Size, Snapshot, SshKey,
};
use crate::audit::AuditEntry;
use crate::catalog::{CachedCatalog, CatalogKind};
use crate::commands::{CreateDropletRequest, DeleteDropletConfirmation};
use crate::droplet::{CachedDropletList, DropletId, DropletSummary};
use crate::errors::{ApiError, CredentialError, StorageError};
use crate::metrics::DropletMetricsSnapshot;
use crate::security::DigitalOceanToken;
use crate::settings::AppConfig;
use crate::validation::DropletName;

/// Port for reading the current UTC instant.
///
/// Implementations are provided by the composition root; tests can use a fixed clock.
pub trait Clock: Send + Sync {
    /// Returns the current instant in UTC.
    fn now(&self) -> OffsetDateTime;
}

/// Local persistence port.
///
/// The methods are intentionally synchronous because SQLite is blocking. The
/// application layer must call them outside the GTK main thread and outside
/// async executor threads (for example, via a blocking worker).
pub trait Storage: Send {
    /// Returns the last cached Droplet list and the time it was fetched.
    fn load_droplet_cache(&self) -> Result<Option<CachedDropletList>, StorageError>;

    /// Replaces the cached Droplet list and records its fetch time.
    fn save_droplet_cache(
        &mut self,
        droplets: &[DropletSummary],
        fetched_at: OffsetDateTime,
    ) -> Result<(), StorageError>;

    /// Appends a fresh metrics observation to the short history.
    ///
    /// Implementations must reject non-fresh snapshots and snapshots without values.
    fn save_metrics_snapshot(
        &mut self,
        droplet_id: DropletId,
        snapshot: &DropletMetricsSnapshot,
    ) -> Result<(), StorageError>;

    /// Returns the most recent cached metrics snapshot with its stored freshness.
    fn load_latest_metrics(
        &self,
        droplet_id: DropletId,
    ) -> Result<Option<DropletMetricsSnapshot>, StorageError>;

    /// Returns the most recent cached metrics snapshot marked as `Stale`.
    fn load_metrics_for_fallback(
        &self,
        droplet_id: DropletId,
    ) -> Result<Option<DropletMetricsSnapshot>, StorageError>;

    /// Returns up to `limit` fresh metric samples in ascending timestamp order.
    fn load_metrics_history(
        &self,
        droplet_id: DropletId,
        limit: usize,
    ) -> Result<Vec<DropletMetricsSnapshot>, StorageError>;

    /// Removes a Droplet from the cache and its metrics history.
    fn delete_droplet(&mut self, droplet_id: DropletId) -> Result<(), StorageError>;

    /// Loads the persisted application settings, if any.
    fn load_config(&self) -> Result<Option<AppConfig>, StorageError>;

    /// Persists the application settings.
    fn save_config(&mut self, config: &AppConfig) -> Result<(), StorageError>;

    /// Appends an audit entry. Entries containing secret markers must be rejected.
    fn append_audit(&mut self, entry: &AuditEntry) -> Result<(), StorageError>;

    /// Returns up to `limit` audit entries, newest first.
    fn load_audit(&self, limit: usize) -> Result<Vec<AuditEntry>, StorageError>;

    /// Loads a cached catalog payload, if any.
    fn load_catalog_cache(&self, kind: CatalogKind) -> Result<Option<CachedCatalog>, StorageError>;

    /// Replaces the cached payload for a catalog family.
    fn save_catalog_cache(&mut self, catalog: &CachedCatalog) -> Result<(), StorageError>;
}

/// Operating-system credential storage port.
///
/// Implementations are synchronous because the Secret Service D-Bus API is
/// blocking. Callers must not run these methods on the GTK thread.
pub trait SecretStore: Send + Sync {
    /// Loads the stored token, or `None` when no token is configured.
    fn load_token(&self) -> Result<Option<DigitalOceanToken>, CredentialError>;

    /// Stores or replaces the token.
    fn store_token(&self, token: &DigitalOceanToken) -> Result<(), CredentialError>;

    /// Replaces the token while preserving the service and account attributes.
    fn rotate_token(&self, token: &DigitalOceanToken) -> Result<(), CredentialError> {
        self.store_token(token)
    }

    /// Removes the token. Deleting an already absent token succeeds.
    fn delete_token(&self) -> Result<(), CredentialError>;
}

/// System implementation of the injectable clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> OffsetDateTime {
        OffsetDateTime::now_utc()
    }
}

/// Async port for DigitalOcean Droplet, catalog, backup and action operations.
///
/// The adapter validates the DigitalOcean boundary, normalizes errors and never
/// exposes a token or an `Authorization` header through this port.
#[async_trait]
pub trait DigitalOceanApi: Send + Sync {
    /// Lists all standard and GPU Droplets, deduplicated by ID.
    async fn list_droplets(&self) -> Result<Vec<DropletSummary>, ApiError>;

    /// Retrieves one Droplet by ID.
    async fn get_droplet(&self, droplet_id: DropletId) -> Result<DropletSummary, ApiError>;

    /// Lists Droplets whose name matches exactly (case-insensitive in the API).
    async fn find_droplets_by_name(
        &self,
        name: &DropletName,
    ) -> Result<Vec<DropletSummary>, ApiError>;

    /// Lists available sizes with their monthly prices.
    async fn list_sizes(&self) -> Result<Vec<Size>, ApiError>;

    /// Lists regions.
    async fn list_regions(&self) -> Result<Vec<Region>, ApiError>;

    /// Lists distribution images suitable for creation.
    async fn list_images(&self) -> Result<Vec<Image>, ApiError>;

    /// Lists SSH keys registered in the account.
    async fn list_ssh_keys(&self) -> Result<Vec<SshKey>, ApiError>;

    /// Lists backups belonging to a Droplet.
    async fn list_backups(&self, droplet_id: DropletId) -> Result<Vec<Backup>, ApiError>;

    /// Lists snapshots belonging to a Droplet.
    async fn list_snapshots(&self, droplet_id: DropletId) -> Result<Vec<Snapshot>, ApiError>;

    /// Retrieves the backup policy for a Droplet.
    async fn get_backup_policy(&self, droplet_id: DropletId) -> Result<BackupPolicy, ApiError>;

    /// Creates a Droplet after validating the request. Never retries automatically.
    async fn create_droplet(
        &self,
        request: &CreateDropletRequest,
    ) -> Result<CreateDropletOutcome, ApiError>;

    /// Validates the deletion confirmation and deletes its preview ID.
    ///
    /// The application use case still re-reads and reconciles the target before
    /// invoking this transport operation. The confirmation preserves the exact
    /// typed name and irreversible-action acknowledgement checks.
    async fn delete_droplet(
        &self,
        confirmation: &DeleteDropletConfirmation,
    ) -> Result<(), ApiError>;

    /// Retrieves the state of an action.
    async fn get_action(&self, action_id: u64) -> Result<Action, ApiError>;

    /// Resolves an ambiguous creation by name and request start time.
    async fn reconcile_creation(
        &self,
        name: &DropletName,
        requested_at: OffsetDateTime,
    ) -> Result<CreationReconciliation, ApiError>;

    /// Resolves an ambiguous deletion by reading the Droplet.
    async fn reconcile_deletion(
        &self,
        droplet_id: DropletId,
    ) -> Result<DeletionReconciliation, ApiError>;
}

/// Async port for metrics retrieval with cache degradation.
///
/// The returned snapshot is always present: `Fresh` after a successful read,
/// `Stale` from the cache after a failed read, or `Unavailable` when no
/// telemetry or cache exists. API and storage failures are returned alongside
/// the snapshot so callers do not hide authentication problems behind cached
/// data.
#[async_trait]
pub trait MetricsProvider: Send + Sync {
    /// Fetches metrics for a Droplet, persists fresh telemetry and degrades safely.
    async fn fetch_metrics(&self, droplet_id: DropletId) -> MetricsFetch;
}
