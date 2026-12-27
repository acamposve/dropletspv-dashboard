#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;

use async_trait::async_trait;
use dropletspv_domain::*;
use time::Duration as TimeDuration;
use time::OffsetDateTime;

use dropletspv_app::{AppService, AppSession, DashboardViewModel, SessionError, SessionProvider};

pub fn api_error(kind: ApiErrorKind, operation: &str) -> ApiError {
    ApiError {
        kind,
        operation: operation.to_owned(),
        request_id: Some("req-test".to_owned()),
        message: "test API error".to_owned(),
    }
}

pub fn summary(id: u64, name: &str, cost_cents: i64) -> DropletSummary {
    DropletSummary {
        id: DropletId(id),
        name: name.to_owned(),
        status: DropletStatus::Active,
        region: "nyc3".to_owned(),
        size_slug: "s-1vcpu-1gb".to_owned(),
        vcpus: 1,
        memory_mb: 1024,
        disk_gb: 25,
        ip_v4: Some(std::net::Ipv4Addr::new(203, 0, 113, 10)),
        tags: vec!["web".to_owned()],
        monthly_cost_usd: rust_decimal::Decimal::new(cost_cents, 2),
        backup_status: BackupStatus::Unknown,
        last_backup_at: None,
        last_snapshot_at: None,
    }
}

pub fn fresh_snapshot(
    fetched_at: OffsetDateTime,
    cpu: f64,
    memory: f64,
    disk: f64,
) -> DropletMetricsSnapshot {
    DropletMetricsSnapshot {
        cpu_percent: Some(cpu),
        memory_percent: Some(memory),
        disk_percent: Some(disk),
        load_avg: Some(LoadAverage {
            one: 0.5,
            five: 0.4,
            fifteen: 0.3,
        }),
        fetched_at,
        staleness: Staleness::Fresh,
    }
}

pub fn unavailable_snapshot(fetched_at: OffsetDateTime) -> DropletMetricsSnapshot {
    DropletMetricsSnapshot {
        cpu_percent: None,
        memory_percent: None,
        disk_percent: None,
        load_avg: None,
        fetched_at,
        staleness: Staleness::Unavailable,
    }
}

pub fn backup_at(id: u64, created_at: OffsetDateTime) -> Backup {
    Backup {
        id,
        name: Some(format!("backup-{id}")),
        created_at,
    }
}

pub fn snapshot_at(id: u64, created_at: OffsetDateTime) -> Snapshot {
    Snapshot {
        id,
        name: format!("snapshot-{id}"),
        created_at,
    }
}

pub fn enabled_policy(window_end: OffsetDateTime) -> BackupPolicy {
    BackupPolicy {
        backup_enabled: true,
        plan: Some("weekly".to_owned()),
        next_backup_window: Some(BackupWindow {
            start: window_end - TimeDuration::hours(1),
            end: window_end,
        }),
    }
}

pub fn disabled_policy() -> BackupPolicy {
    BackupPolicy {
        backup_enabled: false,
        plan: None,
        next_backup_window: None,
    }
}

#[derive(Default)]
pub struct FakeStorage {
    pub config: Option<AppConfig>,
    pub cache: Option<CachedDropletList>,
    pub metrics: HashMap<DropletId, Vec<DropletMetricsSnapshot>>,
    pub audit: Vec<AuditEntry>,
    pub catalogs: HashMap<CatalogKind, CachedCatalog>,
}

impl Storage for FakeStorage {
    fn load_droplet_cache(&self) -> Result<Option<CachedDropletList>, StorageError> {
        Ok(self.cache.clone())
    }

    fn save_droplet_cache(
        &mut self,
        droplets: &[DropletSummary],
        fetched_at: OffsetDateTime,
    ) -> Result<(), StorageError> {
        self.cache = Some(CachedDropletList {
            droplets: droplets.to_vec(),
            fetched_at,
        });
        Ok(())
    }

