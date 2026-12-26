use dropletspv_domain::DropletId;

use crate::series::MonitoringResponse;

/// Computes root filesystem utilization from the largest root size series.
///
/// The free and size series are paired by their label map when possible, with a
/// fallback to any root series for the same host.
pub fn compute_percent(
    free: &MonitoringResponse,
    size: &MonitoringResponse,
    host_id: DropletId,
) -> Option<f64> {
    if !free.is_success() || !size.is_success() {
        return None;
    }

    let host = host_id.0.to_string();
    let root_size = size
        .data
        .result
        .iter()
        .filter(|series| {
            series.host_id() == Some(host.as_str()) && series.label("mountpoint") == Some("/")
        })
        .filter_map(|series| series.latest().map(|(_, value)| (series, value)))
        .max_by(|left, right| left.1.total_cmp(&right.1))?;
    let (chosen_size, size_bytes) = root_size;

    let root_free = free
        .data
        .result
        .iter()
        .find(|series| {
            series.host_id() == Some(host.as_str())
                && series.label("mountpoint") == Some("/")
                && series.metric == chosen_size.metric
        })
        .or_else(|| {
            free.data.result.iter().find(|series| {
                series.host_id() == Some(host.as_str()) && series.label("mountpoint") == Some("/")
            })
        })?;
    let (_, free_bytes) = root_free.latest()?;

    if size_bytes <= 0.0 {
        return None;
    }

    let percent = 100.0 * (size_bytes - free_bytes) / size_bytes;
    (percent.is_finite() && (0.0..=100.0).contains(&percent)).then_some(percent)
}

#[cfg(test)]
mod tests {
    use dropletspv_domain::DropletId;

    use super::*;
    use crate::test_support::{response, series};

    fn filesystem(labels: &[(&str, &str)], values: &[(i64, f64)]) -> MonitoringResponse {
        response(vec![series(labels, values)])
    }

    #[test]
    fn computes_root_filesystem_percent() {
        let free = filesystem(
            &[("host_id", "42"), ("mountpoint", "/"), ("fstype", "ext4")],
            &[(100, 25.0)],
        );
        let size = filesystem(
            &[("host_id", "42"), ("mountpoint", "/"), ("fstype", "ext4")],
            &[(100, 100.0)],
        );

        let percent = compute_percent(&free, &size, DropletId(42)).unwrap();
        assert!((percent - 75.0).abs() < f64::EPSILON);
    }

    #[test]
    fn chooses_the_largest_root_size_and_matches_labels() {
        let free = response(vec![
            series(
                &[("host_id", "42"), ("mountpoint", "/"), ("fstype", "ext4")],
                &[(100, 25.0)],
            ),
            series(
                &[("host_id", "42"), ("mountpoint", "/"), ("fstype", "xfs")],
                &[(100, 50.0)],
            ),
        ]);
        let size = response(vec![
            series(
                &[("host_id", "42"), ("mountpoint", "/"), ("fstype", "ext4")],
                &[(100, 100.0)],
            ),
            series(
                &[("host_id", "42"), ("mountpoint", "/"), ("fstype", "xfs")],
                &[(100, 200.0)],
            ),
        ]);

        let percent = compute_percent(&free, &size, DropletId(42)).unwrap();
        assert!((percent - 75.0).abs() < f64::EPSILON);
    }

    #[test]
    fn missing_root_zero_size_and_host_mismatch_return_none() {
        let free = filesystem(
            &[
                ("host_id", "42"),
                ("mountpoint", "/mnt"),
                ("fstype", "ext4"),
            ],
            &[(100, 25.0)],
        );
        let size = filesystem(
            &[
                ("host_id", "42"),
                ("mountpoint", "/mnt"),
                ("fstype", "ext4"),
            ],
            &[(100, 100.0)],
        );
        assert_eq!(compute_percent(&free, &size, DropletId(42)), None);

        let size = filesystem(
            &[("host_id", "42"), ("mountpoint", "/"), ("fstype", "ext4")],
            &[(100, 0.0)],
        );
        let free = filesystem(
            &[("host_id", "42"), ("mountpoint", "/"), ("fstype", "ext4")],
            &[(100, 0.0)],
        );
        assert_eq!(compute_percent(&free, &size, DropletId(42)), None);

        let size = filesystem(
            &[("host_id", "7"), ("mountpoint", "/"), ("fstype", "ext4")],
            &[(100, 100.0)],
        );
        let free = filesystem(
            &[("host_id", "7"), ("mountpoint", "/"), ("fstype", "ext4")],
            &[(100, 25.0)],
        );
        assert_eq!(compute_percent(&free, &size, DropletId(42)), None);
    }

    #[test]
    fn unsuccessful_status_returns_none() {
        let free = filesystem(
            &[("host_id", "42"), ("mountpoint", "/"), ("fstype", "ext4")],
            &[(100, 25.0)],
        );
        let size = filesystem(
            &[("host_id", "42"), ("mountpoint", "/"), ("fstype", "ext4")],
            &[(100, 100.0)],
        )
        .with_status("error");
        assert_eq!(compute_percent(&free, &size, DropletId(42)), None);
    }

    trait WithStatus {
        fn with_status(self, status: &str) -> Self;
    }

    impl WithStatus for MonitoringResponse {
        fn with_status(mut self, status: &str) -> Self {
            self.status = status.to_owned();
            self
        }
    }
}
