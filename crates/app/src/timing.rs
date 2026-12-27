use std::time::Duration as StdDuration;

use time::Duration as TimeDuration;

/// Backups and backup policies refresh interval.
pub const BACKUP_REFRESH_INTERVAL: TimeDuration = TimeDuration::minutes(15);

/// Creation catalogs refresh interval.
pub const CATALOG_REFRESH_INTERVAL: TimeDuration = TimeDuration::hours(6);

/// `stale_after = max(2 × poll_interval, 120 s)`.
pub fn stale_after_for(poll_interval: TimeDuration) -> TimeDuration {
    let doubled = poll_interval * 2;
    if doubled > TimeDuration::seconds(120) {
        doubled
    } else {
        TimeDuration::seconds(120)
    }
}

/// Timing policy for the app scheduler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SchedulerTiming {
    pub poll_interval: StdDuration,
    pub backup_interval: StdDuration,
    pub catalog_interval: StdDuration,
    pub stale_after: StdDuration,
    pub max_backoff: StdDuration,
}

impl SchedulerTiming {
    /// Builds timing from the validated poll interval.
    pub fn from_poll_interval(poll_interval: TimeDuration) -> Self {
        let poll_seconds = poll_interval.whole_seconds().max(1);
        let poll_interval = StdDuration::from_secs(poll_seconds as u64);
        let stale_seconds = stale_after_for(TimeDuration::seconds(poll_seconds))
            .whole_seconds()
            .max(120);
        let backup_interval =
            StdDuration::from_secs(BACKUP_REFRESH_INTERVAL.whole_seconds().max(60) as u64);
        let catalog_interval =
            StdDuration::from_secs(CATALOG_REFRESH_INTERVAL.whole_seconds().max(60) as u64);
        let max_backoff = StdDuration::from_secs(15 * 60).max(poll_interval);

        Self {
            poll_interval,
            backup_interval,
            catalog_interval,
            stale_after: StdDuration::from_secs(stale_seconds as u64),
            max_backoff,
        }
    }

    /// Exponential backoff with a cap.
    pub fn backoff_delay(&self, failures: u32) -> StdDuration {
        let exponent = failures.min(6);
        let factor = 1u32 << exponent;
        self.poll_interval
            .saturating_mul(factor)
            .min(self.max_backoff)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_after_uses_the_maximum_rule() {
        assert_eq!(
            stale_after_for(TimeDuration::seconds(60)),
            TimeDuration::seconds(120)
        );
        assert_eq!(
            stale_after_for(TimeDuration::seconds(120)),
            TimeDuration::seconds(240)
        );
        assert_eq!(
            stale_after_for(TimeDuration::seconds(30)),
            TimeDuration::seconds(120)
        );
    }

    #[test]
    fn timing_derives_backup_and_backoff_values() {
        let timing = SchedulerTiming::from_poll_interval(TimeDuration::seconds(60));

        assert_eq!(timing.poll_interval, StdDuration::from_secs(60));
        assert_eq!(timing.backup_interval, StdDuration::from_secs(900));
        assert_eq!(timing.catalog_interval, StdDuration::from_secs(6 * 3600));
        assert_eq!(timing.stale_after, StdDuration::from_secs(120));
        assert_eq!(timing.backoff_delay(0), StdDuration::from_secs(60));
        assert_eq!(timing.backoff_delay(1), StdDuration::from_secs(120));
        assert_eq!(timing.backoff_delay(2), StdDuration::from_secs(240));
        assert_eq!(timing.backoff_delay(20), StdDuration::from_secs(900));
    }

    #[test]
    fn large_poll_intervals_keep_a_sensible_backoff_cap() {
        let timing = SchedulerTiming::from_poll_interval(TimeDuration::minutes(20));
        assert_eq!(timing.max_backoff, StdDuration::from_secs(20 * 60));
        assert_eq!(timing.backoff_delay(1), StdDuration::from_secs(20 * 60));
    }
}
