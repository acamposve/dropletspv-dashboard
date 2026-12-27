use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use dropletspv_alerting::{AlertEngine, MetricObservation};
use dropletspv_domain::{
    ActionStatus, AlertState, ApiError, ApiErrorKind, AppConfig, AuditAction, AuditEntry,
    AuditOutcome, CachedCatalog, CatalogKind, Clock, CreateDropletOutcome, CreateDropletQuote,
    CreationReconciliation, CredentialError, DeleteDropletConfirmation, DeletionReconciliation,
    DigitalOceanToken, DropletDeletionPreview, DropletId, DropletMetricsSnapshot, DropletName,
    DropletSummary, Image, MetricsFetch, Region, SecretStore, Size, SshKey, Staleness, Storage,
    StorageError, total_monthly_cost_usd,
};
use rust_decimal::Decimal;
use serde::Serialize;
use serde::de::DeserializeOwned;
use time::OffsetDateTime;

use crate::backup::{compute_backup_status, latest_backup_at, latest_snapshot_at};
use crate::catalog::{CatalogState, build_quote};
use crate::error::{ErrorCategory, SessionError, UserFacingError};
use crate::session::{AppSession, SessionProvider};
use crate::timing::{CATALOG_REFRESH_INTERVAL, stale_after_for};
use crate::view_model::{
    ActionView, CreateDropletDraft, CreateViewModel, DashboardViewModel, DeleteDropletInput,
    DeleteViewModel, DropletView, MutationResultView,
};

const METRICS_HISTORY_LIMIT: usize = 500;

/// Cached alert engines for the three MVP metrics.
struct AlertEngines {
    cpu: AlertEngine,
    memory: AlertEngine,
    disk: AlertEngine,
}

impl AlertEngines {
    fn new(config: &AppConfig) -> Self {
        Self {
            cpu: AlertEngine::new(config.alerts.cpu.clone())
                .expect("application configuration is validated before creating alert engines"),
            memory: AlertEngine::new(config.alerts.memory.clone())
                .expect("application configuration is validated before creating alert engines"),
            disk: AlertEngine::new(config.alerts.disk.clone())
                .expect("application configuration is validated before creating alert engines"),
        }
    }

    fn evaluate(&mut self, snapshot: &DropletMetricsSnapshot) {
        self.cpu.evaluate(observation(
            snapshot.cpu_percent,
            snapshot.fetched_at,
            snapshot.staleness,
        ));
        self.memory.evaluate(observation(
            snapshot.memory_percent,
            snapshot.fetched_at,
            snapshot.staleness,
        ));
        self.disk.evaluate(observation(
            snapshot.disk_percent,
            snapshot.fetched_at,
            snapshot.staleness,
        ));
    }

    fn evaluate_history(&mut self, history: &[DropletMetricsSnapshot]) {
        for snapshot in history {
            self.evaluate(snapshot);
        }
    }

    fn states(&self) -> Vec<AlertState> {
        vec![self.cpu.state(), self.memory.state(), self.disk.state()]
    }
}

fn observation(
    value: Option<f64>,
    observed_at: OffsetDateTime,
    staleness: Staleness,
) -> MetricObservation {
    match staleness {
        Staleness::Fresh => MetricObservation::fresh(value, observed_at),
        Staleness::Stale => MetricObservation::stale(value, observed_at),
        Staleness::Unavailable => MetricObservation::unavailable(observed_at),
    }
}

#[derive(Default)]
struct ErrorState {
    credentials: Option<UserFacingError>,
    settings: Option<UserFacingError>,
    dashboard: Option<UserFacingError>,
    metrics: Option<UserFacingError>,
    backups: Option<UserFacingError>,
    mutations: Option<UserFacingError>,
}

impl ErrorState {
    fn primary(&self) -> Option<UserFacingError> {
        self.credentials
            .clone()
            .or_else(|| self.settings.clone())
            .or_else(|| self.dashboard.clone())
            .or_else(|| self.metrics.clone())
            .or_else(|| self.backups.clone())
            .or_else(|| self.mutations.clone())
    }

