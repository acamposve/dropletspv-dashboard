use dropletspv_domain::{
    ActionStatus, AlertLevel, AlertState, AppConfig, AuditAction, AuditOutcome, CreateDropletQuote,
    DropletDeletionPreview, DropletId, DropletMetricsSnapshot, DropletSummary, Image, Region, Size,
    SshKey, Staleness,
};
use rust_decimal::Decimal;
use time::OffsetDateTime;

use crate::error::UserFacingError;

/// Raw creation form values. The app validates them against fresh catalogs.
#[derive(Debug, Clone)]
pub struct CreateDropletDraft {
    pub name: String,
    pub region: String,
    pub size_slug: String,
    pub image_ref: String,
    pub ssh_key_ids: Vec<u64>,
    pub backups: bool,
    pub ipv6: bool,
    pub monitoring: bool,
    pub tags: Vec<String>,
}

/// Values collected by the deletion confirmation modal.
#[derive(Debug, Clone)]
pub struct DeleteDropletInput {
    pub preview: DropletDeletionPreview,
    pub typed_name: String,
    pub acknowledged_irreversible: bool,
}

/// Catalog snapshot shown to the creation form.
#[derive(Debug, Clone, Default)]
pub struct CatalogViewModel {
    pub sizes: Vec<Size>,
    pub regions: Vec<Region>,
    pub images: Vec<Image>,
    pub ssh_keys: Vec<SshKey>,
    pub fetched_at: Option<OffsetDateTime>,
    pub stale: bool,
    pub error: Option<UserFacingError>,
}

/// State of the creation flow.
#[derive(Debug, Clone, Default)]
pub struct CreateViewModel {
    pub prepared: Option<CreateDropletQuote>,
    pub duplicate_name_warning: bool,
    pub error: Option<UserFacingError>,
    pub in_progress: bool,
    pub last_result: Option<MutationResultView>,
}

/// State of the deletion flow.
#[derive(Debug, Clone, Default)]
pub struct DeleteViewModel {
    pub preview: Option<DropletDeletionPreview>,
    pub error: Option<UserFacingError>,
    pub in_progress: bool,
    pub last_result: Option<MutationResultView>,
}

/// One tracked DigitalOcean action created by a Droplet creation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionView {
    pub id: u64,
    pub status: ActionStatus,
    pub resource_id: Option<u64>,
    pub resource_type: Option<String>,
    pub action_type: Option<String>,
    pub completed_at: Option<OffsetDateTime>,
}

/// Last observed result of a mutation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutationResultView {
    pub action: AuditAction,
    pub outcome: AuditOutcome,
    pub message: String,
}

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
    /// Catalog data available to the creation form.
    pub catalogs: CatalogViewModel,
    /// Creation flow state.
    pub create: CreateViewModel,
    /// Deletion flow state.
    pub delete: DeleteViewModel,
    /// Basic action tracking for recently submitted creations.
    pub actions: Vec<ActionView>,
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
