use dropletspv_domain::{DropletId, LoadAverage};

use crate::series::MonitoringResponse;

fn latest_for_host(response: &MonitoringResponse, host_id: DropletId) -> Option<f64> {
    if !response.is_success() {
        return None;
    }

    let host = host_id.0.to_string();
    response
        .data
        .result
        .iter()
        .find(|series| series.host_id() == Some(host.as_str()))?
        .latest()
        .map(|(_, value)| value)
}

/// Builds load averages only when all three series have a usable value.
pub fn compute(
    load_1: &MonitoringResponse,
    load_5: &MonitoringResponse,
    load_15: &MonitoringResponse,
    host_id: DropletId,
) -> Option<LoadAverage> {
    let load = LoadAverage {
        one: latest_for_host(load_1, host_id)?,
        five: latest_for_host(load_5, host_id)?,
        fifteen: latest_for_host(load_15, host_id)?,
    };
    load.validate().ok()?;
    Some(load)
}

#[cfg(test)]
mod tests {
    use dropletspv_domain::DropletId;

    use super::*;
    use crate::test_support::{response, series};

    fn load(values: &[(i64, f64)]) -> MonitoringResponse {
        response(vec![series(&[("host_id", "42")], values)])
    }

    #[test]
    fn uses_the_latest_value_of_each_series() {
        let result = compute(
            &load(&[(100, 0.1), (200, 0.2)]),
            &load(&[(100, 0.3), (200, 0.4)]),
            &load(&[(100, 0.5), (200, 0.6)]),
            DropletId(42),
        )
        .unwrap();

        assert_eq!(result.one, 0.2);
        assert_eq!(result.five, 0.4);
        assert_eq!(result.fifteen, 0.6);
    }

    #[test]
    fn missing_or_negative_series_return_none() {
        let present = load(&[(100, 0.2)]);
        let missing = response(vec![]);
        assert_eq!(compute(&present, &missing, &present, DropletId(42)), None);

        let negative = load(&[(100, -0.2)]);
        assert_eq!(compute(&present, &present, &negative, DropletId(42)), None);

        let other_host = response(vec![series(&[("host_id", "7")], &[(100, 0.2)])]);
        assert_eq!(
            compute(&other_host, &present, &present, DropletId(42)),
            None
        );
    }
}
