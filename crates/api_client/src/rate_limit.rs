use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use dropletspv_domain::Clock;
use reqwest::header::HeaderMap;
use time::OffsetDateTime;

/// Shared rate-limit gate fed by `ratelimit-remaining` and `ratelimit-reset`.
#[derive(Debug, Default)]
pub(crate) struct RateLimiter {
    blocked_until: Mutex<Option<OffsetDateTime>>,
}

impl RateLimiter {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Updates the gate from response headers.
    pub(crate) fn observe(&self, headers: &HeaderMap) {
        let Some(remaining) = header_u64(headers, "ratelimit-remaining") else {
            return;
        };
        if remaining != 0 {
            return;
        }

        let Some(reset) = header_i64(headers, "ratelimit-reset") else {
            return;
        };
        let Ok(reset_at) = OffsetDateTime::from_unix_timestamp(reset) else {
            return;
        };

        let mut blocked = self
            .blocked_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if blocked.is_none_or(|current| reset_at > current) {
            *blocked = Some(reset_at);
        }
    }

    /// Waits until the current rate-limit window has reset.
    pub(crate) async fn wait(&self, clock: &dyn Clock) {
        let blocked_until = *self
            .blocked_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(blocked_until) = blocked_until else {
            return;
        };

        let delta = blocked_until - clock.now();
        if delta.is_positive() {
            tokio::time::sleep(to_std_duration(delta)).await;
        }
    }
}

fn header_u64(headers: &HeaderMap, name: &str) -> Option<u64> {
    headers.get(name)?.to_str().ok()?.trim().parse().ok()
}

fn header_i64(headers: &HeaderMap, name: &str) -> Option<i64> {
    headers.get(name)?.to_str().ok()?.trim().parse().ok()
}

fn to_std_duration(duration: time::Duration) -> Duration {
    let nanoseconds = u64::try_from(duration.whole_nanoseconds()).unwrap_or(u64::MAX);
    Duration::from_nanos(nanoseconds)
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use dropletspv_domain::SystemClock;
    use reqwest::header::HeaderValue;
    use time::Duration as TimeDuration;

    use super::*;

    fn headers(remaining: &str, reset: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            "ratelimit-remaining",
            HeaderValue::from_str(remaining).unwrap(),
        );
        headers.insert("ratelimit-reset", HeaderValue::from_str(reset).unwrap());
        headers
    }

    #[test]
    fn zero_remaining_blocks_until_reset() {
        let limiter = RateLimiter::new();
        let reset = OffsetDateTime::UNIX_EPOCH + TimeDuration::seconds(1_700_000_600);
        limiter.observe(&headers("0", &reset.unix_timestamp().to_string()));

        let blocked = *limiter
            .blocked_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        assert_eq!(blocked, Some(reset));
    }

    #[test]
    fn positive_remaining_does_not_block() {
        let limiter = RateLimiter::new();
        limiter.observe(&headers(
            "5",
            &(OffsetDateTime::UNIX_EPOCH + TimeDuration::seconds(10))
                .unix_timestamp()
                .to_string(),
        ));

        let blocked = *limiter
            .blocked_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        assert_eq!(blocked, None);
    }

    #[test]
    fn missing_headers_do_not_block() {
        let limiter = RateLimiter::new();
        limiter.observe(&HeaderMap::new());

        let blocked = *limiter
            .blocked_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        assert_eq!(blocked, None);
    }

    #[tokio::test]
    async fn waits_until_reset_when_remaining_reaches_zero() {
        let limiter = RateLimiter::new();
        let reset = OffsetDateTime::now_utc() + TimeDuration::seconds(2);
        limiter.observe(&headers("0", &reset.unix_timestamp().to_string()));

        let started = Instant::now();
        limiter.wait(&SystemClock).await;

        assert!(started.elapsed() >= Duration::from_millis(800));
    }
}
