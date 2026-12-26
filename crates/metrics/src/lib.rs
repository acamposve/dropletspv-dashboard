//! Pure normalization of DigitalOcean Monitoring API series.
//!
//! This crate performs no network, storage or UI access. The adapter fetches
//! the raw responses and supplies the observation time; these functions only
//! validate and combine series into a `DropletMetricsSnapshot`.

mod cpu;
mod disk;
mod load;
mod memory;
mod normalize;
mod series;
#[cfg(test)]
mod test_support;
mod window;

pub use normalize::{MetricWarning, MonitoringBundle, NormalizedMetrics, normalize};
pub use series::{MetricSeries, MetricValue, MonitoringData, MonitoringResponse};
pub use window::{DEFAULT_MONITORING_WINDOW, MonitoringWindow};
