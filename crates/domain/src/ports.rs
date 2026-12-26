use time::OffsetDateTime;

use crate::audit::AuditEntry;
use crate::catalog::{CachedCatalog, CatalogKind};
use crate::droplet::{CachedDropletList, DropletId, DropletSummary};
use crate::errors::{CredentialError, StorageError};
use crate::metrics::DropletMetricsSnapshot;
use crate::security::DigitalOceanToken;
use crate::settings::AppConfig;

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
