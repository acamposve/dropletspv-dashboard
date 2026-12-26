use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::header::HeaderMap;
use time::OffsetDateTime;

/// Retry and backoff settings for read-only DigitalOcean requests.
#[derive(Debug, Clone)]
pub struct RetryPolicy {
    pub max_attempts: u32,
    pub base_delay: Duration,
    pub max_delay: Duration,
    pub jitter_percent: u8,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 4,
            base_delay: Duration::from_millis(500),
            max_delay: Duration::from_secs(120),
            jitter_percent: 20,
        }
    }
}

impl RetryPolicy {
    /// Computes the exponential backoff for a failed one-based attempt.
    pub fn backoff(&self, failed_attempt: u32) -> Duration {
        let exponent = failed_attempt.saturating_sub(1).min(31);
        let multiplier = 1u32 << exponent;
        let base = self
            .base_delay
            .checked_mul(multiplier)
            .unwrap_or(self.max_delay)
            .min(self.max_delay);

        if self.jitter_percent == 0 {
            return base;
        }

        let percent = f64::from(self.jitter_percent.min(100)) / 100.0;
        let factor = 1.0 + (fastrand::f64() * 2.0 - 1.0) * percent;
        Duration::from_secs_f64((base.as_secs_f64() * factor).max(0.0)).min(self.max_delay)
    }
}

/// Parses `Retry-After` seconds or an HTTP-date into a relative duration.
pub fn retry_after(headers: &HeaderMap, now: OffsetDateTime) -> Option<Duration> {
    let value = header_text(headers, "retry-after")?;
    parse_retry_after_value(value, now)
}

/// Parses a relative `Retry-After` value using the supplied current instant.
pub fn parse_retry_after_value(value: &str, now: OffsetDateTime) -> Option<Duration> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }

    if let Ok(seconds) = value.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }

    let parsed = httpdate::parse_http_date(value).ok()?;
    let target = system_time_to_utc(parsed)?;
    Some(until(target, now))
}

/// Parses the epoch-based `ratelimit-reset` header into a relative duration.
pub fn rate_limit_reset(headers: &HeaderMap, now: OffsetDateTime) -> Option<Duration> {
    let value = header_text(headers, "ratelimit-reset")?;
    let reset = value.trim().parse::<i64>().ok()?;
    let reset_at = OffsetDateTime::from_unix_timestamp(reset).ok()?;
    Some(until(reset_at, now))
}

/// Chooses `Retry-After` first, then `ratelimit-reset`.
pub fn server_retry_delay(headers: &HeaderMap, now: OffsetDateTime) -> Option<Duration> {
    retry_after(headers, now).or_else(|| rate_limit_reset(headers, now))
}

fn header_text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

fn system_time_to_utc(time: SystemTime) -> Option<OffsetDateTime> {
    let duration = time.duration_since(UNIX_EPOCH).ok()?;
    let seconds = i64::try_from(duration.as_secs()).ok()?;
    OffsetDateTime::from_unix_timestamp(seconds).ok()
}

fn until(target: OffsetDateTime, now: OffsetDateTime) -> Duration {
    let delta = target - now;
    if delta.is_negative() {
        return Duration::ZERO;
    }

    let nanoseconds = u64::try_from(delta.whole_nanoseconds()).unwrap_or(u64::MAX);
    Duration::from_nanos(nanoseconds)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use reqwest::header::{HeaderMap, HeaderValue};
    use time::Duration as TimeDuration;

    use super::*;

    fn now() -> OffsetDateTime {
        OffsetDateTime::UNIX_EPOCH + TimeDuration::seconds(1_700_000_000)
    }

    fn headers(name: &'static str, value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(name, HeaderValue::from_str(value).unwrap());
        headers
    }

    #[test]
    fn exponential_backoff_matches_the_spec() {
        let policy = RetryPolicy {
            max_attempts: 4,
            base_delay: Duration::from_millis(500),
            max_delay: Duration::from_secs(120),
            jitter_percent: 0,
        };

        assert_eq!(policy.backoff(1), Duration::from_millis(500));
        assert_eq!(policy.backoff(2), Duration::from_secs(1));
        assert_eq!(policy.backoff(3), Duration::from_secs(2));
        assert_eq!(policy.backoff(4), Duration::from_secs(4));
    }

    #[test]
    fn jitter_stays_inside_the_configured_percentage() {
        let policy = RetryPolicy {
            jitter_percent: 20,
            ..RetryPolicy::default()
        };

        for _ in 0..100 {
            let delay = policy.backoff(1).as_secs_f64();
            assert!((0.4..=0.6).contains(&delay), "delay was {delay}");
        }
    }

    #[test]
    fn parses_retry_after_seconds_and_http_date() {
        assert_eq!(
            retry_after(&headers("retry-after", "7"), now()),
            Some(Duration::from_secs(7))
        );

        let target =
            SystemTime::UNIX_EPOCH + Duration::from_secs((now().unix_timestamp() + 5) as u64);
        let date = httpdate::fmt_http_date(target);
        assert_eq!(
            retry_after(&headers("retry-after", &date), now()),
            Some(Duration::from_secs(5))
        );

        let past =
            SystemTime::UNIX_EPOCH + Duration::from_secs((now().unix_timestamp() - 5) as u64);
        let past = httpdate::fmt_http_date(past);
        assert_eq!(
            retry_after(&headers("retry-after", &past), now()),
            Some(Duration::ZERO)
        );
    }

    #[test]
    fn parses_ratelimit_reset_and_prefers_retry_after() {
        let reset = headers(
            "ratelimit-reset",
            &(now().unix_timestamp() + 10).to_string(),
        );
        assert_eq!(
            rate_limit_reset(&reset, now()),
            Some(Duration::from_secs(10))
        );
        assert_eq!(
            server_retry_delay(&reset, now()),
            Some(Duration::from_secs(10))
        );

        let mut both = reset;
        both.insert("retry-after", HeaderValue::from_static("3"));
        assert_eq!(
            server_retry_delay(&both, now()),
            Some(Duration::from_secs(3))
        );
    }
}
