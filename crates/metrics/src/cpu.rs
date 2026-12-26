use dropletspv_domain::DropletId;

use crate::series::MonitoringResponse;

const REQUIRED_MODES: [&str; 8] = [
    "idle", "iowait", "irq", "nice", "softirq", "steal", "system", "user",
];

/// Computes CPU utilization from the last two common counter timestamps.
///
/// Returns `None` when the response was not successful, any required mode is
/// missing, fewer than two common timestamps exist, a counter decreased, or
/// the result is outside `0..=100`.
pub fn compute_percent(response: &MonitoringResponse, host_id: DropletId) -> Option<f64> {
    if !response.is_success() {
        return None;
    }

    let host = host_id.0.to_string();
    let mut counters = Vec::with_capacity(REQUIRED_MODES.len());
    for mode in REQUIRED_MODES {
        let series = response.data.result.iter().find(|series| {
            series.host_id() == Some(host.as_str()) && series.label("mode") == Some(mode)
        })?;
        counters.push(series.parsed_values());
    }

    let first = counters.first()?;
    let mut common = first
        .keys()
        .copied()
        .filter(|timestamp| {
            counters[1..]
                .iter()
                .all(|counter| counter.contains_key(timestamp))
        })
        .collect::<Vec<_>>();
    common.sort_unstable();
    if common.len() < 2 {
        return None;
    }

    let t1 = common[common.len() - 2];
    let t2 = common[common.len() - 1];
    let mut total_delta = 0.0;
    let mut idle_delta = 0.0;

    for (mode, counter) in REQUIRED_MODES.iter().zip(counters.iter()) {
        let delta = counter.get(&t2)? - counter.get(&t1)?;
        if !delta.is_finite() || delta < 0.0 {
            return None;
        }
        if *mode == "idle" {
            idle_delta = delta;
        }
        total_delta += delta;
    }

    if !total_delta.is_finite() || total_delta <= 0.0 {
        return None;
    }

    let percent = 100.0 * (total_delta - idle_delta) / total_delta;
    (percent.is_finite() && (0.0..=100.0).contains(&percent)).then_some(percent)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::series::{MetricSeries, MetricValue, MonitoringData};

    fn cpu_response(overrides: &[(&str, Vec<MetricValue>)]) -> MonitoringResponse {
        let host = "42";
        let modes = [
            ("idle", vec![0.0, 10.0]),
            ("iowait", vec![0.0, 0.0]),
            ("irq", vec![0.0, 0.0]),
            ("nice", vec![0.0, 0.0]),
            ("softirq", vec![0.0, 0.0]),
            ("steal", vec![0.0, 0.0]),
            ("system", vec![0.0, 0.0]),
            ("user", vec![0.0, 10.0]),
        ];
        let result = modes
            .into_iter()
            .map(|(mode, default_values)| {
                let values = overrides
                    .iter()
                    .find(|(name, _)| *name == mode)
                    .map(|(_, values)| values.clone())
                    .unwrap_or_else(|| {
                        default_values
                            .into_iter()
                            .map(MetricValue::Number)
                            .collect()
                    });
                MetricSeries {
                    metric: HashMap::from([
                        ("host_id".to_owned(), host.to_owned()),
                        ("mode".to_owned(), mode.to_owned()),
                    ]),
                    values: values
                        .into_iter()
                        .enumerate()
                        .map(|(index, value)| (100 + index as i64 * 100, value))
                        .collect(),
                }
            })
            .collect();

        MonitoringResponse {
            data: MonitoringData {
                result,
                result_type: "matrix".to_owned(),
            },
            status: "success".to_owned(),
        }
    }

    #[test]
    fn computes_cpu_percent_from_the_last_two_common_timestamps() {
        let response = cpu_response(&[]);
        let percent = compute_percent(&response, DropletId(42)).unwrap();
        assert!((percent - 50.0).abs() < f64::EPSILON);
    }

    #[test]
    fn ignores_series_for_other_hosts() {
        let mut response = cpu_response(&[]);
        for series in &mut response.data.result {
            series.metric.insert("host_id".to_owned(), "99".to_owned());
        }

        assert_eq!(compute_percent(&response, DropletId(42)), None);
    }

    #[test]
    fn missing_mode_or_common_window_returns_none() {
        let mut response = cpu_response(&[]);
        response
            .data
            .result
            .retain(|series| series.label("mode") != Some("irq"));
        assert_eq!(compute_percent(&response, DropletId(42)), None);

        let response = cpu_response(&[(
            "user",
            vec![MetricValue::Number(1.0), MetricValue::Number(2.0)],
        )]);
        // The user series has values at 100 and 200; the other modes have 100,
        // 200 and 300, so two common timestamps still exist.
        assert!(compute_percent(&response, DropletId(42)).is_some());
    }

    #[test]
    fn negative_counter_delta_returns_none() {
        let response = cpu_response(&[(
            "user",
            vec![MetricValue::Number(10.0), MetricValue::Number(5.0)],
        )]);

        assert_eq!(compute_percent(&response, DropletId(42)), None);
    }

    #[test]
    fn fewer_than_two_common_timestamps_returns_none() {
        let response = cpu_response(&[("idle", vec![MetricValue::Number(0.0)])]);

        assert_eq!(compute_percent(&response, DropletId(42)), None);
    }

    #[test]
    fn unsuccessful_status_and_missing_modes_return_none() {
        let mut response = cpu_response(&[]);
        response.status = "error".to_owned();
        assert_eq!(compute_percent(&response, DropletId(42)), None);

        let mut response = cpu_response(&[]);
        response.data.result.clear();
        assert_eq!(compute_percent(&response, DropletId(42)), None);
    }
}
