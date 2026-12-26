use dropletspv_domain::{
    AlertLevel, AlertState, AppConfig, DropletId, DropletMetricsSnapshot, DropletSummary, Staleness,
};
use rust_decimal::Decimal;
use time::OffsetDateTime;

use crate::error::UserFacingError;

/// Read-only dashboard state rendered by the UI.
#[derive(Debug, Clone)]
pub struct DashboardViewModel {
    pub droplets: Vec<DropletView>,
    pub total_monthly_cost_usd: Decimal,
    pub overall_staleness: Staleness,
    pub last_success_at: Option<OffsetDateTime>,
    pub last_error: Option<UserFacingError>,
    pub token_configured: bool,
    pub writes_enabled: bool,
    /// Current settings, including values changed from the preferences view.
    pub config: AppConfig,
}

/// One Droplet plus the latest telemetry and alert states.
#[derive(Debug, Clone)]
pub struct DropletView {
    pub summary: DropletSummary,
    pub metrics: DropletMetricsSnapshot,
    pub alerts: Vec<AlertState>,
    pub highest_alert: AlertLevel,
    pub id: DropletId,
}

impl DropletView {
    /// Creates a view from the domain data. The highest alert is derived once
    /// here so the UI never has to implement alert precedence.
    pub fn new(
        summary: DropletSummary,
        metrics: DropletMetricsSnapshot,
        alerts: Vec<AlertState>,
    ) -> Self {
        let highest_alert = alerts
            .iter()
            .map(|alert| alert.level)
            .max_by_key(|level| alert_rank(*level))
            .unwrap_or(AlertLevel::Ok);
        let id = summary.id;

        Self {
            summary,
            metrics,
            alerts,
            highest_alert,
            id,
        }
    }
}

/// Presentation precedence for alert levels.
pub const fn alert_rank(level: AlertLevel) -> u8 {
    match level {
        AlertLevel::Ok => 0,
        AlertLevel::Warning => 1,
        AlertLevel::Critical => 2,
    }
}