    fn save_metrics_snapshot(
        &mut self,
        droplet_id: DropletId,
        snapshot: &DropletMetricsSnapshot,
    ) -> Result<(), StorageError> {
        if snapshot.staleness != Staleness::Fresh {
            return Err(StorageError::InvalidData {
                message: "only fresh snapshots are persisted".to_owned(),
            });
        }
        self.metrics
            .entry(droplet_id)
            .or_default()
            .push(snapshot.clone());
        Ok(())
    }

    fn load_latest_metrics(
        &self,
        droplet_id: DropletId,
    ) -> Result<Option<DropletMetricsSnapshot>, StorageError> {
        Ok(self
            .metrics
            .get(&droplet_id)
            .and_then(|samples| samples.last().cloned()))
    }

    fn load_metrics_for_fallback(
        &self,
        droplet_id: DropletId,
    ) -> Result<Option<DropletMetricsSnapshot>, StorageError> {
        let mut latest = self.load_latest_metrics(droplet_id)?;
        if let Some(snapshot) = &mut latest {
            snapshot.staleness = Staleness::Stale;
        }
        Ok(latest)
    }

    fn load_metrics_history(
        &self,
        droplet_id: DropletId,
        limit: usize,
    ) -> Result<Vec<DropletMetricsSnapshot>, StorageError> {
        Ok(self
            .metrics
            .get(&droplet_id)
            .map(|samples| samples.iter().take(limit).cloned().collect())
            .unwrap_or_default())
    }

    fn delete_droplet(&mut self, droplet_id: DropletId) -> Result<(), StorageError> {
        if let Some(cache) = &mut self.cache {
            cache.droplets.retain(|droplet| droplet.id != droplet_id);
        }
        self.metrics.remove(&droplet_id);
        Ok(())
    }

    fn load_config(&self) -> Result<Option<AppConfig>, StorageError> {
        Ok(self.config.clone())
    }

    fn save_config(&mut self, config: &AppConfig) -> Result<(), StorageError> {
        self.config = Some(config.clone());
        Ok(())
    }

    fn append_audit(&mut self, entry: &AuditEntry) -> Result<(), StorageError> {
        entry
            .validate()
            .map_err(|error| StorageError::InvalidData {
                message: error.to_string(),
            })?;
        self.audit.push(entry.clone());
        Ok(())
    }

    fn load_audit(&self, limit: usize) -> Result<Vec<AuditEntry>, StorageError> {
        let mut entries = self
            .audit
            .iter()
            .rev()
            .take(limit)
            .cloned()
            .collect::<Vec<_>>();
        entries.truncate(limit);
        Ok(entries)
    }

    fn load_catalog_cache(&self, kind: CatalogKind) -> Result<Option<CachedCatalog>, StorageError> {
        Ok(self.catalogs.get(&kind).cloned())
    }

    fn save_catalog_cache(&mut self, catalog: &CachedCatalog) -> Result<(), StorageError> {
        self.catalogs.insert(catalog.kind, catalog.clone());
        Ok(())
    }
}

pub struct FakeApi {
    pub droplets: Mutex<Result<Vec<DropletSummary>, ApiError>>,
    pub backups: Mutex<HashMap<DropletId, Vec<Backup>>>,
    pub snapshots: Mutex<HashMap<DropletId, Vec<Snapshot>>>,
    pub policies: Mutex<HashMap<DropletId, BackupPolicy>>,
    pub list_delay: Mutex<Option<StdDuration>>,
    pub list_calls: AtomicUsize,
    pub active_list_calls: AtomicUsize,
    pub max_concurrent_list_calls: AtomicUsize,
    pub policy_calls: AtomicUsize,
    pub sizes: Mutex<Result<Vec<Size>, ApiError>>,
    pub regions: Mutex<Result<Vec<Region>, ApiError>>,
    pub images: Mutex<Result<Vec<Image>, ApiError>>,
    pub ssh_keys: Mutex<Result<Vec<SshKey>, ApiError>>,
    pub create_result: Mutex<Option<Result<CreateDropletOutcome, ApiError>>>,
    pub delete_result: Mutex<Option<Result<(), ApiError>>>,
    pub get_droplet_result: Mutex<Option<Result<DropletSummary, ApiError>>>,
    pub reconcile_creation_result: Mutex<Option<Result<CreationReconciliation, ApiError>>>,
    pub reconcile_deletion_result: Mutex<Option<Result<DeletionReconciliation, ApiError>>>,
    pub actions: Mutex<HashMap<u64, Action>>,
}

