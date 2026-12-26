//! Composition root for dropletspv-dashboard.
//!
//! This is the only crate that constructs concrete adapters. It owns the Tokio
//! runtime, the app worker, the main-thread GTK loop and the ordered shutdown.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use dropletspv_api_client::{DigitalOceanClient, MetricsService};
use dropletspv_app::{
    AppCommand, AppScheduler, AppService, AppSession, SessionError, SessionProvider,
};
use dropletspv_credentials::SecretServiceStore;
use dropletspv_domain::{Clock, DigitalOceanApi, MetricsProvider, SecretStore, SystemClock};
use dropletspv_storage::SqliteStorage;

struct DashboardSessionProvider {
    storage: Arc<Mutex<SqliteStorage>>,
    secrets: Arc<dyn SecretStore>,
    clock: Arc<dyn Clock>,
    cached: Mutex<Option<AppSession>>,
}

impl SessionProvider for DashboardSessionProvider {
    fn current(&self) -> Result<Option<AppSession>, SessionError> {
        {
            let cached = self.cached.lock().map_err(|_| SessionError::Backend {
                message: "session cache lock poisoned".to_owned(),
            })?;
            if let Some(session) = cached.as_ref() {
                return Ok(Some(session.clone()));
            }
        }

        let Some(token) = self.secrets.load_token()? else {
            return Ok(None);
        };

        let client = DigitalOceanClient::new(token)?;
        let api = Arc::new(client.clone()) as Arc<dyn DigitalOceanApi>;
        let metrics = Arc::new(MetricsService::new(
            client,
            Arc::clone(&self.storage),
            Arc::clone(&self.clock),
        )) as Arc<dyn MetricsProvider>;

        let session = AppSession::new(api, metrics);
        let mut cached = self.cached.lock().map_err(|_| SessionError::Backend {
            message: "session cache lock poisoned".to_owned(),
        })?;
        *cached = Some(session.clone());
        Ok(Some(session))
    }

    fn invalidate(&self) {
        if let Ok(mut cached) = self.cached.lock() {
            *cached = None;
        }
    }
}

fn main() -> ExitCode {
    if let Err(error) = dropletspv_observability::init_logging() {
        eprintln!("dropletspv-dashboard: could not initialize logging: {error}");
        return ExitCode::FAILURE;
    }

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("dropletspv-dashboard: could not start the runtime: {error}");
            return ExitCode::FAILURE;
        }
    };

    let database_path = data_directory().join("state.db");
    let storage = match SqliteStorage::open(&database_path) {
        Ok(storage) => Arc::new(Mutex::new(storage)),
        Err(error) => {
            eprintln!(
                "dropletspv-dashboard: could not open {}: {error}",
                database_path.display()
            );
            return ExitCode::FAILURE;
        }
    };

    let secrets: Arc<dyn SecretStore> = Arc::new(SecretServiceStore::new());
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let session: Arc<dyn SessionProvider> = Arc::new(DashboardSessionProvider {
        storage: Arc::clone(&storage),
        secrets: Arc::clone(&secrets),
        clock: Arc::clone(&clock),
        cached: Mutex::new(None),
    });

    let service = AppService::new(storage, secrets, session, clock);

    let (command_tx, command_rx) = tokio::sync::mpsc::unbounded_channel::<AppCommand>();
    let (update_tx, update_rx) =
        tokio::sync::mpsc::unbounded_channel::<dropletspv_app::DashboardViewModel>();

    let worker = runtime.spawn(AppScheduler::new(service, command_rx, update_tx).run());
    let shutdown_tx = command_tx.clone();

    let exit = dropletspv_ui::run(command_tx, update_rx);

    let _ = shutdown_tx.send(AppCommand::Shutdown);
    let _ = runtime.block_on(worker);

    exit
}

fn data_directory() -> PathBuf {
    if let Some(path) = std::env::var_os("XDG_DATA_HOME").filter(|path| !path.is_empty()) {
        return PathBuf::from(path).join("dropletspv-dashboard");
    }

    if let Some(home) = std::env::var_os("HOME").filter(|path| !path.is_empty()) {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("dropletspv-dashboard");
    }

    PathBuf::from(".dropletspv-dashboard")
}
