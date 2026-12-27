use std::net::Ipv4Addr;

use dropletspv_domain::{
    AppConfig, AuditAction, AuditEntry, AuditOutcome, BackupStatus, CachedCatalog, CatalogKind,
    DropletId, DropletMetricsSnapshot, DropletStatus, DropletSummary, LoadAverage, Staleness,
    Storage, StorageError,
};
use dropletspv_storage::SqliteStorage;
use rusqlite::Connection;
use rust_decimal::Decimal;
use tempfile::tempdir;
use time::{Duration, OffsetDateTime};

fn at(hours: i64) -> OffsetDateTime {
    OffsetDateTime::UNIX_EPOCH + Duration::hours(hours)
}

fn summary(id: u64, name: &str, timestamp: OffsetDateTime) -> DropletSummary {
    DropletSummary {
        id: DropletId(id),
        name: name.to_owned(),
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
        last_backup_at: Some(timestamp),
        last_snapshot_at: Some(timestamp),
    }
}

fn metrics(timestamp: OffsetDateTime, cpu_percent: f64) -> DropletMetricsSnapshot {
    DropletMetricsSnapshot {
        cpu_percent: Some(cpu_percent),
        memory_percent: Some(60.0),
        disk_percent: Some(70.0),
        load_avg: Some(LoadAverage {
            one: 0.5,
            five: 0.4,
            fifteen: 0.3,
        }),
        fetched_at: timestamp,
        staleness: Staleness::Fresh,
    }
}

fn audit_entry(
    timestamp: OffsetDateTime,
    action: AuditAction,
    outcome: AuditOutcome,
    id: Option<u64>,
) -> AuditEntry {
    AuditEntry {
        occurred_at: timestamp,
        action,
        droplet_id: id.map(DropletId),
        droplet_name: Some("web-01".to_owned()),
        outcome,
        detail: Some("audit detail".to_owned()),
    }
}

#[test]
fn fresh_database_applies_migrations_and_reopening_is_idempotent() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("nested/state.db");

    drop(SqliteStorage::open(&path).unwrap());
    drop(SqliteStorage::open(&path).unwrap());

    let connection = Connection::open(&path).unwrap();
    let versions = connection
        .prepare("SELECT version FROM schema_migrations ORDER BY version")
        .unwrap()
        .query_map([], |row| row.get::<_, i64>(0))
        .unwrap()
        .map(Result::unwrap)
        .collect::<Vec<_>>();

    assert_eq!(versions, vec![1, 2, 3]);
}

#[test]
fn droplet_cache_roundtrips_and_records_empty_snapshots() {
    let mut storage = SqliteStorage::open_in_memory().unwrap();
    assert!(storage.load_droplet_cache().unwrap().is_none());

    let first_fetch = at(1);
    let summaries = vec![
        summary(1, "web-01", first_fetch),
        summary(2, "web-02", first_fetch),
    ];
    storage.save_droplet_cache(&summaries, first_fetch).unwrap();

    let cached = storage.load_droplet_cache().unwrap().unwrap();
    assert_eq!(cached.droplets, summaries);
    assert_eq!(cached.fetched_at, first_fetch);

    let second_fetch = at(2);
    storage.save_droplet_cache(&[], second_fetch).unwrap();
    let cached = storage.load_droplet_cache().unwrap().unwrap();
    assert!(cached.droplets.is_empty());
    assert_eq!(cached.fetched_at, second_fetch);
}

#[test]
fn metrics_roundtrip_fresh_stale_and_history() {
    let mut storage = SqliteStorage::open_in_memory().unwrap();
    let droplet_id = DropletId(99);
    assert!(storage.load_latest_metrics(droplet_id).unwrap().is_none());

    let timestamp = at(1);
    let snapshot = metrics(timestamp, 42.0);
    storage
        .save_metrics_snapshot(droplet_id, &snapshot)
        .unwrap();

    let latest = storage.load_latest_metrics(droplet_id).unwrap().unwrap();
    assert_eq!(latest, snapshot);
    assert_eq!(latest.staleness, Staleness::Fresh);

    let fallback = storage
        .load_metrics_for_fallback(droplet_id)
        .unwrap()
        .unwrap();
    assert_eq!(fallback.staleness, Staleness::Stale);
    assert_eq!(fallback.fetched_at, snapshot.fetched_at);
    assert_eq!(fallback.cpu_percent, snapshot.cpu_percent);
    assert_eq!(fallback.load_avg, snapshot.load_avg);

    let history = storage.load_metrics_history(droplet_id, 10).unwrap();
    assert_eq!(history, vec![snapshot.clone()]);
}

