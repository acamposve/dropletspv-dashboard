use dropletspv_domain::DropletId;

use crate::series::MonitoringResponse;

/// Computes memory utilization from total and available bytes at the latest
/// common timestamp. Returns `None` when either series is missing, the total
/// is zero, or the percentage is outside `0..=100`.
pub fn compute_percent(
    total: &MonitoringResponse,
    available: &MonitoringResponse,
    host_id: DropletId,
) -> Option<f64> {
    if !total.is_success() || !available.is_success() {
        return None;
    }

    let host = host_id.0.to_string();
    let total_values = total
        .data
        .result
        .iter()
        .find(|series| series.host_id() == Some(host.as_str()))?
        .parsed_values();
    let available_values = available
        .data
        .result
        .iter()
        .find(|series| series.host_id() == Some(host.as_str()))?
        .parsed_values();

    let timestamp = total_values
        .keys()
        .filter(|timestamp| available_values.contains_key(timestamp))
        .copied()
        .max()?;
    let total_bytes = *total_values.get(&timestamp)?;
    let available_bytes = *available_values.get(&timestamp)?;
    if total_bytes <= 0.0 {
        return None;
    }

    let percent = 100.0 * (total_bytes - available_bytes) / total_bytes;
    (percent.is_finite() && (0.0..=100.0).contains(&percent)).then_some(percent)
}

#[cfg(test)]
mod tests {
    use dropletspv_domain::DropletId;

    use super::*;
    use crate::test_support::{response, series};

    fn memory(label: &str, values: &[(i64, f64)]) -> MonitoringResponse {
        response(vec![series(&[("host_id", "42"), ("kind", label)], values)])
    }

    #[test]
    fn computes_percent_at_the_latest_common_timestamp() {
        let total = memory("total", &[(100, 1000.0), (200, 1200.0)]);
        let available = memory("available", &[(100, 300.0), (200, 300.0)]);

        let percent = compute_percent(&total, &available, DropletId(42)).unwrap();
        assert!((percent - 75.0).abs() < f64::EPSILON);
    }

    #[test]
    fn missing_series_or_common_timestamp_returns_none() {
        let total = memory("total", &[(100, 1000.0)]);
        let available = memory("available", &[(200, 300.0)]);
        assert_eq!(compute_percent(&total, &available, DropletId(42)), None);

        let empty = response(vec![]);
        assert_eq!(compute_percent(&total, &empty, DropletId(42)), None);
    }

    #[test]
    fn zero_total_and_invalid_percentage_return_none() {
        let total = memory("total", &[(100, 0.0)]);
        let available = memory("available", &[(100, 0.0)]);
        assert_eq!(compute_percent(&total, &available, DropletId(42)), None);

        let total = memory("total", &[(100, 1000.0)]);
        let available = memory("available", &[(100, 1200.0)]);
        assert_eq!(compute_percent(&total, &available, DropletId(42)), None);
    }

    #[test]
    fn host_mismatch_and_unsuccessful_status_return_none() {
        let total = memory("total", &[(100, 1000.0)]);
        let available = memory("available", &[(100, 300.0)]);
        assert_eq!(compute_percent(&total, &available, DropletId(7)), None);

        let mut total = total;
        total.status = "error".to_owned();
        assert_eq!(compute_percent(&total, &available, DropletId(42)), None);
    }
}
