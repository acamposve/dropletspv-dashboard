mod support;

use std::sync::atomic::Ordering;
use std::time::{Duration as StdDuration, Instant};

use dropletspv_app::{AppCommand, AppScheduler};
use dropletspv_domain::{AppConfig, MetricsFetch};
use support::*;
use time::Duration as TimeDuration;

#[tokio::test]
async fn scheduler_never_runs_overlapping_dashboard_cycles_and_refreshes_backups() {
    let harness = Harness::new();
    harness.set_token();

    let config = AppConfig {
        poll_interval: TimeDuration::hours(1),
        ..AppConfig::default()
    };
    harness.storage.lock().unwrap().config = Some(config);

    let now = *harness.clock.now.lock().unwrap();
    let droplet = summary(1, "web-01", 600);
    let id = droplet.id;
    harness.api.set_droplets(Ok(vec![droplet]));
    harness.api.set_policy(id, disabled_policy());
    harness.metrics.set(
        id,
        MetricsFetch {
            snapshot: fresh_snapshot(now, 20.0, 30.0, 40.0),
            api_error: None,
            storage_error: None,
        },
    );
    *harness.api.list_delay.lock().unwrap() = Some(StdDuration::from_millis(25));

    let Harness { service, api, .. } = harness;
    let (command_tx, command_rx) = tokio::sync::mpsc::unbounded_channel();
    let (update_tx, _update_rx) = tokio::sync::mpsc::unbounded_channel();
    let scheduler = tokio::spawn(AppScheduler::new(service, command_rx, update_tx).run());

    command_tx.send(AppCommand::Refresh).unwrap();
    command_tx.send(AppCommand::Refresh).unwrap();

    let deadline = Instant::now() + StdDuration::from_secs(3);
    while api.list_calls.load(Ordering::SeqCst) < 2 && Instant::now() < deadline {
        tokio::time::sleep(StdDuration::from_millis(10)).await;
    }
    tokio::time::sleep(StdDuration::from_millis(150)).await;

    assert!(
        api.list_calls.load(Ordering::SeqCst) >= 2,
        "the scheduler should execute the queued refresh commands"
    );
    assert_eq!(
        api.max_concurrent_list_calls.load(Ordering::SeqCst),
        1,
        "dashboard cycles must never overlap"
    );
    assert!(
        api.policy_calls.load(Ordering::SeqCst) > 0,
        "backup refresh must be scheduled"
    );

    scheduler.abort();
    drop(command_tx);
}