#[test]
fn non_fresh_or_empty_metrics_are_not_persisted() {
    let mut storage = SqliteStorage::open_in_memory().unwrap();
    let droplet_id = DropletId(7);
    let fresh = metrics(at(1), 30.0);
    storage.save_metrics_snapshot(droplet_id, &fresh).unwrap();

    let mut stale = fresh.clone();
    stale.staleness = Staleness::Stale;
    stale.fetched_at = at(2);
    assert!(matches!(
        storage.save_metrics_snapshot(droplet_id, &stale),
        Err(StorageError::InvalidData { .. })
    ));

    let unavailable = DropletMetricsSnapshot {
        cpu_percent: None,
        memory_percent: None,
        disk_percent: None,
        load_avg: None,
        fetched_at: at(3),
        staleness: Staleness::Unavailable,
    };
    assert!(matches!(
        storage.save_metrics_snapshot(droplet_id, &unavailable),
        Err(StorageError::InvalidData { .. })
    ));

    let empty_fresh = DropletMetricsSnapshot {
        staleness: Staleness::Fresh,
        ..unavailable
    };
    assert!(matches!(
        storage.save_metrics_snapshot(droplet_id, &empty_fresh),
        Err(StorageError::InvalidData { .. })
    ));

    assert_eq!(
        storage.load_metrics_history(droplet_id, 10).unwrap().len(),
        1
    );
    assert_eq!(
        storage.load_latest_metrics(droplet_id).unwrap().unwrap(),
        fresh
    );
}

#[test]
fn metrics_history_is_limited_to_five_hundred_samples() {
    let mut storage = SqliteStorage::open_in_memory().unwrap();
    let droplet_id = DropletId(5);
    let base = OffsetDateTime::UNIX_EPOCH;

    for offset in 0..505 {
        let timestamp = base + Duration::seconds(offset);
        storage
            .save_metrics_snapshot(droplet_id, &metrics(timestamp, 50.0))
            .unwrap();
    }

    let history = storage.load_metrics_history(droplet_id, 1_000).unwrap();
    assert_eq!(history.len(), 500);
    assert_eq!(
        history.first().unwrap().fetched_at,
        base + Duration::seconds(5)
    );
    assert_eq!(
        history.last().unwrap().fetched_at,
        base + Duration::seconds(504)
    );
}

#[test]
fn metrics_older_than_twenty_four_hours_are_pruned() {
    let mut storage = SqliteStorage::open_in_memory().unwrap();
    let droplet_id = DropletId(6);
    let base = OffsetDateTime::UNIX_EPOCH + Duration::hours(10);

    storage
        .save_metrics_snapshot(droplet_id, &metrics(base, 50.0))
        .unwrap();
    let newer = base + Duration::hours(25);
    storage
        .save_metrics_snapshot(droplet_id, &metrics(newer, 60.0))
        .unwrap();

    let history = storage.load_metrics_history(droplet_id, 10).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].fetched_at, newer);
}

#[test]
fn config_roundtrips_and_invalid_settings_are_rejected() {
    let mut storage = SqliteStorage::open_in_memory().unwrap();
    assert!(storage.load_config().unwrap().is_none());

    let mut config = AppConfig {
        poll_interval: Duration::seconds(90),
        backup_grace: Duration::minutes(30),
        ..AppConfig::default()
    };
    config.alerts.cpu.warning_threshold = 65.0;
    config.alerts.cpu.critical_threshold = 92.0;
    config.alerts.cpu.warning_release_threshold = 60.0;
    config.alerts.cpu.critical_release_threshold = 87.0;
    config.alerts.cpu.min_sustained = Duration::minutes(7);
    config.alerts.cpu.clear_cooldown = Duration::minutes(11);
    config.alerts.cpu.suggested_action = "Acción personalizada".to_owned();

    storage.save_config(&config).unwrap();
    assert_eq!(storage.load_config().unwrap(), Some(config.clone()));

    let invalid = AppConfig {
        poll_interval: Duration::ZERO,
        ..AppConfig::default()
    };
    assert!(matches!(
        storage.save_config(&invalid),
        Err(StorageError::InvalidData { .. })
    ));
    assert_eq!(storage.load_config().unwrap(), Some(config));
}

