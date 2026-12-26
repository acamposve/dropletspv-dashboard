use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use dropletspv_domain::{
    Clock, DropletId, DropletMetricsSnapshot, MetricsFetch, MetricsProvider, Staleness, Storage,
    StorageError,
};
use dropletspv_metrics::{DEFAULT_MONITORING_WINDOW, MonitoringWindow};
use tracing::warn;

use crate::client::DigitalOceanClient;

/// Metrics adapter that fetches Monitoring data, caches Fresh snapshots and
/// degrades to the SQLite fallback on poll failures.
pub struct MetricsService<S: Storage> {
    client: DigitalOceanClient,
    storage: Arc<Mutex<S>>,
    clock: Arc<dyn Clock>,
}

impl<S: Storage + 'static> MetricsService<S> {
    /// Builds a metrics service over the shared HTTP client and storage port.
    pub fn new(client: DigitalOceanClient, storage: Arc<Mutex<S>>, clock: Arc<dyn Clock>) -> Self {
        Self {
            client,
            storage,
            clock,
        }
    }

    async fn save_snapshot(
        &self,
        droplet_id: DropletId,
        snapshot: &DropletMetricsSnapshot,
    ) -> Result<(), StorageError> {
        let storage = Arc::clone(&self.storage);
        let snapshot = snapshot.clone();
        tokio::task::spawn_blocking(move || {
            let mut storage = storage.lock().map_err(|_| StorageError::Backend {
                message: "storage lock poisoned".to_owned(),
            })?;
            storage.save_metrics_snapshot(droplet_id, &snapshot)
        })
        .await
        .map_err(|error| StorageError::Backend {
            message: format!("storage worker failed: {error}"),
        })?
    }

    async fn load_fallback(
        &self,
        droplet_id: DropletId,
    ) -> Result<Option<DropletMetricsSnapshot>, StorageError> {
        let storage = Arc::clone(&self.storage);
        tokio::task::spawn_blocking(move || {
            let storage = storage.lock().map_err(|_| StorageError::Backend {
                message: "storage lock poisoned".to_owned(),
            })?;
            storage.load_metrics_for_fallback(droplet_id)
        })
        .await
        .map_err(|error| StorageError::Backend {
            message: format!("storage worker failed: {error}"),
        })?
    }

    async fn fetch_impl(&self, droplet_id: DropletId) -> MetricsFetch {
        let now = self.clock.now();
        let window = MonitoringWindow::trailing(now, DEFAULT_MONITORING_WINDOW);

        match self.client.fetch_metrics_snapshot(droplet_id, window).await {
            Ok(normalized) => {
                let snapshot = normalized.snapshot;
                if snapshot.staleness == Staleness::Fresh {
                    let storage_error = self.save_snapshot(droplet_id, &snapshot).await.err();
                    if let Some(error) = &storage_error {
                        warn!(
                            operation = "fetch_metrics",
                            droplet_id = droplet_id.0,
                            error = %error,
                            "failed to cache fresh metrics"
                        );
                    }
                    MetricsFetch {
                        snapshot,
                        api_error: None,
                        storage_error,
                    }
                } else {
                    MetricsFetch {
                        snapshot,
                        api_error: None,
                        storage_error: None,
                    }
                }
            }
            Err(api_error) => {
                warn!(
                    operation = "fetch_metrics",
                    droplet_id = droplet_id.0,
                    kind = ?api_error.kind,
                    "metrics poll failed; attempting cache fallback"
                );
                match self.load_fallback(droplet_id).await {
                    Ok(Some(mut cached)) => {
                        cached.staleness = Staleness::Stale;
                        MetricsFetch {
                            snapshot: cached,
                            api_error: Some(api_error),
                            storage_error: None,
                        }
                    }
                    Ok(None) => MetricsFetch {
                        snapshot: unavailable_snapshot(self.clock.now()),
                        api_error: Some(api_error),
                        storage_error: None,
                    },
                    Err(storage_error) => MetricsFetch {
                        snapshot: unavailable_snapshot(self.clock.now()),
                        api_error: Some(api_error),
                        storage_error: Some(storage_error),
                    },
                }
            }
        }
    }
}

#[async_trait]
impl<S: Storage + 'static> MetricsProvider for MetricsService<S> {
    async fn fetch_metrics(&self, droplet_id: DropletId) -> MetricsFetch {
        self.fetch_impl(droplet_id).await
    }
}

fn unavailable_snapshot(fetched_at: time::OffsetDateTime) -> DropletMetricsSnapshot {
    DropletMetricsSnapshot {
        cpu_percent: None,
        memory_percent: None,
        disk_percent: None,
        load_avg: None,
        fetched_at,
        staleness: Staleness::Unavailable,
    }
}