impl Default for FakeApi {
    fn default() -> Self {
        Self {
            droplets: Mutex::new(Ok(Vec::new())),
            backups: Mutex::new(HashMap::new()),
            snapshots: Mutex::new(HashMap::new()),
            policies: Mutex::new(HashMap::new()),
            list_delay: Mutex::new(None),
            list_calls: AtomicUsize::new(0),
            active_list_calls: AtomicUsize::new(0),
            max_concurrent_list_calls: AtomicUsize::new(0),
            policy_calls: AtomicUsize::new(0),
            sizes: Mutex::new(Ok(Vec::new())),
            regions: Mutex::new(Ok(Vec::new())),
            images: Mutex::new(Ok(Vec::new())),
            ssh_keys: Mutex::new(Ok(Vec::new())),
            create_result: Mutex::new(None),
            delete_result: Mutex::new(None),
            get_droplet_result: Mutex::new(None),
            reconcile_creation_result: Mutex::new(None),
            reconcile_deletion_result: Mutex::new(None),
            actions: Mutex::new(HashMap::new()),
        }
    }
}

impl FakeApi {
    pub fn set_droplets(&self, droplets: Result<Vec<DropletSummary>, ApiError>) {
        *self.droplets.lock().unwrap() = droplets;
    }

    pub fn set_backups(&self, droplet_id: DropletId, backups: Vec<Backup>) {
        self.backups.lock().unwrap().insert(droplet_id, backups);
    }

    pub fn set_snapshots(&self, droplet_id: DropletId, snapshots: Vec<Snapshot>) {
        self.snapshots.lock().unwrap().insert(droplet_id, snapshots);
    }

    pub fn set_policy(&self, droplet_id: DropletId, policy: BackupPolicy) {
        self.policies.lock().unwrap().insert(droplet_id, policy);
    }

    pub fn set_catalogs(
        &self,
        sizes: Vec<Size>,
        regions: Vec<Region>,
        images: Vec<Image>,
        ssh_keys: Vec<SshKey>,
    ) {
        *self.sizes.lock().unwrap() = Ok(sizes);
        *self.regions.lock().unwrap() = Ok(regions);
        *self.images.lock().unwrap() = Ok(images);
        *self.ssh_keys.lock().unwrap() = Ok(ssh_keys);
    }

    pub fn set_create_result(&self, result: Result<CreateDropletOutcome, ApiError>) {
        *self.create_result.lock().unwrap() = Some(result);
    }

    pub fn set_delete_result(&self, result: Result<(), ApiError>) {
        *self.delete_result.lock().unwrap() = Some(result);
    }

    pub fn set_get_droplet_result(&self, result: Result<DropletSummary, ApiError>) {
        *self.get_droplet_result.lock().unwrap() = Some(result);
    }

    pub fn set_reconcile_creation_result(&self, result: Result<CreationReconciliation, ApiError>) {
        *self.reconcile_creation_result.lock().unwrap() = Some(result);
    }

    pub fn set_reconcile_deletion_result(&self, result: Result<DeletionReconciliation, ApiError>) {
        *self.reconcile_deletion_result.lock().unwrap() = Some(result);
    }
}

#[async_trait]
impl DigitalOceanApi for FakeApi {
    async fn list_droplets(&self) -> Result<Vec<DropletSummary>, ApiError> {
        let active = self.active_list_calls.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_concurrent_list_calls
            .fetch_max(active, Ordering::SeqCst);
        self.list_calls.fetch_add(1, Ordering::SeqCst);

        let delay = *self.list_delay.lock().unwrap();
        if let Some(delay) = delay {
            tokio::time::sleep(delay).await;
        }

        let result = self.droplets.lock().unwrap().clone();
        self.active_list_calls.fetch_sub(1, Ordering::SeqCst);
        result
    }

