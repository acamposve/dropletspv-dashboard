use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use dropletspv_alerting::{AlertEngine, MetricObservation};
use dropletspv_domain::{
    AlertState, AppConfig, Clock, CredentialError, DigitalOceanToken, DropletId,
    DropletMetricsSnapshot, DropletSummary, MetricsFetch, SecretStore, Staleness, Storage,
    StorageError, total_monthly_cost_usd,
};
use rust_decimal::Decimal;
use time::OffsetDateTime;

use crate::backup::{compute_backup_status, latest_backup_at, latest_snapshot_at};
use crate::error::{ErrorCategory, SessionError, UserFacingError};
use crate::session::{AppSession, SessionProvider};
use crate::timing::stale_after_for;
use crate::view_model::{DashboardViewModel, DropletView};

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
}

impl ErrorState {
    fn primary(&self) -> Option<UserFacingError> {
        self.credentials
            .clone()
            .or_else(|| self.settings.clone())
            .or_else(|| self.dashboard.clone())
            .or_else(|| self.metrics.clone())
            .or_else(|| self.backups.clone())
    }

    fn any(&self) -> bool {
        self.credentials.is_some()
            || self.settings.is_some()
            || self.dashboard.is_some()
            || self.metrics.is_some()
            || self.backups.is_some()
    }
}

enum SessionAcquisition {
    Session(AppSession),
    NoToken,
    Failed,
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
    last_success_at: Option<OffsetDateTime>,
    errors: ErrorState,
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
            last_success_at: None,
            errors: ErrorState::default(),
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

        match self.load_token_status().await {
            Ok(configured) => {
                self.token_configured = configured;
                self.writes_enabled = configured;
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
        self.view_model()
    }

    /// Refreshes metrics only for the current Droplet list.
    pub async fn refresh_metrics(&mut self) -> DashboardViewModel {
        match self.acquire_session().await {
            SessionAcquisition::Session(session) => {
                self.refresh_metrics_inner(&session).await;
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
                self.errors.credentials = None;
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
                self.errors.credentials = None;
                self.errors.dashboard = None;
                self.errors.metrics = None;
                self.errors.backups = None;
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

        DashboardViewModel {
            droplets,
            total_monthly_cost_usd,
            overall_staleness: self.overall_staleness(now),
            last_success_at: self.last_success_at,
            last_error: self.errors.primary(),
            token_configured: self.token_configured,
            writes_enabled: self.writes_enabled,
            config: self.config.clone(),
        }
    }

    async fn acquire_session(&mut self) -> SessionAcquisition {
        match self.load_session().await {
            Ok(Some(session)) => {
                self.token_configured = true;
                self.writes_enabled = true;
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
                        self.writes_enabled = true;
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