    fn any(&self) -> bool {
        // Mutation errors are surfaced in the banner/forms but do not make
        // the read-side dashboard data stale.
        self.credentials.is_some()
            || self.settings.is_some()
            || self.dashboard.is_some()
            || self.metrics.is_some()
            || self.backups.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MutationKind {
    Create,
    Delete,
}

enum SessionAcquisition {
    Session(AppSession),
    NoToken,
    Failed,
}

struct CreateResolution {
    outcome: AuditOutcome,
    message: String,
    error: Option<UserFacingError>,
    droplet: Option<DropletSummary>,
    action_ids: Vec<u64>,
    clear_prepared: bool,
    disable_writes: bool,
    audit_detail: String,
}

struct DeleteResolution {
    outcome: AuditOutcome,
    message: String,
    error: Option<UserFacingError>,
    preview: Option<DropletDeletionPreview>,
    clear_preview: bool,
    disable_writes: bool,
    refresh: bool,
    audit_detail: String,
}

/// Application use cases over domain ports.
///
/// The service owns read state and never opens network connections, reads the
/// secret backend directly or touches GTK. All blocking ports are called in
/// `spawn_blocking`, while API and metrics calls run on the dashboard's Tokio
/// runtime.
pub struct AppService<S: Storage + 'static> {
    storage: Arc<Mutex<S>>,
    secret_store: Arc<dyn SecretStore>,
    session: Arc<dyn SessionProvider>,
    clock: Arc<dyn Clock>,
    config: AppConfig,
    droplets: Vec<DropletSummary>,
    list_fetched_at: Option<OffsetDateTime>,
    list_stale: bool,
    metrics: HashMap<DropletId, DropletMetricsSnapshot>,
    alerts: HashMap<DropletId, AlertEngines>,
    token_configured: bool,
    writes_enabled: bool,
    write_scope_blocked: bool,
    last_success_at: Option<OffsetDateTime>,
    errors: ErrorState,
    catalogs: CatalogState,
    prepared_create: Option<CreateDropletQuote>,
    duplicate_name_warning: bool,
    create_error: Option<UserFacingError>,
    create_last_result: Option<MutationResultView>,
    delete_preview: Option<DropletDeletionPreview>,
    delete_error: Option<UserFacingError>,
    delete_last_result: Option<MutationResultView>,
    mutation: Option<MutationKind>,
    tracked_actions: HashMap<u64, ActionView>,
}

impl<S: Storage + 'static> AppService<S> {
    /// Creates a service with default settings and no initial read state.
    pub fn new(
        storage: Arc<Mutex<S>>,
        secret_store: Arc<dyn SecretStore>,
        session: Arc<dyn SessionProvider>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            storage,
            secret_store,
            session,
            clock,
            config: AppConfig::default(),
            droplets: Vec::new(),
            list_fetched_at: None,
            list_stale: false,
            metrics: HashMap::new(),
            alerts: HashMap::new(),
            token_configured: false,
            writes_enabled: false,
            write_scope_blocked: false,
            last_success_at: None,
            errors: ErrorState::default(),
            catalogs: CatalogState::default(),
            prepared_create: None,
            duplicate_name_warning: false,
            create_error: None,
            create_last_result: None,
            delete_preview: None,
            delete_error: None,
            delete_last_result: None,
            mutation: None,
            tracked_actions: HashMap::new(),
        }
    }

    /// Current validated poll interval.
    pub fn poll_interval(&self) -> time::Duration {
        self.config.poll_interval
    }

    /// Whether the last dashboard refresh failed to fetch or cache fresh data.
    pub fn dashboard_refresh_failed(&self) -> bool {
        self.errors.dashboard.is_some() || self.errors.metrics.is_some()
    }

    /// Current token status.
    pub fn token_configured(&self) -> bool {
        self.token_configured
    }

    /// Loads configuration, cached Droplets, cached telemetry and alert history.
    ///
    /// The resulting view is always marked stale until a successful network
    /// refresh. Cached metrics are exposed as `Stale`, never as `Fresh`.
    pub async fn load_cached_dashboard(&mut self) -> DashboardViewModel {
        self.errors.dashboard = None;
        self.errors.metrics = None;
        self.errors.settings = None;
        self.errors.mutations = None;
        self.write_scope_blocked = false;

        match self.with_storage(|storage| storage.load_config()).await {
            Ok(Some(config)) => match config.validate() {
                Ok(()) => self.config = config,
                Err(error) => {
                    self.config = AppConfig::default();
                    self.errors.settings = Some(UserFacingError::from_domain(&error));
                }
            },
            Ok(None) => {}
            Err(error) => {
                self.errors.settings = Some(UserFacingError::from_storage(&error));
            }
        }

        match self
            .with_storage(|storage| storage.load_droplet_cache())
            .await
        {
            Ok(Some(cache)) => {
                self.droplets = cache.droplets;
                self.list_fetched_at = Some(cache.fetched_at);
                self.last_success_at = Some(cache.fetched_at);
                self.list_stale = true;
                self.ensure_engines();
                self.load_cached_metrics_and_history().await;
            }
            Ok(None) => {
                self.droplets.clear();
                self.list_fetched_at = None;
                self.last_success_at = None;
                self.list_stale = false;
                self.metrics.clear();
                self.alerts.clear();
            }
            Err(error) => {
                self.list_stale = true;
                self.errors.dashboard = Some(UserFacingError::from_storage(&error));
            }
        }

        self.load_cached_catalogs().await;

        match self.load_token_status().await {
            Ok(configured) => {
                self.token_configured = configured;
                self.writes_enabled = configured && !self.write_scope_blocked;
                self.errors.credentials = None;
            }
            Err(error) => {
                self.token_configured = false;
                self.writes_enabled = false;
                self.errors.credentials = Some(error);
            }
        }

        self.view_model()
    }

    /// Whether creation catalogs are missing, stale or failed to refresh.
    pub fn catalogs_stale(&self) -> bool {
        self.catalogs
            .is_stale(self.clock.now(), CATALOG_REFRESH_INTERVAL)
            || self.catalogs.error.is_some()
    }

    /// Loads and validates all catalog families from the local cache.
    async fn load_cached_catalogs(&mut self) {
        self.catalogs.error = None;

        match self.load_catalog::<Vec<Size>>(CatalogKind::Sizes).await {
            Ok(Some((sizes, fetched_at))) => {
                self.catalogs.sizes = sizes;
                self.catalogs.sizes_fetched_at = Some(fetched_at);
            }
            Ok(None) => {}
            Err(error) => self.catalogs.error = Some(error),
        }
        match self.load_catalog::<Vec<Region>>(CatalogKind::Regions).await {
            Ok(Some((regions, fetched_at))) => {
                self.catalogs.regions = regions;
                self.catalogs.regions_fetched_at = Some(fetched_at);
            }
            Ok(None) => {}
            Err(error) => self.catalogs.error = Some(error),
        }
        match self.load_catalog::<Vec<Image>>(CatalogKind::Images).await {
            Ok(Some((images, fetched_at))) => {
                self.catalogs.images = images;
                self.catalogs.images_fetched_at = Some(fetched_at);
            }
            Ok(None) => {}
            Err(error) => self.catalogs.error = Some(error),
        }
        match self.load_catalog::<Vec<SshKey>>(CatalogKind::SshKeys).await {
            Ok(Some((ssh_keys, fetched_at))) => {
                self.catalogs.ssh_keys = ssh_keys;
                self.catalogs.ssh_keys_fetched_at = Some(fetched_at);
            }
            Ok(None) => {}
            Err(error) => self.catalogs.error = Some(error),
        }
    }

    async fn load_catalog<T: DeserializeOwned + Send + 'static>(
        &self,
        kind: CatalogKind,
    ) -> Result<Option<(T, OffsetDateTime)>, UserFacingError> {
        match self
            .with_storage(move |storage| storage.load_catalog_cache(kind))
            .await
        {
            Ok(Some(cached)) => {
                let value = serde_json::from_str::<T>(&cached.payload_json).map_err(|error| {
                    UserFacingError::new(
                        ErrorCategory::InvalidResponse,
                        format!(
                            "El catálogo local de {} es inválido: {error}",
                            kind.as_str()
                        ),
                    )
                })?;
                Ok(Some((value, cached.fetched_at)))
            }
            Ok(None) => Ok(None),
            Err(error) => Err(UserFacingError::from_storage(&error)),
        }
    }

    async fn save_catalog<T: Serialize>(
        &self,
        kind: CatalogKind,
        payload: &T,
        fetched_at: OffsetDateTime,
    ) -> Result<(), StorageError> {
        let payload_json =
            serde_json::to_string(payload).map_err(|error| StorageError::InvalidData {
                message: format!("could not encode {} catalog: {error}", kind.as_str()),
            })?;
        let cached = CachedCatalog {
            kind,
            payload_json,
            fetched_at,
        };

        self.with_storage(move |storage| storage.save_catalog_cache(&cached))
            .await
    }

    async fn refresh_catalogs_inner(&mut self, session: &AppSession) -> bool {
        let sizes = match session.api.list_sizes().await {
            Ok(sizes) => sizes,
            Err(error) => {
                self.catalogs.error = Some(UserFacingError::from_api(&error));
                return false;
            }
        };
        let regions = match session.api.list_regions().await {
            Ok(regions) => regions,
            Err(error) => {
                self.catalogs.error = Some(UserFacingError::from_api(&error));
                return false;
            }
        };
        let images = match session.api.list_images().await {
            Ok(images) => images,
            Err(error) => {
                self.catalogs.error = Some(UserFacingError::from_api(&error));
                return false;
            }
        };
        let ssh_keys = match session.api.list_ssh_keys().await {
            Ok(ssh_keys) => ssh_keys,
            Err(error) => {
                self.catalogs.error = Some(UserFacingError::from_api(&error));
                return false;
            }
        };

        let fetched_at = self.clock.now();
        for (kind, stored) in [
            (
                CatalogKind::Sizes,
                self.save_catalog(CatalogKind::Sizes, &sizes, fetched_at)
                    .await,
            ),
            (
                CatalogKind::Regions,
                self.save_catalog(CatalogKind::Regions, &regions, fetched_at)
                    .await,
            ),
            (
                CatalogKind::Images,
                self.save_catalog(CatalogKind::Images, &images, fetched_at)
                    .await,
            ),
            (
                CatalogKind::SshKeys,
                self.save_catalog(CatalogKind::SshKeys, &ssh_keys, fetched_at)
                    .await,
            ),
        ] {
            let _ = kind;
            if let Err(error) = stored {
                self.catalogs.error = Some(UserFacingError::from_storage(&error));
                return false;
            }
        }

        self.catalogs.sizes = sizes;
        self.catalogs.regions = regions;
        self.catalogs.images = images;
        self.catalogs.ssh_keys = ssh_keys;
        self.catalogs.sizes_fetched_at = Some(fetched_at);
        self.catalogs.regions_fetched_at = Some(fetched_at);
        self.catalogs.images_fetched_at = Some(fetched_at);
        self.catalogs.ssh_keys_fetched_at = Some(fetched_at);
        self.catalogs.error = None;
        true
    }

    /// Refreshes catalogs only when they are missing, expired or failed before.
    pub async fn ensure_catalogs_fresh(&mut self) -> DashboardViewModel {
        if !self.catalogs_stale() {
            return self.view_model();
        }

        let session = match self.acquire_session().await {
            SessionAcquisition::Session(session) => session,
            SessionAcquisition::NoToken | SessionAcquisition::Failed => {
                if self.catalogs.error.is_none() {
                    self.catalogs.error = Some(UserFacingError::new(
                        ErrorCategory::Credentials,
                        "No hay una sesión autenticada para cargar los catálogos.",
                    ));
                }
                return self.view_model();
            }
        };

        self.catalogs.error = None;
        let _ = self.refresh_catalogs_inner(&session).await;
        self.view_model()
    }

    /// Forces a catalog refresh, for explicit retries.
    pub async fn refresh_catalogs(&mut self) -> DashboardViewModel {
        let session = match self.acquire_session().await {
            SessionAcquisition::Session(session) => session,
            SessionAcquisition::NoToken | SessionAcquisition::Failed => {
                if self.catalogs.error.is_none() {
                    self.catalogs.error = Some(UserFacingError::new(
                        ErrorCategory::Credentials,
                        "No hay una sesión autenticada para cargar los catálogos.",
                    ));
                }
                return self.view_model();
            }
        };

        self.catalogs.error = None;
        let _ = self.refresh_catalogs_inner(&session).await;
        self.view_model()
    }

    async fn refresh_actions_inner(&mut self, session: &AppSession) {
        let ids: Vec<u64> = self.tracked_actions.keys().copied().collect();
        for id in ids {
            match session.api.get_action(id).await {
                Ok(action) => {
                    if let Some(view) = self.tracked_actions.get_mut(&id) {
                        view.status = action.status;
                        view.resource_id = action.resource_id;
                        view.resource_type = action.resource_type;
                        view.action_type = action.action_type;
                        view.completed_at = action.completed_at;
                    }
                }
                Err(error) => {
                    if self.create_error.is_none() && self.delete_error.is_none() {
                        self.errors.mutations = Some(UserFacingError::from_api(&error));
                    }
                }
            }
        }
    }

    /// Refreshes the Droplet list and then refreshes metrics for every Droplet.
    ///
    /// A list failure falls back to the existing cache and marks the view stale.
    /// Backup refresh is driven separately by the scheduler because it has a
    /// slower cadence.
    pub async fn refresh_dashboard(&mut self) -> DashboardViewModel {
        let session = match self.acquire_session().await {
            SessionAcquisition::Session(session) => session,
            SessionAcquisition::NoToken => {
                self.errors.dashboard = None;
                self.errors.metrics = None;
                self.errors.backups = None;
                self.list_stale = !self.droplets.is_empty();
                return self.view_model();
            }
            SessionAcquisition::Failed => return self.view_model(),
        };

        let now = self.clock.now();
        let mut loaded_cache = false;

        match session.api.list_droplets().await {
            Ok(mut droplets) => {
                for droplet in &mut droplets {
                    if let Some(existing) = self
                        .droplets
                        .iter()
                        .find(|current| current.id == droplet.id)
                    {
                        droplet.backup_status = existing.backup_status;
                        droplet.last_backup_at = existing.last_backup_at;
                        droplet.last_snapshot_at = existing.last_snapshot_at;
                    }
                }

                self.droplets = droplets;
                self.list_fetched_at = Some(now);
                self.last_success_at = Some(now);
                self.list_stale = false;
                self.errors.dashboard = None;
                self.ensure_engines();

                let list = self.droplets.clone();
                if let Err(error) = self
                    .with_storage(move |storage| storage.save_droplet_cache(&list, now))
                    .await
                {
                    self.errors.dashboard = Some(UserFacingError::from_storage(&error));
                }
            }
            Err(error) => {
                self.errors.dashboard = Some(UserFacingError::from_api(&error));
                self.list_stale = true;

                if self.droplets.is_empty() {
                    match self
                        .with_storage(|storage| storage.load_droplet_cache())
                        .await
                    {
                        Ok(Some(cache)) => {
                            self.droplets = cache.droplets;
                            self.list_fetched_at = Some(cache.fetched_at);
                            self.last_success_at = Some(cache.fetched_at);
                            self.ensure_engines();
                            loaded_cache = true;
                        }
                        Ok(None) => {}
                        Err(error) => {
                            self.errors.dashboard = Some(UserFacingError::from_storage(&error));
                        }
                    }
                }

                self.ensure_engines();
            }
        }

        if loaded_cache {
            self.load_cached_metrics_and_history().await;
        }

        self.refresh_metrics_inner(&session).await;
        self.refresh_actions_inner(&session).await;
        self.view_model()
    }

    /// Refreshes metrics only for the current Droplet list.
    pub async fn refresh_metrics(&mut self) -> DashboardViewModel {
        match self.acquire_session().await {
            SessionAcquisition::Session(session) => {
                self.refresh_metrics_inner(&session).await;
                self.refresh_actions_inner(&session).await;
            }
            SessionAcquisition::NoToken => {
                self.errors.metrics = None;
                self.errors.backups = None;
            }
            SessionAcquisition::Failed => {}
        }

        self.view_model()
    }

    /// Refreshes backups, snapshots and policies, then recomputes `BackupStatus`.
    pub async fn refresh_backups(&mut self) -> DashboardViewModel {
        let session = match self.acquire_session().await {
            SessionAcquisition::Session(session) => session,
            SessionAcquisition::NoToken | SessionAcquisition::Failed => return self.view_model(),
        };

        if self.droplets.is_empty() {
            self.errors.backups = None;
            return self.view_model();
        }

        let now = self.clock.now();
        let mut updated = self.droplets.clone();
        let mut first_error: Option<UserFacingError> = None;

        for summary in &mut updated {
            let backups = session.api.list_backups(summary.id).await;
            let snapshots = session.api.list_snapshots(summary.id).await;
            let policy = session.api.get_backup_policy(summary.id).await;

            if let Err(error) = &backups {
                first_error.get_or_insert_with(|| UserFacingError::from_api(error));
            }
            if let Err(error) = &snapshots {
                first_error.get_or_insert_with(|| UserFacingError::from_api(error));
            }
            if let Err(error) = &policy {
                first_error.get_or_insert_with(|| UserFacingError::from_api(error));
            }

            if let Ok(backups) = &backups {
                summary.last_backup_at = latest_backup_at(backups);
            }
            if let Ok(snapshots) = &snapshots {
                summary.last_snapshot_at = latest_snapshot_at(snapshots);
            }

            summary.backup_status = compute_backup_status(
                policy.as_ref().ok(),
                backups.as_ref().ok().map(Vec::as_slice),
                now,
                self.config.backup_grace,
            );
        }

        self.droplets = updated;
        self.errors.backups = first_error;

        if let Some(fetched_at) = self.list_fetched_at {
            let list = self.droplets.clone();
            if let Err(error) = self
                .with_storage(move |storage| storage.save_droplet_cache(&list, fetched_at))
                .await
            {
                self.errors.backups = Some(UserFacingError::from_storage(&error));
            }
        }

        self.view_model()
    }

    /// Validates a creation form draft, refreshes stale catalogs and prepares a quote.
    pub async fn prepare_create(&mut self, draft: CreateDropletDraft) -> DashboardViewModel {
        self.create_error = None;
        self.prepared_create = None;
        self.duplicate_name_warning = false;
        self.create_last_result = None;
        self.errors.mutations = None;

        let target = audit_name(&draft.name);
        let session = match self.acquire_session().await {
            SessionAcquisition::Session(session) => session,
            SessionAcquisition::NoToken | SessionAcquisition::Failed => {
                let error = UserFacingError::new(
                    ErrorCategory::Credentials,
                    "No hay una sesión autenticada para preparar la creación.",
                );
                self.create_error = Some(error.clone());
                self.errors.mutations = Some(error);
                self.record_audit(
                    AuditAction::CreateDroplet,
                    None,
                    target,
                    AuditOutcome::Rejected,
                    "session unavailable",
                )
                .await;
                return self.view_model();
            }
        };

        if self.catalogs_stale() || self.catalogs.error.is_some() {
            self.catalogs.error = None;
            if !self.refresh_catalogs_inner(&session).await {
                let error = self.catalogs.error.clone().unwrap_or_else(|| {
                    UserFacingError::new(
                        ErrorCategory::Validation,
                        "No se pudieron cargar los catálogos de creación.",
                    )
                });
                self.create_error = Some(error.clone());
                self.errors.mutations = Some(error);
                self.record_audit(
                    AuditAction::CreateDroplet,
                    None,
                    target,
                    AuditOutcome::Rejected,
                    "catalogs unavailable",
                )
                .await;
                return self.view_model();
            }
        }

        if !self.writes_enabled {
            let error = UserFacingError::new(
                ErrorCategory::Forbidden,
                "Las escrituras están deshabilitadas para esta sesión. Cambiá el token para volver a habilitarlas.",
            );
            self.create_error = Some(error.clone());
            self.errors.mutations = Some(error);
            self.record_audit(
                AuditAction::CreateDroplet,
                None,
                target,
                AuditOutcome::Rejected,
                "writes disabled",
            )
            .await;
            return self.view_model();
        }

        match build_quote(&draft, &self.catalogs, &self.droplets) {
            Ok((quote, duplicate)) => {
                self.prepared_create = Some(quote);
                self.duplicate_name_warning = duplicate;
            }
            Err(error) => {
                self.create_error = Some(error.clone());
                self.errors.mutations = Some(error);
                self.record_audit(
                    AuditAction::CreateDroplet,
                    None,
                    target,
                    AuditOutcome::Rejected,
                    "validation rejected",
                )
                .await;
            }
        }

        self.view_model()
    }

    /// Executes the prepared creation once, with no automatic POST retry.
    pub async fn execute_create(&mut self) -> DashboardViewModel {
        self.errors.mutations = None;

        if self.mutation.is_some() {
            let error = UserFacingError::new(
                ErrorCategory::Validation,
                "Ya hay una operación de Droplet en curso.",
            );
            self.create_error = Some(error.clone());
            self.errors.mutations = Some(error);
            self.record_audit(
                AuditAction::CreateDroplet,
                None,
                "intento-invalido".to_owned(),
                AuditOutcome::Rejected,
                "mutation already in progress",
            )
            .await;
            return self.view_model();
        }

        let Some(quote) = self.prepared_create.clone() else {
            let error = UserFacingError::new(
                ErrorCategory::Validation,
                "No hay una cotización preparada. Revisá el formulario antes de crear.",
            );
            self.create_error = Some(error.clone());
            self.errors.mutations = Some(error);
            self.record_audit(
                AuditAction::CreateDroplet,
                None,
                "intento-invalido".to_owned(),
                AuditOutcome::Rejected,
                "no prepared quote",
            )
            .await;
            return self.view_model();
        };
        let target = audit_name(quote.request.name.as_str());

        if !self.writes_enabled {
            let error = UserFacingError::new(
                ErrorCategory::Forbidden,
                "Las escrituras están deshabilitadas para esta sesión. Cambiá el token para volver a habilitarlas.",
            );
            self.create_error = Some(error.clone());
            self.errors.mutations = Some(error);
            self.record_audit(
                AuditAction::CreateDroplet,
                None,
                target,
                AuditOutcome::Rejected,
                "writes disabled",
            )
            .await;
            return self.view_model();
        }

        let session = match self.acquire_session().await {
            SessionAcquisition::Session(session) => session,
            SessionAcquisition::NoToken | SessionAcquisition::Failed => {
                let error = UserFacingError::new(
                    ErrorCategory::Credentials,
                    "No hay una sesión autenticada para crear el Droplet.",
                );
                self.create_error = Some(error.clone());
                self.errors.mutations = Some(error);
                self.record_audit(
                    AuditAction::CreateDroplet,
                    None,
                    target,
                    AuditOutcome::Rejected,
                    "session unavailable",
                )
                .await;
                return self.view_model();
            }
        };

        if self.catalogs_stale() || self.catalogs.error.is_some() {
            self.catalogs.error = None;
            if !self.refresh_catalogs_inner(&session).await {
                let error = self.catalogs.error.clone().unwrap_or_else(|| {
                    UserFacingError::new(
                        ErrorCategory::Validation,
                        "No se pudieron actualizar los catálogos de creación.",
                    )
                });
                self.create_error = Some(error.clone());
                self.errors.mutations = Some(error);
                self.record_audit(
                    AuditAction::CreateDroplet,
                    None,
                    target,
                    AuditOutcome::Rejected,
                    "catalogs unavailable",
                )
                .await;
                return self.view_model();
            }
        }

        if self.catalogs.oldest_fetched_at() != Some(quote.catalog_fetched_at) {
            self.prepared_create = None;
            self.duplicate_name_warning = false;
            let error = UserFacingError::new(
                ErrorCategory::Validation,
                "Los catálogos se actualizaron. Revisá la nueva cotización antes de crear.",
            );
            self.create_error = Some(error.clone());
            self.errors.mutations = Some(error);
            self.record_audit(
                AuditAction::CreateDroplet,
                None,
                target,
                AuditOutcome::Rejected,
                "catalogs refreshed; quote requires review",
            )
            .await;
            return self.view_model();
        }

        if let Err(error) = quote.validate() {
            let user_error = UserFacingError::from_domain(&error);
            self.prepared_create = None;
            self.create_error = Some(user_error.clone());
            self.errors.mutations = Some(user_error);
            self.record_audit(
                AuditAction::CreateDroplet,
                None,
                target,
                AuditOutcome::Rejected,
                "validation rejected",
            )
            .await;
            return self.view_model();
        }

        self.mutation = Some(MutationKind::Create);
        let requested_at = self.clock.now();
        let resolution = match session.api.create_droplet(&quote.request).await {
            Ok(CreateDropletOutcome {
                droplet,
                action_ids,
            }) => CreateResolution {
                outcome: AuditOutcome::Succeeded,
                message: format!("Droplet '{}' creado (ID {}).", droplet.name, droplet.id.0),
                error: None,
                droplet: Some(droplet),
                action_ids,
                clear_prepared: true,
                disable_writes: false,
                audit_detail: "created".to_owned(),
            },
            Err(error) => {
                self.resolve_create_error(&session, &quote, requested_at, error)
                    .await
            }
        };

        self.apply_create_resolution(&quote, resolution).await;
        self.view_model()
    }

    /// Audits a user-initiated creation cancellation and clears prepared state.
    pub async fn cancel_create(&mut self, name: String) -> DashboardViewModel {
        let target = audit_name(&name);
        let detail = if self.prepared_create.is_some() {
            "cancelled with prepared quote"
        } else {
            "cancelled by user"
        };
        let audited = self
            .record_audit(
                AuditAction::CreateDroplet,
                None,
                target,
                AuditOutcome::Cancelled,
                detail,
            )
            .await;
        if audited {
            self.errors.mutations = None;
        }
        self.prepared_create = None;
        self.duplicate_name_warning = false;
        self.create_error = None;
        self.create_last_result = None;
        self.view_model()
    }

    /// Builds a deletion preview from the current dashboard state.
    pub async fn prepare_delete(&mut self, droplet_id: DropletId) -> DashboardViewModel {
        self.delete_error = None;
        self.delete_last_result = None;
        self.errors.mutations = None;
        self.delete_preview = self
            .droplets
            .iter()
            .find(|droplet| droplet.id == droplet_id)
            .map(preview_from_summary);

        if self.delete_preview.is_none() {
            let error = UserFacingError::new(
                ErrorCategory::Validation,
                "El Droplet seleccionado ya no está en la lista actual.",
            );
            self.delete_error = Some(error.clone());
            self.errors.mutations = Some(error);
        }

        self.view_model()
    }

    /// Revalidates the deletion preview and sends DELETE by ID only.
    pub async fn execute_delete(&mut self, input: DeleteDropletInput) -> DashboardViewModel {
        self.errors.mutations = None;

        if self.mutation.is_some() {
            let error = UserFacingError::new(
                ErrorCategory::Validation,
                "Ya hay una operación de Droplet en curso.",
            );
            self.delete_error = Some(error.clone());
            self.errors.mutations = Some(error);
            return self.view_model();
        }

        let preview = input.preview.clone();
        let target = audit_name(&preview.name);

        if !self.writes_enabled {
            let error = UserFacingError::new(
                ErrorCategory::Forbidden,
                "Las escrituras están deshabilitadas para esta sesión. Cambiá el token para volver a habilitarlas.",
            );
            self.delete_error = Some(error.clone());
            self.errors.mutations = Some(error);
            self.record_audit(
                AuditAction::DeleteDroplet,
                Some(preview.id),
                target,
                AuditOutcome::Rejected,
                "writes disabled",
            )
            .await;
            return self.view_model();
        }

        let session = match self.acquire_session().await {
            SessionAcquisition::Session(session) => session,
            SessionAcquisition::NoToken | SessionAcquisition::Failed => {
                let error = UserFacingError::new(
                    ErrorCategory::Credentials,
                    "No hay una sesión autenticada para eliminar el Droplet.",
                );
                self.delete_error = Some(error.clone());
                self.errors.mutations = Some(error);
                self.record_audit(
                    AuditAction::DeleteDroplet,
                    Some(preview.id),
                    target,
                    AuditOutcome::Rejected,
                    "session unavailable",
                )
                .await;
                return self.view_model();
            }
        };

        let confirmation = DeleteDropletConfirmation {
            preview: preview.clone(),
            typed_name: input.typed_name,
            acknowledged_irreversible: input.acknowledged_irreversible,
            confirmed_at: self.clock.now(),
        };
        if let Err(error) = confirmation.validate() {
            let user_error = UserFacingError::from_domain(&error);
            self.delete_error = Some(user_error.clone());
            self.errors.mutations = Some(user_error);
            self.record_audit(
                AuditAction::DeleteDroplet,
                Some(preview.id),
                target,
                AuditOutcome::Rejected,
                "validation rejected",
            )
            .await;
            return self.view_model();
        }

        self.mutation = Some(MutationKind::Delete);
        let resolution = match session.api.get_droplet(preview.id).await {
            Ok(current) => {
                if !same_preview(&preview, &current) {
                    let updated = preview_from_summary(&current);
                    let error = UserFacingError::new(
                        ErrorCategory::Validation,
                        "El Droplet cambió desde la vista previa. Revisá los datos y confirmá de nuevo.",
                    );
                    DeleteResolution {
                        outcome: AuditOutcome::Rejected,
                        message: error.message.clone(),
                        error: Some(error),
                        preview: Some(updated),
                        clear_preview: false,
                        disable_writes: false,
                        refresh: false,
                        audit_detail: "preview changed before delete".to_owned(),
                    }
                } else {
                    match session.api.delete_droplet(&confirmation).await {
                        Ok(()) => DeleteResolution {
                            outcome: AuditOutcome::Succeeded,
                            message: format!("Droplet '{}' eliminado.", preview.name),
                            error: None,
                            preview: None,
                            clear_preview: true,
                            disable_writes: false,
                            refresh: true,
                            audit_detail: "deleted".to_owned(),
                        },
                        Err(error) => self.resolve_delete_error(&session, &preview, error).await,
                    }
                }
            }
            Err(error) if matches!(error.kind, ApiErrorKind::NotFound) => DeleteResolution {
                outcome: AuditOutcome::Failed,
                message: "El Droplet ya no existe en DigitalOcean.".to_owned(),
                error: Some(UserFacingError::from_api(&error)),
                preview: None,
                clear_preview: true,
                disable_writes: false,
                refresh: true,
                audit_detail: format!("not found before delete ({})", api_audit_detail(&error)),
            },
            Err(error) => DeleteResolution {
                outcome: AuditOutcome::Failed,
                message: "No se pudo releer el Droplet antes de eliminarlo.".to_owned(),
                error: Some(UserFacingError::from_api(&error)),
                preview: Some(preview.clone()),
                clear_preview: false,
                disable_writes: matches!(error.kind, ApiErrorKind::Forbidden),
                refresh: false,
                audit_detail: api_audit_detail(&error),
            },
        };

        self.apply_delete_resolution(&preview, resolution).await;
        self.view_model()
    }

    /// Audits cancellation of the deletion modal.
    pub async fn cancel_delete(
        &mut self,
        preview: Option<DropletDeletionPreview>,
    ) -> DashboardViewModel {
        let target = preview.or_else(|| self.delete_preview.clone());
        if let Some(preview) = &target {
            let audited = self
                .record_audit(
                    AuditAction::DeleteDroplet,
                    Some(preview.id),
                    audit_name(&preview.name),
                    AuditOutcome::Cancelled,
                    "cancelled by user",
                )
                .await;
            if audited {
                self.errors.mutations = None;
            }
        }
        self.delete_preview = None;
        self.delete_error = None;
        self.delete_last_result = None;
        self.view_model()
    }

    async fn resolve_create_error(
        &self,
        session: &AppSession,
        quote: &CreateDropletQuote,
        requested_at: OffsetDateTime,
        error: ApiError,
    ) -> CreateResolution {
        let detail = api_audit_detail(&error);
        if is_ambiguous(&error) {
            return match session
                .api
                .reconcile_creation(&quote.request.name, requested_at)
                .await
            {
                Ok(CreationReconciliation::Created(droplet)) => CreateResolution {
                    outcome: AuditOutcome::Succeeded,
                    message: format!(
                        "Droplet '{}' creado (ID {}); reconciliado tras una respuesta ambigua.",
                        droplet.name, droplet.id.0
                    ),
                    error: None,
                    droplet: Some(droplet),
                    action_ids: Vec::new(),
                    clear_prepared: true,
                    disable_writes: false,
                    audit_detail: format!("reconciled after ambiguous POST ({detail})"),
                },
                Ok(CreationReconciliation::NotCreated) => {
                    let user_error = UserFacingError::new(
                        ErrorCategory::Network,
                        "La creación no se completó tras una respuesta ambigua. No se reenvío el POST.",
                    );
                    CreateResolution {
                        outcome: AuditOutcome::Failed,
                        message: user_error.message.clone(),
                        error: Some(user_error),
                        droplet: None,
                        action_ids: Vec::new(),
                        clear_prepared: false,
                        disable_writes: false,
                        audit_detail: format!(
                            "ambiguous POST reconciled as not created ({detail})"
                        ),
                    }
                }
                Ok(CreationReconciliation::Ambiguous(found)) => {
                    let user_error = UserFacingError::new(
                        ErrorCategory::Validation,
                        format!(
                            "Hay {} Droplets con ese nombre creados desde la solicitud; revisá manualmente.",
                            found.len()
                        ),
                    );
                    CreateResolution {
                        outcome: AuditOutcome::Failed,
                        message: user_error.message.clone(),
                        error: Some(user_error),
                        droplet: None,
                        action_ids: Vec::new(),
                        clear_prepared: false,
                        disable_writes: false,
                        audit_detail: format!(
                            "ambiguous POST reconciliation found multiple matches ({detail})"
                        ),
                    }
                }
                Err(reconcile_error) => {
                    let user_error = UserFacingError::new(
                        ErrorCategory::Unknown,
                        format!(
                            "No se pudo reconciliar la creación: {}",
                            reconcile_error.message
                        ),
                    );
                    CreateResolution {
                        outcome: AuditOutcome::Failed,
                        message: user_error.message.clone(),
                        error: Some(user_error),
                        droplet: None,
                        action_ids: Vec::new(),
                        clear_prepared: false,
                        disable_writes: matches!(reconcile_error.kind, ApiErrorKind::Forbidden),
                        audit_detail: format!(
                            "ambiguous POST; reconciliation failed ({})",
                            api_audit_detail(&reconcile_error)
                        ),
                    }
                }
            };
        }

        let outcome = if matches!(error.kind, ApiErrorKind::Validation) {
            AuditOutcome::Rejected
        } else {
            AuditOutcome::Failed
        };
        let disable_writes = matches!(error.kind, ApiErrorKind::Forbidden);
        let clear_prepared = matches!(error.kind, ApiErrorKind::Validation);
        let user_error = UserFacingError::from_api(&error);
        CreateResolution {
            outcome,
            message: format!("No se pudo crear el Droplet: {}", user_error.message),
            error: Some(user_error),
            droplet: None,
            action_ids: Vec::new(),
            clear_prepared,
            disable_writes,
            audit_detail: detail,
        }
    }

    async fn resolve_delete_error(
        &self,
        session: &AppSession,
        preview: &DropletDeletionPreview,
        error: ApiError,
    ) -> DeleteResolution {
        let detail = api_audit_detail(&error);
        if is_ambiguous(&error) {
            return match session.api.reconcile_deletion(preview.id).await {
                Ok(DeletionReconciliation::Deleted) => DeleteResolution {
                    outcome: AuditOutcome::Succeeded,
                    message: format!(
                        "Droplet '{}' eliminado; reconciliado tras una respuesta ambigua.",
                        preview.name
                    ),
                    error: None,
                    preview: None,
                    clear_preview: true,
                    disable_writes: false,
                    refresh: true,
                    audit_detail: format!("reconciled after ambiguous DELETE ({detail})"),
                },
                Ok(DeletionReconciliation::StillExists(current)) => {
                    let user_error = UserFacingError::new(
                        ErrorCategory::Network,
                        "El Droplet sigue existiendo tras una respuesta ambigua. No se reenvío el DELETE.",
                    );
                    DeleteResolution {
                        outcome: AuditOutcome::Failed,
                        message: user_error.message.clone(),
                        error: Some(user_error),
                        preview: Some(preview_from_summary(&current)),
                        clear_preview: false,
                        disable_writes: false,
                        refresh: true,
                        audit_detail: format!("ambiguous DELETE; droplet still exists ({detail})"),
                    }
                }
                Err(reconcile_error) => {
                    let user_error = UserFacingError::new(
                        ErrorCategory::Unknown,
                        format!(
                            "No se pudo reconciliar la eliminación: {}",
                            reconcile_error.message
                        ),
                    );
                    DeleteResolution {
                        outcome: AuditOutcome::Failed,
                        message: user_error.message.clone(),
                        error: Some(user_error),
                        preview: Some(preview.clone()),
                        clear_preview: false,
                        disable_writes: matches!(reconcile_error.kind, ApiErrorKind::Forbidden),
                        refresh: false,
                        audit_detail: format!(
                            "ambiguous DELETE; reconciliation failed ({})",
                            api_audit_detail(&reconcile_error)
                        ),
                    }
                }
            };
        }

        let outcome = if matches!(error.kind, ApiErrorKind::Validation) {
            AuditOutcome::Rejected
        } else {
            AuditOutcome::Failed
        };
        let user_error = UserFacingError::from_api(&error);
        DeleteResolution {
            outcome,
            message: format!("No se pudo eliminar el Droplet: {}", user_error.message),
            error: Some(user_error),
            preview: Some(preview.clone()),
            clear_preview: matches!(error.kind, ApiErrorKind::Validation),
            disable_writes: matches!(error.kind, ApiErrorKind::Forbidden),
            refresh: matches!(error.kind, ApiErrorKind::NotFound),
            audit_detail: detail,
        }
    }

    async fn apply_create_resolution(
        &mut self,
        quote: &CreateDropletQuote,
        resolution: CreateResolution,
    ) {
        let target = audit_name(quote.request.name.as_str());
        let droplet_id = resolution.droplet.as_ref().map(|droplet| droplet.id);
        let audited = self
            .record_audit(
                AuditAction::CreateDroplet,
                droplet_id,
                target,
                resolution.outcome,
                &resolution.audit_detail,
            )
            .await;

        if resolution.outcome == AuditOutcome::Succeeded {
            self.create_last_result = Some(MutationResultView {
                action: AuditAction::CreateDroplet,
                outcome: resolution.outcome,
                message: resolution.message,
            });
            self.create_error = None;
            self.prepared_create = None;
            self.duplicate_name_warning = false;
            if audited {
                self.errors.mutations = None;
            }
            if let Some(droplet) = &resolution.droplet {
                self.track_actions(&resolution.action_ids, droplet.id);
            }
        } else {
            self.create_last_result = Some(MutationResultView {
                action: AuditAction::CreateDroplet,
                outcome: resolution.outcome,
                message: resolution.message,
            });
            self.create_error = resolution.error.clone();
            if audited {
                self.errors.mutations = resolution.error;
            }
            if resolution.clear_prepared {
                self.prepared_create = None;
                self.duplicate_name_warning = false;
            }
        }

        if resolution.disable_writes {
            self.write_scope_blocked = true;
            self.writes_enabled = false;
        }
        self.mutation = None;

        if resolution.outcome == AuditOutcome::Succeeded {
            let _ = self.refresh_dashboard().await;
        }
    }

    async fn apply_delete_resolution(
        &mut self,
        preview: &DropletDeletionPreview,
        resolution: DeleteResolution,
    ) {
        let target = audit_name(&preview.name);
        let audited = self
            .record_audit(
                AuditAction::DeleteDroplet,
                Some(preview.id),
                target,
                resolution.outcome,
                &resolution.audit_detail,
            )
            .await;
        self.delete_last_result = Some(MutationResultView {
            action: AuditAction::DeleteDroplet,
            outcome: resolution.outcome,
            message: resolution.message,
        });

        if resolution.outcome == AuditOutcome::Succeeded {
            self.delete_error = None;
            self.delete_preview = None;
            if audited {
                self.errors.mutations = None;
            }
        } else {
            self.delete_error = resolution.error.clone();
            if audited {
                self.errors.mutations = resolution.error;
            }
            if let Some(preview) = resolution.preview {
                self.delete_preview = Some(preview);
            }
            if resolution.clear_preview {
                self.delete_preview = None;
            }
        }

        if resolution.disable_writes {
            self.write_scope_blocked = true;
            self.writes_enabled = false;
        }
        self.mutation = None;

        if resolution.refresh {
            let _ = self.refresh_dashboard().await;
        }
    }

    fn track_actions(&mut self, action_ids: &[u64], droplet_id: DropletId) {
        for action_id in action_ids {
            self.tracked_actions
                .entry(*action_id)
                .or_insert(ActionView {
                    id: *action_id,
                    status: ActionStatus::InProgress,
                    resource_id: Some(droplet_id.0),
                    resource_type: Some("droplet".to_owned()),
                    action_type: Some("create".to_owned()),
                    completed_at: None,
                });
        }
    }

    async fn record_audit(
        &mut self,
        action: AuditAction,
        droplet_id: Option<DropletId>,
        droplet_name: String,
        outcome: AuditOutcome,
        detail: &str,
    ) -> bool {
        let entry = AuditEntry {
            occurred_at: self.clock.now(),
            action,
            droplet_id,
            droplet_name: Some(droplet_name),
            outcome,
            detail: Some(detail.to_owned()),
        };
        match self
            .with_storage(move |storage| storage.append_audit(&entry))
            .await
        {
            Ok(()) => true,
            Err(error) => {
                if self.errors.mutations.is_none() {
                    self.errors.mutations = Some(UserFacingError::from_storage(&error));
                }
                false
            }
        }
    }

    /// Validates and stores a token, then invalidates the authenticated session.
    pub async fn save_token(&mut self, token: String) -> DashboardViewModel {
        let token = match DigitalOceanToken::new(token) {
            Ok(token) => token,
            Err(error) => {
                self.errors.credentials = Some(UserFacingError::from_credential(&error));
                return self.view_model();
            }
        };

        let secret_store = Arc::clone(&self.secret_store);
        let result =
            match tokio::task::spawn_blocking(move || secret_store.store_token(&token)).await {
                Ok(result) => result,
                Err(error) => Err(CredentialError::Backend {
                    message: format!("credential worker failed: {error}"),
                }),
            };

        match result {
            Ok(()) => {
                self.token_configured = true;
                self.writes_enabled = true;
                self.write_scope_blocked = false;
                self.errors.credentials = None;
                self.errors.mutations = None;
                self.prepared_create = None;
                self.duplicate_name_warning = false;
                self.create_error = None;
                self.create_last_result = None;
                self.delete_preview = None;
                self.delete_error = None;
                self.delete_last_result = None;
                self.tracked_actions.clear();
                self.session.invalidate();
            }
            Err(error) => {
                self.errors.credentials = Some(UserFacingError::from_credential(&error));
            }
        }

        self.view_model()
    }

    /// Removes the stored token and invalidates the authenticated session.
    pub async fn clear_token(&mut self) -> DashboardViewModel {
        let secret_store = Arc::clone(&self.secret_store);
        let result = match tokio::task::spawn_blocking(move || secret_store.delete_token()).await {
            Ok(result) => result,
            Err(error) => Err(CredentialError::Backend {
                message: format!("credential worker failed: {error}"),
            }),
        };

        match result {
            Ok(()) => {
                self.token_configured = false;
                self.writes_enabled = false;
                self.write_scope_blocked = false;
                self.errors.credentials = None;
                self.errors.dashboard = None;
                self.errors.metrics = None;
                self.errors.backups = None;
                self.errors.mutations = None;
                self.prepared_create = None;
                self.duplicate_name_warning = false;
                self.create_error = None;
                self.create_last_result = None;
                self.delete_preview = None;
                self.delete_error = None;
                self.delete_last_result = None;
                self.tracked_actions.clear();
                self.list_stale = !self.droplets.is_empty();
                self.session.invalidate();
            }
            Err(error) => {
                self.errors.credentials = Some(UserFacingError::from_credential(&error));
            }
        }

        self.view_model()
    }

    /// Validates, persists and applies settings, rebuilding alert engines.
    pub async fn update_settings(&mut self, config: AppConfig) -> DashboardViewModel {
        if let Err(error) = config.validate() {
            self.errors.settings = Some(UserFacingError::from_domain(&error));
            return self.view_model();
        }

        let config_for_storage = config.clone();
        match self
            .with_storage(move |storage| storage.save_config(&config_for_storage))
            .await
        {
            Ok(()) => {
                self.config = config;
                self.errors.settings = None;
                self.reload_alerts().await;
            }
            Err(error) => {
                self.errors.settings = Some(UserFacingError::from_storage(&error));
            }
        }

        self.view_model()
    }

    /// Builds the current view model without performing I/O.
    pub fn view_model(&self) -> DashboardViewModel {
        let now = self.clock.now();
        let fallback_at = self.list_fetched_at.unwrap_or(now);
        let droplets = self
            .droplets
            .iter()
            .map(|summary| {
                let metrics = self
                    .metrics
                    .get(&summary.id)
                    .cloned()
                    .unwrap_or_else(|| unavailable_snapshot(fallback_at));
                let alerts = self
                    .alerts
                    .get(&summary.id)
                    .map(AlertEngines::states)
                    .unwrap_or_else(|| AlertEngines::new(&self.config).states());
                DropletView::new(summary.clone(), metrics, alerts)
            })
            .collect();

        let total_monthly_cost_usd =
            total_monthly_cost_usd(&self.droplets).unwrap_or(Decimal::ZERO);

        let mut actions = self.tracked_actions.values().cloned().collect::<Vec<_>>();
        actions.sort_by_key(|action| action.id);

        DashboardViewModel {
            droplets,
            total_monthly_cost_usd,
            overall_staleness: self.overall_staleness(now),
            last_success_at: self.last_success_at,
            last_error: self.errors.primary(),
            token_configured: self.token_configured,
            writes_enabled: self.writes_enabled,
            config: self.config.clone(),
            catalogs: self.catalogs.view(now, CATALOG_REFRESH_INTERVAL),
            create: CreateViewModel {
                prepared: self.prepared_create.clone(),
                duplicate_name_warning: self.duplicate_name_warning,
                error: self.create_error.clone(),
                in_progress: self.mutation == Some(MutationKind::Create),
                last_result: self.create_last_result.clone(),
            },
            delete: DeleteViewModel {
                preview: self.delete_preview.clone(),
                error: self.delete_error.clone(),
                in_progress: self.mutation == Some(MutationKind::Delete),
                last_result: self.delete_last_result.clone(),
            },
            actions,
        }
    }

    async fn acquire_session(&mut self) -> SessionAcquisition {
        match self.load_session().await {
            Ok(Some(session)) => {
                self.token_configured = true;
                self.writes_enabled = !self.write_scope_blocked;
                self.errors.credentials = None;
                SessionAcquisition::Session(session)
            }
            Ok(None) => {
                self.token_configured = false;
                self.writes_enabled = false;
                SessionAcquisition::NoToken
            }
            Err(error) => {
                let user_error = UserFacingError::from_session(&error);
                match error {
                    SessionError::Api(_) => {
                        self.token_configured = true;
                        self.writes_enabled = !self.write_scope_blocked;
                        self.errors.dashboard = Some(user_error);
                    }
                    SessionError::Credentials(_) | SessionError::Backend { .. } => {
                        self.token_configured = false;
                        self.writes_enabled = false;
                        self.errors.credentials = Some(user_error);
                    }
                }
                SessionAcquisition::Failed
            }
        }
    }

    async fn load_session(&self) -> Result<Option<AppSession>, SessionError> {
        let session = Arc::clone(&self.session);
        tokio::task::spawn_blocking(move || session.current())
            .await
            .map_err(|error| SessionError::Backend {
                message: format!("session worker failed: {error}"),
            })?
    }

    async fn load_token_status(&self) -> Result<bool, UserFacingError> {
        let secret_store = Arc::clone(&self.secret_store);
        let result = tokio::task::spawn_blocking(move || secret_store.load_token())
            .await
            .map_err(|error| {
                UserFacingError::new(
                    ErrorCategory::Credentials,
                    format!("credential worker failed: {error}"),
                )
            })?;

        result
            .map(|token| token.is_some())
            .map_err(|error| UserFacingError::from_credential(&error))
    }

    async fn refresh_metrics_inner(&mut self, session: &AppSession) {
        let droplet_ids: Vec<DropletId> = self.droplets.iter().map(|droplet| droplet.id).collect();
        let mut first_error: Option<UserFacingError> = None;

        for id in droplet_ids {
            let MetricsFetch {
                snapshot,
                api_error,
                storage_error,
            } = session.metrics.fetch_metrics(id).await;

            self.metrics.insert(id, snapshot.clone());
            if let Some(engines) = self.alerts.get_mut(&id) {
                engines.evaluate(&snapshot);
            }

            if let Some(error) = api_error {
                first_error.get_or_insert_with(|| UserFacingError::from_api(&error));
            }
            if let Some(error) = storage_error {
                first_error.get_or_insert_with(|| UserFacingError::from_storage(&error));
            }
        }

        self.errors.metrics = first_error;
    }

    async fn load_cached_metrics_and_history(&mut self) {
        self.errors.metrics = None;
        let droplet_ids: Vec<DropletId> = self.droplets.iter().map(|droplet| droplet.id).collect();

        for id in droplet_ids {
            match self
                .with_storage(move |storage| storage.load_metrics_for_fallback(id))
                .await
            {
                Ok(Some(snapshot)) => {
                    self.metrics.insert(id, snapshot);
                }
                Ok(None) => {}
                Err(error) => {
                    self.errors.metrics = Some(UserFacingError::from_storage(&error));
                }
            }

            match self
                .with_storage(move |storage| {
                    storage.load_metrics_history(id, METRICS_HISTORY_LIMIT)
                })
                .await
            {
                Ok(history) => {
                    if let Some(engines) = self.alerts.get_mut(&id) {
                        engines.evaluate_history(&history);
                    }
                }
                Err(error) => {
                    self.errors.metrics = Some(UserFacingError::from_storage(&error));
                }
            }
        }
    }

    async fn reload_alerts(&mut self) {
        self.errors.metrics = None;
        self.alerts.clear();
        let config = self.config.clone();
        let droplet_ids: Vec<DropletId> = self.droplets.iter().map(|droplet| droplet.id).collect();

        for id in &droplet_ids {
            self.alerts.insert(*id, AlertEngines::new(&config));
        }

        for id in droplet_ids {
            match self
                .with_storage(move |storage| {
                    storage.load_metrics_history(id, METRICS_HISTORY_LIMIT)
                })
                .await
            {
                Ok(history) => {
                    if let Some(engines) = self.alerts.get_mut(&id) {
                        engines.evaluate_history(&history);
                        if history.is_empty()
                            && let Some(metrics) = self.metrics.get(&id)
                        {
                            engines.evaluate(metrics);
                        }
                    }
                }
                Err(error) => {
                    self.errors.metrics = Some(UserFacingError::from_storage(&error));
                }
            }
        }
    }

    fn ensure_engines(&mut self) {
        let ids: Vec<DropletId> = self.droplets.iter().map(|droplet| droplet.id).collect();
        let config = self.config.clone();

        self.alerts.retain(|id, _| ids.contains(id));
        self.metrics.retain(|id, _| ids.contains(id));

        for id in ids {
            self.alerts
                .entry(id)
                .or_insert_with(|| AlertEngines::new(&config));
        }
    }

    fn overall_staleness(&self, now: OffsetDateTime) -> Staleness {
        if self.list_fetched_at.is_none() && self.droplets.is_empty() {
            return Staleness::Unavailable;
        }

        let stale_after = stale_after_for(self.config.poll_interval);
        let aged = self
            .last_success_at
            .map(|last| now - last > stale_after)
            .unwrap_or(true);
        let metrics_stale = self.droplets.iter().any(|droplet| {
            self.metrics
                .get(&droplet.id)
                .map(|metrics| metrics.staleness != Staleness::Fresh)
                .unwrap_or(true)
        });

        if self.list_stale || self.errors.any() || aged || metrics_stale {
            Staleness::Stale
        } else {
            Staleness::Fresh
        }
    }

    async fn with_storage<F, T>(&self, operation: F) -> Result<T, StorageError>
    where
        F: FnOnce(&mut S) -> Result<T, StorageError> + Send + 'static,
        T: Send + 'static,
    {
        let storage = Arc::clone(&self.storage);
        tokio::task::spawn_blocking(move || {
            let mut storage = storage.lock().map_err(|_| StorageError::Backend {
                message: "storage lock poisoned".to_owned(),
            })?;
            operation(&mut storage)
        })
        .await
        .map_err(|error| StorageError::Backend {
            message: format!("storage worker failed: {error}"),
        })?
    }
}

