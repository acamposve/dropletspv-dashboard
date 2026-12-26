use dropletspv_domain::{Backup, BackupPolicy, BackupStatus, Snapshot};
use time::{Duration, OffsetDateTime};

/// Computes backup health from the policy, the backup list and the current time.
///
/// `backups` is `None` when the backup endpoint failed; in that case the status
/// is `Unknown` unless the policy explicitly says backups are disabled. The
/// next-backup window is enough to classify the state once it is known.
pub fn compute_backup_status(
    policy: Option<&BackupPolicy>,
    backups: Option<&[Backup]>,
    now: OffsetDateTime,
    grace: Duration,
) -> BackupStatus {
    let Some(policy) = policy else {
        return BackupStatus::Unknown;
    };

    if !policy.backup_enabled {
        return BackupStatus::Disabled;
    }

    let Some(window) = &policy.next_backup_window else {
        return BackupStatus::Unknown;
    };

    let Some(backups) = backups else {
        return BackupStatus::Unknown;
    };

    if now > window.end + grace {
        BackupStatus::Overdue
    } else if backups.is_empty() {
        BackupStatus::Pending
    } else {
        BackupStatus::Current
    }
}

/// Most recent backup creation instant.
pub fn latest_backup_at(backups: &[Backup]) -> Option<OffsetDateTime> {
    backups.iter().map(|backup| backup.created_at).max()
}

/// Most recent snapshot creation instant.
pub fn latest_snapshot_at(snapshots: &[Snapshot]) -> Option<OffsetDateTime> {
    snapshots.iter().map(|snapshot| snapshot.created_at).max()
}

#[cfg(test)]
mod tests {
    use time::{Duration, OffsetDateTime};

    use super::*;
    use dropletspv_domain::BackupWindow;

    fn now() -> OffsetDateTime {
        OffsetDateTime::UNIX_EPOCH + Duration::days(20)
    }

    fn window(end: OffsetDateTime) -> BackupWindow {
        BackupWindow {
            start: end - Duration::hours(1),
            end,
        }
    }

    fn policy(enabled: bool, next: Option<BackupWindow>) -> BackupPolicy {
        BackupPolicy {
            backup_enabled: enabled,
            plan: None,
            next_backup_window: next,
        }
    }

    fn backup_at(at: OffsetDateTime) -> Backup {
        Backup {
            id: 1,
            name: Some("weekly".to_owned()),
            created_at: at,
        }
    }

    #[test]
    fn missing_policy_is_unknown() {
        assert_eq!(
            compute_backup_status(None, Some(&[]), now(), Duration::hours(6)),
            BackupStatus::Unknown
        );
    }

    #[test]
    fn disabled_policy_wins_even_without_backups() {
        let policy = policy(false, None);
        assert_eq!(
            compute_backup_status(Some(&policy), None, now(), Duration::hours(6)),
            BackupStatus::Disabled
        );
    }

    #[test]
    fn missing_window_is_unknown() {
        let policy = policy(true, None);
        assert_eq!(
            compute_backup_status(Some(&policy), Some(&[]), now(), Duration::hours(6)),
            BackupStatus::Unknown
        );
    }

    #[test]
    fn pending_and_current_inside_the_window_and_grace() {
        let end = now() + Duration::hours(1);
        let policy = policy(true, Some(window(end)));

        assert_eq!(
            compute_backup_status(Some(&policy), Some(&[]), now(), Duration::hours(6)),
            BackupStatus::Pending
        );
        assert_eq!(
            compute_backup_status(
                Some(&policy),
                Some(&[backup_at(now() - Duration::days(1))]),
                now(),
                Duration::hours(6)
            ),
            BackupStatus::Current
        );
    }

    #[test]
    fn boundary_at_end_plus_grace_is_not_overdue() {
        let end = now() - Duration::hours(6);
        let policy = policy(true, Some(window(end)));

        assert_eq!(
            compute_backup_status(Some(&policy), Some(&[]), now(), Duration::hours(6)),
            BackupStatus::Pending
        );
    }

    #[test]
    fn overdue_when_grace_has_expired() {
        let end = now() - Duration::hours(6) - Duration::seconds(1);
        let policy = policy(true, Some(window(end)));

        assert_eq!(
            compute_backup_status(Some(&policy), Some(&[]), now(), Duration::hours(6)),
            BackupStatus::Overdue
        );
        assert_eq!(
            compute_backup_status(
                Some(&policy),
                Some(&[backup_at(now() - Duration::days(1))]),
                now(),
                Duration::hours(6)
            ),
            BackupStatus::Overdue
        );
    }

    #[test]
    fn latest_helpers_choose_the_newest_item() {
        let old = backup_at(now() - Duration::days(2));
        let new = backup_at(now() - Duration::days(1));
        assert_eq!(latest_backup_at(&[old, new.clone()]), Some(new.created_at));

        let snapshot_old = Snapshot {
            id: 1,
            name: "old".to_owned(),
            created_at: now() - Duration::days(2),
        };
        let snapshot_new = Snapshot {
            id: 2,
            name: "new".to_owned(),
            created_at: now() - Duration::days(1),
        };
        assert_eq!(
            latest_snapshot_at(&[snapshot_old, snapshot_new]),
            Some(now() - Duration::days(1))
        );
    }
}
