mod support;

use dropletspv_app::{ErrorCategory, UserFacingError};
use dropletspv_domain::{
    AlertLevel, ApiErrorKind, AppConfig, BackupStatus, CachedDropletList, DropletId,
    DropletMetricsSnapshot, MetricsFetch, SecretStore, Staleness,
};
use support::*;
use time::{Duration as TimeDuration, OffsetDateTime};

fn base_time() -> OffsetDateTime {
    OffsetDateTime::UNIX_EPOCH + TimeDuration::days(20)
}

fn history_for(cpu: f64, memory: f64, disk: f64) -> Vec<DropletMetricsSnapshot> {
    let base = base_time() - TimeDuration::minutes(10);
    (0..6)
        .map(|index| fresh_snapshot(base + TimeDuration::minutes(index), cpu, memory, disk))
        .collect()
}

fn set_cache(harness: &Harness, droplets: Vec<dropletspv_domain::DropletSummary>) {
    let fetched_at = base_time() - TimeDuration::minutes(5);
    harness.storage.lock().unwrap().cache = Some(CachedDropletList {
        droplets,
        fetched_at,
    });
}

fn set_metrics(
    harness: &Harness,
    id: DropletId,
    snapshot: dropletspv_domain::DropletMetricsSnapshot,
) {
    let mut fetch = MetricsFetch {
        snapshot: snapshot.clone(),
        api_error: None,
        storage_error: None,
    };
    if snapshot.staleness == Staleness::Stale {
        fetch.api_error = Some(api_error(ApiErrorKind::Network, "fetch_metrics"));
    }
    harness.metrics.set(id, fetch);
}

#[tokio::test]
async fn load_cached_dashboard_is_stale_and_replays_alert_history() {
    let mut harness = Harness::new();
    harness.set_token();
    let droplet = summary(1, "web-01", 600);
    let id = droplet.id;
    set_cache(&harness, vec![droplet]);
    harness
        .storage
        .lock()
        .unwrap()
        .metrics
        .insert(id, history_for(95.0, 10.0, 10.0));

    let view = harness.service.load_cached_dashboard().await;

    assert_view_token(&view, true);
    assert_eq!(view.overall_staleness, Staleness::Stale);
    assert_eq!(view.droplets.len(), 1);
    assert_eq!(view.droplets[0].metrics.staleness, Staleness::Stale);
    assert_eq!(view.droplets[0].highest_alert, AlertLevel::Critical);
    assert_eq!(view.droplets[0].alerts[0].level, AlertLevel::Critical);
    assert_eq!(
        view.last_success_at,
        Some(base_time() - TimeDuration::minutes(5))
    );
    assert!(view.last_error.is_none());
}

#[tokio::test]
async fn refresh_dashboard_falls_back_to_cache_when_list_fails() {
    let mut harness = Harness::new();
    harness.set_token();
    let droplet = summary(1, "web-01", 600);
    let id = droplet.id;
    set_cache(&harness, vec![droplet.clone()]);
    harness
        .api
        .set_droplets(Err(api_error(ApiErrorKind::Network, "list_droplets")));
    set_metrics(&harness, id, fresh_snapshot(base_time(), 20.0, 30.0, 40.0));

    let view = harness.service.refresh_dashboard().await;

    assert_view_token(&view, true);
    assert_eq!(view.droplets.len(), 1);
    assert_eq!(view.droplets[0].summary.id, id);
    assert_eq!(view.overall_staleness, Staleness::Stale);
    let error = view
        .last_error
        .expect("fallback must expose the list error");
    assert_eq!(error.category, ErrorCategory::Network);
    assert_eq!(
        view.last_success_at,
        Some(base_time() - TimeDuration::minutes(5))
    );
}

#[tokio::test]
async fn refresh_dashboard_merges_backup_fields_and_becomes_fresh() {
    let mut harness = Harness::new();
    harness.set_token();
    let mut cached = summary(1, "web-01", 600);
    cached.backup_status = BackupStatus::Current;
    cached.last_backup_at = Some(base_time() - TimeDuration::days(1));
    cached.last_snapshot_at = Some(base_time() - TimeDuration::days(2));
    let id = cached.id;
    set_cache(&harness, vec![cached]);

    let _ = harness.service.load_cached_dashboard().await;
    harness
        .api
        .set_droplets(Ok(vec![summary(id.0, "web-01", 600)]));
    harness.api.set_policy(id, disabled_policy());
    set_metrics(&harness, id, fresh_snapshot(base_time(), 20.0, 30.0, 40.0));

    let view = harness.service.refresh_dashboard().await;

    assert_view_token(&view, true);
    assert_eq!(view.overall_staleness, Staleness::Fresh);
    assert!(view.last_error.is_none());
    assert_eq!(
        view.droplets[0].summary.backup_status,
        BackupStatus::Current
    );
    assert_eq!(
        view.droplets[0].summary.last_backup_at,
        Some(base_time() - TimeDuration::days(1))
    );
    assert_eq!(
        view.droplets[0].summary.last_snapshot_at,
        Some(base_time() - TimeDuration::days(2))
    );
    assert_eq!(view.last_success_at, Some(base_time()));
}

