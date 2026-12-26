use time::{Duration, OffsetDateTime};

/// Default trailing Monitoring window requested for every probe.
pub const DEFAULT_MONITORING_WINDOW: Duration = Duration::minutes(5);

/// Inclusive time window used for Monitoring queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitoringWindow {
    pub start: OffsetDateTime,
    pub end: OffsetDateTime,
}

impl MonitoringWindow {
    /// Builds a window ending at `now` and starting `duration` earlier.
    pub fn trailing(now: OffsetDateTime, duration: Duration) -> Self {
        Self {
            start: now - duration,
            end: now,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailing_window_uses_five_minutes_by_default() {
        let now = OffsetDateTime::UNIX_EPOCH + Duration::hours(1);
        let window = MonitoringWindow::trailing(now, DEFAULT_MONITORING_WINDOW);

        assert_eq!(window.end, now);
        assert_eq!(window.start, now - Duration::minutes(5));
    }
}
