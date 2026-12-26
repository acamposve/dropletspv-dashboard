mod support;

use std::sync::{Arc, Mutex};

use dropletspv_api_client::MetricsService;
use dropletspv_domain::{
    ApiErrorKind, Clock, DropletId, DropletMetricsSnapshot, LoadAverage, MetricsProvider,
    Staleness, Storage,
};
use dropletspv_storage::SqliteStorage;
use support::*;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn memory_storage() -> Arc<Mutex<SqliteStorage>> {
    Arc::new(Mutex::new(SqliteStorage::open_in_memory().unwrap()))
}

async fn mount_monitoring(server: &MockServer) {
    for (endpoint, body) in [
        ("cpu", MONITORING_CPU),
        ("memory_total", MONITORING_MEMORY_TOTAL),
        ("memory_available", MONITORING_MEMORY_AVAILABLE),
        ("filesystem_free", MONITORING_FILESYSTEM_FREE),
        ("filesystem_size", MONITORING_FILESYSTEM_SIZE),
        ("load_1", MONITORING_LOAD_1),
        ("load_5", MONITORING_LOAD_5),
        ("load_15", MONITORING_LOAD_15),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/v2/monitoring/metrics/droplet/{endpoint}")))
            .and(query_param("host_id", "7"))
            .respond_with(json_response(body))
            .expect(1)
            .mount(server)
            .await;
    }
}

#[tokio::test]
async fn fresh_metrics_are_normalized_and_persisted() {
    let server = MockServer::start().await;
    mount_monitoring(&server).await;
    let storage = memory_storage();
    let now = at("2026-01-05T00:00:00Z");
    let clock: Arc<dyn Clock> = Arc::new(FixedClock::new(now));
    let service = MetricsService::new(
        client(&server, fast_retry(4)),
        Arc::clone(&storage),
        Arc::clone(&clock),
    );

    let fetch = service.fetch_metrics(DropletId(7)).await;

    assert!(fetch.api_error.is_none(), "{:?}", fetch.api_error);
    assert!(fetch.storage_error.is_none(), "{:?}", fetch.storage_error);
    assert_eq!(fetch.snapshot.staleness, Staleness::Fresh);
    assert_eq!(fetch.snapshot.cpu_percent, Some(50.0));
    assert_eq!(fetch.snapshot.memory_percent, Some(75.0));
    assert_eq!(fetch.snapshot.disk_percent, Some(75.0));
    assert_eq!(
        fetch.snapshot.load_avg,
        Some(LoadAverage {
            one: 0.2,
            five: 0.4,
            fifteen: 0.6,
        })
    );
    assert_eq!(fetch.snapshot.fetched_at, now);

    let latest = storage
        .lock()
        .unwrap()
        .load_latest_metrics(DropletId(7))
        .unwrap()
        .expect("fresh metrics should be cached");
    assert_eq!(latest, fetch.snapshot);
    assert_eq!(server.received_requests().await.unwrap().len(), 8);
    server.verify().await;
}

#[tokio::test]
async fn poll_failure_returns_stale_cache_and_preserves_the_api_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/monitoring/metrics/droplet/cpu"))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&server)
        .await;

    let storage = memory_storage();
    let cached = DropletMetricsSnapshot {
        cpu_percent: Some(42.0),
        memory_percent: None,
        disk_percent: None,
        load_avg: None,
        fetched_at: at("2026-01-04T12:00:00Z"),
        staleness: Staleness::Fresh,
    };
    storage
        .lock()
        .unwrap()
        .save_metrics_snapshot(DropletId(7), &cached)
        .unwrap();

    let now = at("2026-01-05T00:00:00Z");
    let service = MetricsService::new(
        client(&server, fast_retry(1)),
        Arc::clone(&storage),
        Arc::new(FixedClock::new(now)),
    );
    let fetch = service.fetch_metrics(DropletId(7)).await;

    assert_eq!(fetch.snapshot.staleness, Staleness::Stale);
    assert_eq!(fetch.snapshot.cpu_percent, Some(42.0));
    assert_eq!(fetch.snapshot.fetched_at, cached.fetched_at);
    assert_eq!(
        fetch.api_error.map(|error| error.kind),
        Some(ApiErrorKind::Upstream { status: 500 })
    );
    assert!(fetch.storage_error.is_none());
    server.verify().await;
}

#[tokio::test]
async fn poll_failure_without_cache_returns_unavailable() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/monitoring/metrics/droplet/cpu"))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&server)
        .await;

    let now = at("2026-01-05T00:00:00Z");
    let service = MetricsService::new(
        client(&server, fast_retry(1)),
        memory_storage(),
        Arc::new(FixedClock::new(now)),
    );
    let fetch = service.fetch_metrics(DropletId(7)).await;

    assert_eq!(fetch.snapshot.staleness, Staleness::Unavailable);
    assert_eq!(fetch.snapshot.fetched_at, now);
    assert_eq!(fetch.snapshot.cpu_percent, None);
    assert_eq!(fetch.snapshot.memory_percent, None);
    assert_eq!(fetch.snapshot.disk_percent, None);
    assert_eq!(fetch.snapshot.load_avg, None);
    assert!(matches!(
        fetch.api_error.map(|error| error.kind),
        Some(ApiErrorKind::Upstream { status: 500 })
    ));
    assert!(fetch.storage_error.is_none());
    server.verify().await;
}

#[tokio::test]
async fn empty_telemetry_is_unavailable_and_not_cached() {
    let server = MockServer::start().await;
    for endpoint in [
        "cpu",
        "memory_total",
        "memory_available",
        "filesystem_free",
        "filesystem_size",
        "load_1",
        "load_5",
        "load_15",
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/v2/monitoring/metrics/droplet/{endpoint}")))
            .respond_with(json_response(MONITORING_EMPTY))
            .expect(1)
            .mount(&server)
            .await;
    }

    let now = at("2026-01-05T00:00:00Z");
    let storage = memory_storage();
    let service = MetricsService::new(
        client(&server, fast_retry(4)),
        Arc::clone(&storage),
        Arc::new(FixedClock::new(now)),
    );
    let fetch = service.fetch_metrics(DropletId(7)).await;

    assert_eq!(fetch.snapshot.staleness, Staleness::Unavailable);
    assert_eq!(fetch.snapshot.fetched_at, now);
    assert!(fetch.api_error.is_none());
    assert!(fetch.storage_error.is_none());
    assert!(
        storage
            .lock()
            .unwrap()
            .load_latest_metrics(DropletId(7))
            .unwrap()
            .is_none()
    );
    server.verify().await;
}
