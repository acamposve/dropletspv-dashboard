use std::sync::Arc;

use dropletspv_domain::{DigitalOceanApi, MetricsProvider};

use crate::error::SessionError;

/// Authenticated adapters for one token generation.
///
/// The session owns references to the concrete adapters through domain ports.
/// The UI never sees these objects.
#[derive(Clone)]
pub struct AppSession {
    pub api: Arc<dyn DigitalOceanApi>,
    pub metrics: Arc<dyn MetricsProvider>,
}

impl AppSession {
    /// Creates a session from an API port and a metrics port.
    pub fn new(api: Arc<dyn DigitalOceanApi>, metrics: Arc<dyn MetricsProvider>) -> Self {
        Self { api, metrics }
    }
}

/// Builds and invalidates the authenticated session after a token change.
///
/// The dashboard implements this port with the concrete HTTP and metrics
/// adapters and the shared SQLite storage. The app can therefore invalidate
/// the client without depending on those adapters.
pub trait SessionProvider: Send + Sync {
    /// Returns the current session, or `None` when no token is configured.
    fn current(&self) -> Result<Option<AppSession>, SessionError>;

    /// Drops the cached session so the next call reloads the token and rebuilds
    /// the authenticated clients.
    fn invalidate(&self);
}
