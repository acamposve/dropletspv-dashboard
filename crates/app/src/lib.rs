//! Application use cases for dropletspv-dashboard.
//!
//! The app owns read state, the polling scheduler and the token/settings use
//! cases. It depends on domain ports only; the dashboard wires concrete
//! adapters and executes the Tokio runtime.

mod backup;
mod error;
mod scheduler;
mod service;
mod session;
mod timing;
mod view_model;

pub use backup::{compute_backup_status, latest_backup_at, latest_snapshot_at};
pub use error::{ErrorCategory, SessionError, UserFacingError};
pub use scheduler::{AppCommand, AppScheduler};
pub use service::AppService;
pub use session::{AppSession, SessionProvider};
pub use timing::{BACKUP_REFRESH_INTERVAL, SchedulerTiming, stale_after_for};
pub use view_model::{DashboardViewModel, DropletView, alert_rank};
