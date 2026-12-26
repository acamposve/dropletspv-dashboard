use dropletspv_domain::{DropletId, DropletMetricsSnapshot, Staleness};
use time::OffsetDateTime;

use crate::series::MonitoringResponse;
use crate::{cpu, disk, load, memory};

/// All Monitoring responses needed to build one Droplet snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct MonitoringBundle {
    pub host_id: DropletId,
    pub cpu: MonitoringResponse,
    pub memory_total: MonitoringResponse,
    pub memory_available: MonitoringResponse,
    pub filesystem_free: MonitoringResponse,
    pub filesystem_size: MonitoringResponse,
    pub load_1: MonitoringResponse,
    pub load_5: MonitoringResponse,
    pub load_15: MonitoringResponse,
}

/// Non-sensitive diagnostics produced while normalizing telemetry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricWarning {
    CpuUnavailable,
    MemoryUnavailable,
    DiskUnavailable,
    LoadUnavailable,
    NoTelemetry,
}

/// Normalized snapshot plus diagnostics about unavailable families.
#[derive(Debug, Clone, PartialEq)]
pub struct NormalizedMetrics {
    pub snapshot: DropletMetricsSnapshot,
    pub warnings: Vec<MetricWarning>,
}

/// Normalizes a complete Monitoring bundle into the domain snapshot.
///
/// A successful read with at least one usable value is `Fresh` even when other
/// families are missing. A successful read with no usable values is
/// `Unavailable`, never `Fresh` with invented zeroes.
pub fn normalize(bundle: &MonitoringBundle, fetched_at: OffsetDateTime) -> NormalizedMetrics {
    let cpu_percent = cpu::compute_percent(&bundle.cpu, bundle.host_id);
    let memory_percent = memory::compute_percent(
        &bundle.memory_total,
        &bundle.memory_available,
        bundle.host_id,
    );
    let disk_percent = disk::compute_percent(
        &bundle.filesystem_free,
        &bundle.filesystem_size,
        bundle.host_id,
    );
    let load_avg = load::compute(
        &bundle.load_1,
        &bundle.load_5,
        &bundle.load_15,
        bundle.host_id,
    );

    let has_data = cpu_percent.is_some()
        || memory_percent.is_some()
        || disk_percent.is_some()
        || load_avg.is_some();
    let staleness = if has_data {
        Staleness::Fresh
    } else {
        Staleness::Unavailable
    };

    let mut warnings = Vec::new();
    if has_data {
        if cpu_percent.is_none() {
            warnings.push(MetricWarning::CpuUnavailable);
        }
        if memory_percent.is_none() {
            warnings.push(MetricWarning::MemoryUnavailable);
        }
        if disk_percent.is_none() {
            warnings.push(MetricWarning::DiskUnavailable);
        }
        if load_avg.is_none() {
            warnings.push(MetricWarning::LoadUnavailable);
        }
    } else {
        warnings.push(MetricWarning::NoTelemetry);
    }

    let snapshot = DropletMetricsSnapshot {
        cpu_percent,
        memory_percent,
        disk_percent,
        load_avg,
        fetched_at,
        staleness,
    };
    debug_assert!(snapshot.validate().is_ok());

    NormalizedMetrics { snapshot, warnings }
}

#[cfg(test)]
mod tests {
    use dropletspv_domain::Staleness;
    use time::OffsetDateTime;

    use super::*;
    use crate::test_support::{response, series};

    fn empty_bundle(host_id: u64) -> MonitoringBundle {
        MonitoringBundle {
            host_id: DropletId(host_id),
            cpu: response(vec![]),
            memory_total: response(vec![]),
            memory_available: response(vec![]),
            filesystem_free: response(vec![]),
            filesystem_size: response(vec![]),
            load_1: response(vec![]),
            load_5: response(vec![]),
            load_15: response(vec![]),
        }
    }

    #[test]
    fn empty_bundle_is_unavailable() {
        let result = normalize(&empty_bundle(42), OffsetDateTime::UNIX_EPOCH);

        assert_eq!(result.snapshot.staleness, Staleness::Unavailable);
        assert_eq!(result.warnings, vec![MetricWarning::NoTelemetry]);
    }

    #[test]
    fn partial_memory_is_fresh_with_warnings_for_other_families() {
        let mut bundle = empty_bundle(42);
        bundle.memory_total = response(vec![series(&[("host_id", "42")], &[(100, 1000.0)])]);
        bundle.memory_available = response(vec![series(&[("host_id", "42")], &[(100, 300.0)])]);

        let result = normalize(&bundle, OffsetDateTime::UNIX_EPOCH);

        assert_eq!(result.snapshot.staleness, Staleness::Fresh);
        assert_eq!(result.snapshot.memory_percent, Some(70.0));
        assert_eq!(result.snapshot.cpu_percent, None);
        assert_eq!(
            result.warnings,
            vec![
                MetricWarning::CpuUnavailable,
                MetricWarning::DiskUnavailable,
                MetricWarning::LoadUnavailable,
            ]
        );
    }
}