#[test]
fn audit_roundtrips_newest_first_and_rejects_secrets() {
    let mut storage = SqliteStorage::open_in_memory().unwrap();
    let first = audit_entry(
        at(1),
        AuditAction::CreateDroplet,
        AuditOutcome::Succeeded,
        Some(1),
    );
    let second = audit_entry(
        at(2),
        AuditAction::DeleteDroplet,
        AuditOutcome::Failed,
        None,
    );

    storage.append_audit(&first).unwrap();
    storage.append_audit(&second).unwrap();

    assert_eq!(
        storage.load_audit(10).unwrap(),
        vec![second.clone(), first.clone()]
    );
    assert_eq!(storage.load_audit(1).unwrap(), vec![second]);

    let secret_bearing = AuditEntry {
        detail: Some("Authorization: Bearer dop_v1_secret".to_owned()),
        ..first
    };
    assert!(matches!(
        storage.append_audit(&secret_bearing),
        Err(StorageError::InvalidData { .. })
    ));
    assert_eq!(storage.load_audit(10).unwrap().len(), 2);
}

#[test]
fn audit_roundtrips_rejection_and_cancellation_outcomes() {
    let mut storage = SqliteStorage::open_in_memory().unwrap();
    let rejected = AuditEntry {
        occurred_at: at(1),
        action: AuditAction::CreateDroplet,
        droplet_id: None,
        droplet_name: Some("web-01".to_owned()),
        outcome: AuditOutcome::Rejected,
        detail: Some("validation rejected".to_owned()),
    };
    let cancelled = AuditEntry {
        occurred_at: at(2),
        action: AuditAction::DeleteDroplet,
        droplet_id: Some(DropletId(1)),
        droplet_name: Some("web-01".to_owned()),
        outcome: AuditOutcome::Cancelled,
        detail: Some("cancelled by user".to_owned()),
    };

    storage.append_audit(&rejected).unwrap();
    storage.append_audit(&cancelled).unwrap();

    assert_eq!(storage.load_audit(10).unwrap(), vec![cancelled, rejected]);
}

#[test]
fn delete_droplet_removes_cache_and_metrics_but_preserves_audit() {
    let mut storage = SqliteStorage::open_in_memory().unwrap();
    let first = summary(1, "web-01", at(1));
    let second = summary(2, "web-02", at(1));
    storage
        .save_droplet_cache(&[first.clone(), second.clone()], at(1))
        .unwrap();
    storage
        .save_metrics_snapshot(DropletId(1), &metrics(at(1), 42.0))
        .unwrap();

    let audit = audit_entry(
        at(1),
        AuditAction::DeleteDroplet,
        AuditOutcome::Succeeded,
        Some(1),
    );
    storage.append_audit(&audit).unwrap();

    storage.delete_droplet(DropletId(1)).unwrap();

    let cached = storage.load_droplet_cache().unwrap().unwrap();
    assert_eq!(cached.droplets, vec![second]);
    assert!(storage.load_latest_metrics(DropletId(1)).unwrap().is_none());
    assert_eq!(storage.load_audit(10).unwrap(), vec![audit]);
}

#[test]
fn catalog_cache_roundtrips_and_validates_json() {
    let mut storage = SqliteStorage::open_in_memory().unwrap();
    assert!(
        storage
            .load_catalog_cache(CatalogKind::Sizes)
            .unwrap()
            .is_none()
    );

    let catalog = CachedCatalog {
        kind: CatalogKind::Sizes,
        payload_json: r#"{"sizes":[]}"#.to_owned(),
        fetched_at: at(1),
    };
    storage.save_catalog_cache(&catalog).unwrap();
    assert_eq!(
        storage.load_catalog_cache(CatalogKind::Sizes).unwrap(),
        Some(catalog.clone())
    );

    let invalid = CachedCatalog {
        payload_json: "not json".to_owned(),
        ..catalog.clone()
    };
    assert!(matches!(
        storage.save_catalog_cache(&invalid),
        Err(StorageError::InvalidData { .. })
    ));
    assert_eq!(
        storage.load_catalog_cache(CatalogKind::Sizes).unwrap(),
        Some(catalog)
    );
}

#[test]
fn invalid_cached_summary_is_rejected_before_writing() {
    let mut storage = SqliteStorage::open_in_memory().unwrap();
    let mut invalid = summary(1, "web-01", at(1));
    invalid.monthly_cost_usd = Decimal::new(-1, 2);

    assert!(matches!(
        storage.save_droplet_cache(&[invalid], at(1)),
        Err(StorageError::InvalidData { .. })
    ));
    assert!(storage.load_droplet_cache().unwrap().is_none());
}