    async fn get_droplet(&self, droplet_id: DropletId) -> Result<DropletSummary, ApiError> {
        if let Some(result) = self.get_droplet_result.lock().unwrap().clone() {
            return result;
        }
        match self.droplets.lock().unwrap().clone() {
            Ok(droplets) => droplets
                .into_iter()
                .find(|droplet| droplet.id == droplet_id)
                .ok_or_else(|| api_error(ApiErrorKind::NotFound, "get_droplet")),
            Err(error) => Err(error),
        }
    }

    async fn find_droplets_by_name(
        &self,
        _name: &DropletName,
    ) -> Result<Vec<DropletSummary>, ApiError> {
        Err(api_error(ApiErrorKind::Network, "find_droplets_by_name"))
    }

    async fn list_sizes(&self) -> Result<Vec<Size>, ApiError> {
        self.sizes.lock().unwrap().clone()
    }

    async fn list_regions(&self) -> Result<Vec<Region>, ApiError> {
        self.regions.lock().unwrap().clone()
    }

    async fn list_images(&self) -> Result<Vec<Image>, ApiError> {
        self.images.lock().unwrap().clone()
    }

    async fn list_ssh_keys(&self) -> Result<Vec<SshKey>, ApiError> {
        self.ssh_keys.lock().unwrap().clone()
    }

    async fn list_backups(&self, droplet_id: DropletId) -> Result<Vec<Backup>, ApiError> {
        Ok(self
            .backups
            .lock()
            .unwrap()
            .get(&droplet_id)
            .cloned()
            .unwrap_or_default())
    }

    async fn list_snapshots(&self, droplet_id: DropletId) -> Result<Vec<Snapshot>, ApiError> {
        Ok(self
            .snapshots
            .lock()
            .unwrap()
            .get(&droplet_id)
            .cloned()
            .unwrap_or_default())
    }

    async fn get_backup_policy(&self, droplet_id: DropletId) -> Result<BackupPolicy, ApiError> {
        self.policy_calls.fetch_add(1, Ordering::SeqCst);
        Ok(self
            .policies
            .lock()
            .unwrap()
            .get(&droplet_id)
            .cloned()
            .unwrap_or_else(disabled_policy))
    }

    async fn create_droplet(
        &self,
        _request: &CreateDropletRequest,
    ) -> Result<CreateDropletOutcome, ApiError> {
        self.create_result
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| Err(api_error(ApiErrorKind::Network, "create_droplet")))
    }

    async fn delete_droplet(
        &self,
        _confirmation: &DeleteDropletConfirmation,
    ) -> Result<(), ApiError> {
        self.delete_result
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| Err(api_error(ApiErrorKind::Network, "delete_droplet")))
    }

    async fn get_action(&self, action_id: u64) -> Result<Action, ApiError> {
        self.actions
            .lock()
            .unwrap()
            .get(&action_id)
            .cloned()
            .ok_or_else(|| api_error(ApiErrorKind::NotFound, "get_action"))
    }

    async fn reconcile_creation(
        &self,
        _name: &DropletName,
        _requested_at: OffsetDateTime,
    ) -> Result<CreationReconciliation, ApiError> {
        self.reconcile_creation_result
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| Err(api_error(ApiErrorKind::Network, "reconcile_creation")))
    }

    async fn reconcile_deletion(
        &self,
        _droplet_id: DropletId,
    ) -> Result<DeletionReconciliation, ApiError> {
        self.reconcile_deletion_result
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| Err(api_error(ApiErrorKind::Network, "reconcile_deletion")))
    }
}

#[derive(Default)]
pub struct FakeMetrics {
    pub responses: Mutex<HashMap<DropletId, MetricsFetch>>,
    pub now: Mutex<Option<OffsetDateTime>>,
}

impl FakeMetrics {
    pub fn set(&self, droplet_id: DropletId, fetch: MetricsFetch) {
        self.responses.lock().unwrap().insert(droplet_id, fetch);
    }
}