fn audit_name(raw: &str) -> String {
    if DropletName::new(raw).is_ok() {
        raw.to_owned()
    } else {
        "intento-invalido".to_owned()
    }
}

fn preview_from_summary(summary: &DropletSummary) -> DropletDeletionPreview {
    DropletDeletionPreview {
        id: summary.id,
        name: summary.name.clone(),
        ip_v4: summary.ip_v4,
        region: summary.region.clone(),
        size_slug: summary.size_slug.clone(),
        monthly_cost_usd: summary.monthly_cost_usd,
    }
}

fn same_preview(preview: &DropletDeletionPreview, current: &DropletSummary) -> bool {
    preview.id == current.id
        && preview.name == current.name
        && preview.ip_v4 == current.ip_v4
        && preview.region == current.region
        && preview.size_slug == current.size_slug
}

fn api_audit_detail(error: &ApiError) -> String {
    format!("api: {} during {}", error.kind, error.operation)
}

fn is_ambiguous(error: &ApiError) -> bool {
    matches!(
        error.kind,
        ApiErrorKind::Network | ApiErrorKind::Timeout | ApiErrorKind::Upstream { .. }
    )
}

fn unavailable_snapshot(fetched_at: OffsetDateTime) -> DropletMetricsSnapshot {
    DropletMetricsSnapshot {
        cpu_percent: None,
        memory_percent: None,
        disk_percent: None,
        load_avg: None,
        fetched_at,
        staleness: Staleness::Unavailable,
    }
}