#[tokio::test]
async fn refresh_backups_uses_pending_current_and_overdue_windows() {
    let mut harness = Harness::new();
    harness.set_token();
    let now = base_time();
    let droplet = summary(1, "web-01", 600);
    let id = droplet.id;
    harness.api.set_droplets(Ok(vec![droplet]));
    harness
        .api
        .set_policy(id, enabled_policy(now + TimeDuration::hours(1)));
    set_metrics(&harness, id, fresh_snapshot(now, 20.0, 30.0, 40.0));

    let _ = harness.service.refresh_dashboard().await;
    let view = harness.service.refresh_backups().await;
    assert_eq!(
        view.droplets[0].summary.backup_status,
        BackupStatus::Pending
    );
    assert!(view.droplets[0].summary.last_backup_at.is_none());

    harness
        .api
        .set_backups(id, vec![backup_at(1, now - TimeDuration::days(1))]);
    let view = harness.service.refresh_backups().await;
    assert_eq!(
        view.droplets[0].summary.backup_status,
        BackupStatus::Current
    );
    assert_eq!(
        view.droplets[0].summary.last_backup_at,
        Some(now - TimeDuration::days(1))
    );

    harness
        .api
        .set_policy(id, enabled_policy(now - TimeDuration::hours(7)));
    let view = harness.service.refresh_backups().await;
    assert_eq!(
        view.droplets[0].summary.backup_status,
        BackupStatus::Overdue
    );
}

#[tokio::test]
async fn save_and_clear_token_invalidate_the_session() {
    let mut harness = Harness::new();

    let view = harness.service.load_cached_dashboard().await;
    assert_view_token(&view, false);

    let view = harness
        .service
        .save_token("dop_v1_fake_token_for_tests".to_owned())
        .await;
    assert_view_token(&view, true);
    assert!(harness.secrets.load_token().unwrap().is_some());
    assert_eq!(
        harness
            .session
            .invalidations
            .load(std::sync::atomic::Ordering::SeqCst),
        1
    );

    let view = harness.service.clear_token().await;
    assert_view_token(&view, false);
    assert!(harness.secrets.load_token().unwrap().is_none());
    assert_eq!(
        harness
            .session
            .invalidations
            .load(std::sync::atomic::Ordering::SeqCst),
        2
    );
}

#[tokio::test]
async fn update_settings_validates_persists_and_rebuilds_alert_thresholds() {
    let mut harness = Harness::new();
    harness.set_token();
    let droplet = summary(1, "web-01", 600);
    let id = droplet.id;
    set_cache(&harness, vec![droplet]);
    harness
        .storage
        .lock()
        .unwrap()
        .metrics
        .insert(id, history_for(95.0, 10.0, 10.0));

    let initial = harness.service.load_cached_dashboard().await;
    assert_eq!(initial.droplets[0].highest_alert, AlertLevel::Critical);

    let mut config = AppConfig::default();
    config.alerts.cpu.warning_threshold = 98.0;
    config.alerts.cpu.critical_threshold = 99.0;
    config.alerts.cpu.warning_release_threshold = 97.0;
    config.alerts.cpu.critical_release_threshold = 98.0;

    let view = harness.service.update_settings(config.clone()).await;
    assert!(view.last_error.is_none());
    assert_eq!(view.config, config);
    assert_eq!(
        harness.storage.lock().unwrap().config.as_ref(),
        Some(&config)
    );
    assert_eq!(view.droplets[0].highest_alert, AlertLevel::Ok);

    let mut invalid = config.clone();
    invalid.alerts.cpu.warning_threshold = invalid.alerts.cpu.critical_threshold;
    let view = harness.service.update_settings(invalid).await;
    assert_eq!(
        view.last_error.map(|error: UserFacingError| error.category),
        Some(ErrorCategory::Configuration)
    );
    assert_eq!(view.config, config);
    assert_eq!(
        harness.storage.lock().unwrap().config.as_ref(),
        Some(&config)
    );
}

#[tokio::test]
async fn refresh_metrics_keeps_an_active_alert_when_the_sample_is_stale() {
    let mut harness = Harness::new();
    harness.set_token();
    let droplet = summary(1, "web-01", 600);
    let id = droplet.id;
    set_cache(&harness, vec![droplet]);
    harness
        .storage
        .lock()
        .unwrap()
        .metrics
        .insert(id, history_for(95.0, 10.0, 10.0));

    let _ = harness.service.load_cached_dashboard().await;
    let mut stale = fresh_snapshot(base_time(), 10.0, 10.0, 10.0);
    stale.staleness = Staleness::Stale;
    set_metrics(&harness, id, stale);

    let view = harness.service.refresh_metrics().await;

    assert_eq!(view.droplets[0].metrics.staleness, Staleness::Stale);
    assert_eq!(view.droplets[0].highest_alert, AlertLevel::Critical);
    assert_eq!(
        view.last_error.map(|error| error.category),
        Some(ErrorCategory::Network)
    );
}