#[async_trait]
impl MetricsProvider for FakeMetrics {
    async fn fetch_metrics(&self, droplet_id: DropletId) -> MetricsFetch {
        if let Some(fetch) = self.responses.lock().unwrap().get(&droplet_id).cloned() {
            return fetch;
        }

        let now = self
            .now
            .lock()
            .unwrap()
            .unwrap_or(OffsetDateTime::UNIX_EPOCH + TimeDuration::days(1));
        MetricsFetch {
            snapshot: unavailable_snapshot(now),
            api_error: None,
            storage_error: None,
        }
    }
}

pub struct FakeSecretStore {
    pub token: Mutex<Option<DigitalOceanToken>>,
}

impl Default for FakeSecretStore {
    fn default() -> Self {
        Self {
            token: Mutex::new(None),
        }
    }
}

impl SecretStore for FakeSecretStore {
    fn load_token(&self) -> Result<Option<DigitalOceanToken>, CredentialError> {
        Ok(self.token.lock().unwrap().clone())
    }

    fn store_token(&self, token: &DigitalOceanToken) -> Result<(), CredentialError> {
        *self.token.lock().unwrap() = Some(token.clone());
        Ok(())
    }

    fn delete_token(&self) -> Result<(), CredentialError> {
        *self.token.lock().unwrap() = None;
        Ok(())
    }
}

pub struct FakeSessionProvider {
    pub api: Arc<FakeApi>,
    pub metrics: Arc<FakeMetrics>,
    pub secrets: Arc<FakeSecretStore>,
    pub invalidations: AtomicUsize,
}

impl SessionProvider for FakeSessionProvider {
    fn current(&self) -> Result<Option<AppSession>, SessionError> {
        match self.secrets.load_token()? {
            Some(_) => Ok(Some(AppSession::new(
                Arc::clone(&self.api) as Arc<dyn DigitalOceanApi>,
                Arc::clone(&self.metrics) as Arc<dyn MetricsProvider>,
            ))),
            None => Ok(None),
        }
    }

    fn invalidate(&self) {
        self.invalidations.fetch_add(1, Ordering::SeqCst);
    }
}

pub struct MutableClock {
    pub now: Mutex<OffsetDateTime>,
}

impl MutableClock {
    pub fn new(now: OffsetDateTime) -> Self {
        Self {
            now: Mutex::new(now),
        }
    }
}

impl Clock for MutableClock {
    fn now(&self) -> OffsetDateTime {
        *self.now.lock().unwrap()
    }
}

pub struct Harness {
    pub storage: Arc<Mutex<FakeStorage>>,
    pub secrets: Arc<FakeSecretStore>,
    pub api: Arc<FakeApi>,
    pub metrics: Arc<FakeMetrics>,
    pub clock: Arc<MutableClock>,
    pub session: Arc<FakeSessionProvider>,
    pub service: AppService<FakeStorage>,
}

impl Harness {
    pub fn new() -> Self {
        let storage = Arc::new(Mutex::new(FakeStorage::default()));
        let secrets = Arc::new(FakeSecretStore::default());
        let api = Arc::new(FakeApi::default());
        let metrics = Arc::new(FakeMetrics::default());
        let clock = Arc::new(MutableClock::new(
            OffsetDateTime::UNIX_EPOCH + TimeDuration::days(20),
        ));
        let session = Arc::new(FakeSessionProvider {
            api: Arc::clone(&api),
            metrics: Arc::clone(&metrics),
            secrets: Arc::clone(&secrets),
            invalidations: AtomicUsize::new(0),
        });
        let service = AppService::new(
            Arc::clone(&storage),
            Arc::clone(&secrets) as Arc<dyn SecretStore>,
            Arc::clone(&session) as Arc<dyn SessionProvider>,
            Arc::clone(&clock) as Arc<dyn Clock>,
        );

        Self {
            storage,
            secrets,
            api,
            metrics,
            clock,
            session,
            service,
        }
    }

    pub fn set_token(&self) {
        let token = DigitalOceanToken::new("dop_v1_fake_token_for_tests").unwrap();
        self.secrets.store_token(&token).unwrap();
    }
}

pub fn assert_view_token(view: &DashboardViewModel, expected: bool) {
    assert_eq!(view.token_configured, expected);
    assert_eq!(view.writes_enabled, expected);
}
