use std::fmt;

use dropletspv_domain::{AppConfig, DropletDeletionPreview, DropletId, Storage};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::time::{Instant, sleep_until};

use crate::service::AppService;
use crate::timing::SchedulerTiming;
use crate::view_model::{CreateDropletDraft, DashboardViewModel, DeleteDropletInput};

/// Commands accepted by the app worker from the UI.
pub enum AppCommand {
    Refresh,
    RefreshCatalogs,
    SaveToken(String),
    ClearToken,
    UpdateSettings(Box<AppConfig>),
    PrepareCreate(Box<CreateDropletDraft>),
    ExecuteCreate,
    CancelCreate(String),
    PrepareDelete(DropletId),
    ExecuteDelete(Box<DeleteDropletInput>),
    CancelDelete(Option<Box<DropletDeletionPreview>>),
    Shutdown,
}

impl fmt::Debug for AppCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refresh => f.write_str("Refresh"),
            Self::RefreshCatalogs => f.write_str("RefreshCatalogs"),
            Self::SaveToken(_) => f.write_str("SaveToken([REDACTED])"),
            Self::ClearToken => f.write_str("ClearToken"),
            Self::UpdateSettings(_) => f.write_str("UpdateSettings"),
            Self::PrepareCreate(_) => f.write_str("PrepareCreate([REDACTED])"),
            Self::ExecuteCreate => f.write_str("ExecuteCreate"),
            Self::CancelCreate(_) => f.write_str("CancelCreate"),
            Self::PrepareDelete(_) => f.write_str("PrepareDelete"),
            Self::ExecuteDelete(_) => f.write_str("ExecuteDelete"),
            Self::CancelDelete(_) => f.write_str("CancelDelete"),
            Self::Shutdown => f.write_str("Shutdown"),
        }
    }
}

/// Sequential worker that owns the app service and its scheduling policy.
///
/// Cycles run in one task and are never spawned concurrently, so a slow poll or
/// a manual refresh cannot overlap the next one, including with queued UI
/// commands.
pub struct AppScheduler<S: Storage + 'static> {
    service: AppService<S>,
    commands: UnboundedReceiver<AppCommand>,
    updates: UnboundedSender<DashboardViewModel>,
    timing: SchedulerTiming,
    next_poll: Instant,
    next_backup: Instant,
    next_catalogs: Instant,
    failures: u32,
}

impl<S: Storage + 'static> AppScheduler<S> {
    /// Creates a scheduler for the given service and UI channels.
    pub fn new(
        service: AppService<S>,
        commands: UnboundedReceiver<AppCommand>,
        updates: UnboundedSender<DashboardViewModel>,
    ) -> Self {
        let timing = SchedulerTiming::from_poll_interval(service.poll_interval());
        let now = Instant::now();
        Self {
            service,
            commands,
            updates,
            timing,
            next_poll: now,
            next_backup: now,
            next_catalogs: now,
            failures: 0,
        }
    }

    /// Runs until shutdown, a closed command channel or a closed UI channel.
    pub async fn run(mut self) {
        let initial = self.service.load_cached_dashboard().await;
        let token_configured = initial.token_configured;
        if !self.send(initial) {
            return;
        }

        self.timing = SchedulerTiming::from_poll_interval(self.service.poll_interval());
        let now = Instant::now();
        if token_configured {
            self.next_poll = now;
            self.next_backup = now;
        } else {
            self.next_poll = now + self.timing.poll_interval;
            self.next_backup = now + self.timing.backup_interval;
        }
        self.next_catalogs = if self.service.catalogs_stale() {
            now
        } else {
            now + self.timing.catalog_interval
        };

        loop {
            let poll = sleep_until(self.next_poll);
            let backup = sleep_until(self.next_backup);
            let catalogs = sleep_until(self.next_catalogs);

            tokio::select! {
                command = self.commands.recv() => {
                    let Some(command) = command else {
                        break;
                    };
                    if !self.handle_command(command).await {
                        break;
                    }
                }
                _ = poll => {
                    let view = self.service.refresh_dashboard().await;
                    let failed = self.service.dashboard_refresh_failed();
                    self.record_failure(failed);
                    self.next_poll = Instant::now() + self.timing.backoff_delay(self.failures);
                    if !self.send(view) {
                        break;
                    }
                }
                _ = backup => {
                    let view = self.service.refresh_backups().await;
                    self.next_backup = Instant::now() + self.timing.backup_interval;
                    if !self.send(view) {
                        break;
                    }
                }
                _ = catalogs => {
                    let view = self.service.ensure_catalogs_fresh().await;
                    self.next_catalogs = Instant::now() + self.timing.catalog_interval;
                    if !self.send(view) {
                        break;
                    }
                }
            }
        }
    }

    async fn handle_command(&mut self, command: AppCommand) -> bool {
        match command {
            AppCommand::Shutdown => false,
            AppCommand::Refresh => {
                let view = self.refresh_all().await;
                self.send(view)
            }
            AppCommand::RefreshCatalogs => {
                let view = self.service.ensure_catalogs_fresh().await;
                self.send(view)
            }
            AppCommand::SaveToken(token) => {
                let saved = self.service.save_token(token).await;
                if saved.token_configured {
                    let view = self.refresh_all().await;
                    self.send(view)
                } else {
                    self.send(saved)
                }
            }
            AppCommand::ClearToken => {
                let view = self.service.clear_token().await;
                self.send(view)
            }
            AppCommand::UpdateSettings(config) => {
                let view = self.service.update_settings(*config).await;
                self.timing = SchedulerTiming::from_poll_interval(self.service.poll_interval());
                self.next_poll = Instant::now() + self.timing.poll_interval;
                self.send(view)
            }
            AppCommand::PrepareCreate(draft) => {
                let view = self.service.prepare_create(*draft).await;
                self.send(view)
            }
            AppCommand::ExecuteCreate => {
                let view = self.service.execute_create().await;
                self.send(view)
            }
            AppCommand::CancelCreate(name) => {
                let view = self.service.cancel_create(name).await;
                self.send(view)
            }
            AppCommand::PrepareDelete(droplet_id) => {
                let view = self.service.prepare_delete(droplet_id).await;
                self.send(view)
            }
            AppCommand::ExecuteDelete(input) => {
                let view = self.service.execute_delete(*input).await;
                self.send(view)
            }
            AppCommand::CancelDelete(preview) => {
                let view = self
                    .service
                    .cancel_delete(preview.map(|preview| *preview))
                    .await;
                self.send(view)
            }
        }
    }

    async fn refresh_all(&mut self) -> DashboardViewModel {
        let _ = self.service.refresh_dashboard().await;
        let failed = self.service.dashboard_refresh_failed();
        self.record_failure(failed);
        let view = self.service.refresh_backups().await;

        let now = Instant::now();
        self.next_poll = now + self.timing.backoff_delay(self.failures);
        self.next_backup = now + self.timing.backup_interval;

        view
    }

    fn record_failure(&mut self, failed: bool) {
        if failed {
            self.failures = self.failures.saturating_add(1);
        } else {
            self.failures = 0;
        }
    }

    fn send(&self, view: DashboardViewModel) -> bool {
        self.updates.send(view).is_ok()
    }
}
