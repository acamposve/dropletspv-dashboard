//! Native GTK4 / libadwaita user interface.
//!
//! This crate renders the application view models and forwards user intents to
//! the app worker. It does not depend on `api_client`, `storage`, `credentials`
//! or `reqwest`.

mod format;
mod lifecycle;

use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;

use adw::prelude::*;
use dropletspv_app::{AppCommand, DashboardViewModel};
use dropletspv_domain::{AlertRule, DropletId, Staleness};
use gtk4::{Align, Orientation, PolicyType, SelectionMode};
use libadwaita as adw;
use time::Duration as TimeDuration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

const APP_ID: &str = "com.acamposve.DropletSpvDashboard";

/// Launches the GTK application and returns its exit status.
pub fn run(
    command_tx: UnboundedSender<AppCommand>,
    update_rx: UnboundedReceiver<DashboardViewModel>,
) -> ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).build();

    let active_ui: Rc<RefCell<Option<Rc<RefCell<UiState>>>>> = Rc::new(RefCell::new(None));
    let pending_update: Rc<RefCell<Option<UnboundedReceiver<DashboardViewModel>>>> =
        Rc::new(RefCell::new(Some(update_rx)));
    let command_sender = Rc::new(command_tx);

    app.connect_activate(move |app| {
        if let Some(ui) = active_ui.borrow().clone() {
            ui.borrow().window.present();
            return;
        }

        let Some(update_rx) = pending_update.borrow_mut().take() else {
            return;
        };
        let ui = build_ui(app, command_sender.as_ref().clone(), update_rx);
        *active_ui.borrow_mut() = Some(ui);
    });

    let exit = app.run();
    if exit == glib::ExitCode::SUCCESS {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

struct UiState {
    window: adw::ApplicationWindow,
    stack: gtk4::Stack,
    stale_banner: adw::Banner,
    unavailable_banner: adw::Banner,
    error_banner: adw::Banner,
    total_label: gtk4::Label,
    last_update_label: gtk4::Label,
    actions_label: gtk4::Label,
    create_button: gtk4::Button,
    list_box: gtk4::ListBox,
    detail_box: gtk4::Box,
    command_tx: UnboundedSender<AppCommand>,
    latest: Option<DashboardViewModel>,
    selected_id: Option<DropletId>,
    preferences: Option<PreferencesUi>,
    create_ui: Option<lifecycle::CreateForm>,
    delete_ui: Option<lifecycle::DeleteForm>,
}

struct PreferencesUi {
    window: adw::PreferencesWindow,
    token_status: gtk4::Label,
    clear_button: gtk4::Button,
}

struct RuleSpins {
    warning: gtk4::SpinButton,
    critical: gtk4::SpinButton,
    warning_release: gtk4::SpinButton,
    critical_release: gtk4::SpinButton,
    min_sustained: gtk4::SpinButton,
    cooldown: gtk4::SpinButton,
}

fn build_ui(
    app: &adw::Application,
    command_tx: UnboundedSender<AppCommand>,
    mut update_rx: UnboundedReceiver<DashboardViewModel>,
) -> Rc<RefCell<UiState>> {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("dropletspv-dashboard")
        .default_width(1120)
        .default_height(720)
        .build();

    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::WindowTitle::new(
        "dropletspv-dashboard",
        "DigitalOcean",
    )));
    let refresh_button = gtk4::Button::from_icon_name("view-refresh-symbolic");
    refresh_button.set_tooltip_text(Some("Actualizar ahora"));
    let preferences_button = gtk4::Button::from_icon_name("emblem-system-symbolic");
    preferences_button.set_tooltip_text(Some("Preferencias"));
    let create_button = gtk4::Button::from_icon_name("list-add-symbolic");
    create_button.set_tooltip_text(Some("Crear Droplet"));
    create_button.set_sensitive(false);
    header.pack_end(&preferences_button);
    header.pack_end(&refresh_button);
    header.pack_end(&create_button);

    let stale_banner = adw::Banner::new("Datos desactualizados. Se está reintentando.");
    stale_banner.set_revealed(false);
    let unavailable_banner = adw::Banner::new("No hay datos disponibles todavía.");
    unavailable_banner.set_revealed(false);
    let error_banner = adw::Banner::new("Error");
    error_banner.set_revealed(false);

    let total_label = gtk4::Label::new(Some("Total mensual estimado: —"));
    total_label.set_xalign(0.0);
    total_label.set_hexpand(true);
    total_label.add_css_class("heading");
    let last_update_label = gtk4::Label::new(Some("Última actualización: —"));
    last_update_label.set_xalign(1.0);
    last_update_label.add_css_class("dim-label");
    let actions_label = gtk4::Label::new(None);
    actions_label.set_xalign(0.0);
    actions_label.add_css_class("dim-label");
    actions_label.set_margin_top(2);
    actions_label.set_margin_bottom(2);
    actions_label.set_margin_start(18);
    actions_label.set_margin_end(18);
    actions_label.set_visible(false);

    let summary = gtk4::Box::new(Orientation::Horizontal, 18);
    summary.set_margin_top(8);
    summary.set_margin_bottom(8);
    summary.set_margin_start(18);
    summary.set_margin_end(18);
    summary.append(&total_label);
    summary.append(&last_update_label);

    let loading = gtk4::Box::new(Orientation::Vertical, 12);
    loading.set_halign(Align::Center);
    loading.set_valign(Align::Center);
    loading.set_vexpand(true);
    let spinner = gtk4::Spinner::new();
    spinner.set_size_request(48, 48);
    spinner.start();
    let loading_label = gtk4::Label::new(Some("Cargando…"));
    loading_label.add_css_class("dim-label");
    loading.append(&spinner);
    loading.append(&loading_label);

    let onboarding = build_onboarding();
    let token_entry = onboarding.token_entry.clone();
    let onboarding_save = onboarding.save_button.clone();

    let dashboard = build_dashboard();
    let list_box = dashboard.list_box.clone();
    let detail_box = dashboard.detail_box.clone();

    let stack = gtk4::Stack::new();
    stack.set_vexpand(true);
    stack.set_hexpand(true);
    stack.add_named(&loading, Some("loading"));
    stack.add_named(&onboarding.page, Some("onboarding"));
    stack.add_named(&dashboard.page, Some("dashboard"));
    stack.set_visible_child_name("loading");

    let content = gtk4::Box::new(Orientation::Vertical, 0);
    content.append(&stale_banner);
    content.append(&unavailable_banner);
    content.append(&error_banner);
    content.append(&summary);
    content.append(&actions_label);
    content.append(&stack);

    let toolbar_view = adw::ToolbarView::new();
    toolbar_view.add_top_bar(&header);
    toolbar_view.set_content(Some(&content));
    window.set_content(Some(&toolbar_view));

    let ui = Rc::new(RefCell::new(UiState {
        window,
        stack,
        stale_banner,
        unavailable_banner,
        error_banner,
        total_label,
        last_update_label,
        actions_label,
        create_button: create_button.clone(),
        list_box,
        detail_box,
        command_tx,
        latest: None,
        selected_id: None,
        preferences: None,
        create_ui: None,
        delete_ui: None,
    }));

    let refresh_ui = Rc::clone(&ui);
    refresh_button.connect_clicked(move |_| {
        if let Ok(state) = refresh_ui.try_borrow() {
            let _ = state.command_tx.send(AppCommand::Refresh);
        }
    });

    let preferences_ui = Rc::clone(&ui);
    preferences_button.connect_clicked(move |_| {
        open_preferences(&preferences_ui);
    });

    let create_ui = Rc::clone(&ui);
    create_button.connect_clicked(move |_| {
        lifecycle::open_create(&create_ui);
    });

    let onboarding_ui = Rc::clone(&ui);
    onboarding_save.connect_clicked(move |_| {
        let text = token_entry.text();
        if text.is_empty() {
            return;
        }
        if let Ok(state) = onboarding_ui.try_borrow() {
            let _ = state
                .command_tx
                .send(AppCommand::SaveToken(text.to_string()));
        }
        token_entry.set_text("");
    });

    let update_ui = Rc::clone(&ui);
    glib::spawn_future_local(async move {
        while let Some(view) = update_rx.recv().await {
            apply_view(&update_ui, view);
        }
    });

    rebuild_list(&ui);
    update_detail(&ui);
    ui.borrow().window.present();
    ui
}

struct OnboardingWidgets {
    page: gtk4::Box,
    token_entry: gtk4::PasswordEntry,
    save_button: gtk4::Button,
}

fn build_onboarding() -> OnboardingWidgets {
    let page = gtk4::Box::new(Orientation::Vertical, 12);
    page.set_halign(Align::Center);
    page.set_valign(Align::Center);
    page.set_vexpand(true);
    page.set_margin_top(48);
    page.set_margin_bottom(48);
    page.set_margin_start(32);
    page.set_margin_end(32);

    let title = gtk4::Label::new(Some("Configurá tu token de DigitalOcean"));
    title.add_css_class("title-1");
    title.set_wrap(true);
    title.set_justify(gtk4::Justification::Center);

    let description = gtk4::Label::new(Some(
        "El token se guarda en el llavero del sistema. La aplicación solo muestra su estado; nunca guarda ni muestra el valor en la base local.",
    ));
    description.add_css_class("dim-label");
    description.set_wrap(true);
    description.set_justify(gtk4::Justification::Center);
    description.set_max_width_chars(64);

    let token_entry = gtk4::PasswordEntry::new();
    token_entry.set_placeholder_text(Some("Pegá tu token de DigitalOcean"));
    token_entry.set_size_request(420, -1);
    token_entry.set_margin_top(12);

    let save_button = gtk4::Button::with_label("Guardar token");
    save_button.add_css_class("suggested-action");
    save_button.set_margin_top(6);

    page.append(&title);
    page.append(&description);
    page.append(&token_entry);
    page.append(&save_button);

    OnboardingWidgets {
        page,
        token_entry,
        save_button,
    }
}

struct DashboardWidgets {
    page: gtk4::Paned,
    list_box: gtk4::ListBox,
    detail_box: gtk4::Box,
}

fn build_dashboard() -> DashboardWidgets {
    let list_box = gtk4::ListBox::new();
    list_box.set_selection_mode(SelectionMode::None);
    list_box.add_css_class("boxed-list");
    list_box.set_vexpand(true);

    let list_scroll = gtk4::ScrolledWindow::new();
    list_scroll.set_policy(PolicyType::Never, PolicyType::Automatic);
    list_scroll.set_child(Some(&list_box));

    let detail_box = gtk4::Box::new(Orientation::Vertical, 10);
    detail_box.set_margin_top(18);
    detail_box.set_margin_bottom(18);
    detail_box.set_margin_start(18);
    detail_box.set_margin_end(18);

    let detail_scroll = gtk4::ScrolledWindow::new();
    detail_scroll.set_policy(PolicyType::Automatic, PolicyType::Automatic);
    detail_scroll.set_child(Some(&detail_box));
    detail_scroll.set_hexpand(true);

    let page = gtk4::Paned::new(Orientation::Horizontal);
    page.set_start_child(Some(&list_scroll));
    page.set_end_child(Some(&detail_scroll));
    page.set_position(380);
    page.set_resize_start_child(false);
    page.set_vexpand(true);
    page.set_hexpand(true);

    DashboardWidgets {
        page,
        list_box,
        detail_box,
    }
}

fn apply_view(ui: &Rc<RefCell<UiState>>, model: DashboardViewModel) {
    {
        let mut state = ui.borrow_mut();

        if let Some(selected) = state.selected_id
            && !model.droplets.iter().any(|droplet| droplet.id == selected)
        {
            state.selected_id = None;
        }
        if state.selected_id.is_none() {
            state.selected_id = model.droplets.first().map(|droplet| droplet.id);
        }

        state
            .stale_banner
            .set_revealed(model.overall_staleness == Staleness::Stale);
        state
            .unavailable_banner
            .set_revealed(model.overall_staleness == Staleness::Unavailable);

        if let Some(error) = &model.last_error {
            state.error_banner.set_title(&error.to_string());
            state.error_banner.set_revealed(true);
        } else {
            state.error_banner.set_revealed(false);
        }

        state.total_label.set_label(&format!(
            "Total mensual estimado: US$ {:.2}",
            model.total_monthly_cost_usd
        ));
        state.last_update_label.set_label(&format!(
            "Última actualización: {}",
            format::format_time(model.last_success_at)
        ));
        state.create_button.set_sensitive(model.writes_enabled);
        if model.actions.is_empty() {
            state.actions_label.set_label("");
            state.actions_label.set_visible(false);
        } else {
            let actions = model
                .actions
                .iter()
                .map(|action| {
                    format!(
                        "Acción {}: {}",
                        action.id,
                        format::action_status(&action.status)
                    )
                })
                .collect::<Vec<_>>()
                .join(" · ");
            state.actions_label.set_label(&actions);
            state.actions_label.set_visible(true);
        }

        if model.token_configured {
            state.stack.set_visible_child_name("dashboard");
        } else {
            state.stack.set_visible_child_name("onboarding");
        }

        state.latest = Some(model);
    }

    rebuild_list(ui);
    update_detail(ui);
    update_preferences(ui);
    lifecycle::update(ui);
}

fn rebuild_list(ui: &Rc<RefCell<UiState>>) {
    let (list_box, latest) = {
        let state = ui.borrow();
        (state.list_box.clone(), state.latest.clone())
    };

    list_box.remove_all();
    let Some(model) = latest else {
        return;
    };

    for view in model.droplets {
        let id = view.id;
        let button = gtk4::Button::new();
        button.set_has_frame(false);
        button.set_hexpand(true);
        button.add_css_class("flat");

        let content = gtk4::Box::new(Orientation::Vertical, 2);
        content.set_margin_top(8);
        content.set_margin_bottom(8);
        content.set_margin_start(10);
        content.set_margin_end(10);

        let top = gtk4::Box::new(Orientation::Horizontal, 8);
        let name = gtk4::Label::new(Some(&view.summary.name));
        name.set_xalign(0.0);
        name.set_hexpand(true);
        name.add_css_class("heading");
        let alert = gtk4::Label::new(Some(format::alert_level(view.highest_alert)));
        alert.set_halign(Align::End);
        alert.add_css_class(format::alert_css(view.highest_alert));
        top.append(&name);
        top.append(&alert);

        let meta = gtk4::Label::new(Some(&format!(
            "{} · {} · {} · US$ {:.2}",
            format::droplet_status(&view.summary.status),
            view.summary.region,
            view.summary.size_slug,
            view.summary.monthly_cost_usd
        )));
        meta.set_xalign(0.0);
        meta.add_css_class("dim-label");

        let mut flags = vec![format!(
            "Backups: {}",
            format::backup_status(view.summary.backup_status)
        )];
        if view.metrics.staleness != Staleness::Fresh {
            flags.push(format::staleness(view.metrics.staleness).to_owned());
        }
        let flags = gtk4::Label::new(Some(&flags.join(" · ")));
        flags.set_xalign(0.0);
        flags.add_css_class("dim-label");

        content.append(&top);
        content.append(&meta);
        content.append(&flags);

        button.set_child(Some(&content));

        let row = gtk4::ListBoxRow::new();
        row.set_activatable(false);
        row.set_selectable(false);
        row.set_child(Some(&button));

        let click_ui = Rc::clone(ui);
        button.connect_clicked(move |_| {
            if let Ok(mut state) = click_ui.try_borrow_mut() {
                state.selected_id = Some(id);
            }
            update_detail(&click_ui);
        });

        list_box.append(&row);
    }
}

fn update_detail(ui: &Rc<RefCell<UiState>>) {
    let (detail_box, view) = {
        let state = ui.borrow();
        let view = state.latest.as_ref().and_then(|model| {
            state.selected_id.and_then(|id| {
                model
                    .droplets
                    .iter()
                    .find(|droplet| droplet.id == id)
                    .cloned()
            })
        });
        (state.detail_box.clone(), view)
    };

    while let Some(child) = detail_box.first_child() {
        detail_box.remove(&child);
    }

    let Some(view) = view else {
        detail_box.append(&heading_label("Detalle del Droplet"));
        detail_box.append(&body_label(
            "No hay Droplets para mostrar. Configurá el token o esperá el primer refresco.",
        ));
        return;
    };

    detail_box.append(&heading_label(&view.summary.name));
    detail_box.append(&body_label(&format!(
        "{} · {} · {} · IPv4 {}",
        format::droplet_status(&view.summary.status),
        view.summary.region,
        view.summary.size_slug,
        view.summary
            .ip_v4
            .map(|ip| ip.to_string())
            .unwrap_or_else(|| "—".to_owned())
    )));

    if view.metrics.staleness != Staleness::Fresh {
        let warning = body_label(&format!(
            "Telemetría {}",
            format::staleness(view.metrics.staleness)
        ));
        warning.add_css_class("warning");
        detail_box.append(&warning);
    }

    detail_box.append(&section_label("Costo y backups"));
    detail_box.append(&body_label(&format!(
        "US$ {:.2}/mes · Backups: {}",
        view.summary.monthly_cost_usd,
        format::backup_status(view.summary.backup_status)
    )));
    detail_box.append(&body_label(&format!(
        "Último backup: {} · Último snapshot: {}",
        format::format_time(view.summary.last_backup_at),
        format::format_time(view.summary.last_snapshot_at)
    )));

    detail_box.append(&section_label("Métricas"));
    detail_box.append(&body_label(&format!(
        "Obtenidas: {} · Estado: {}",
        format::format_time(Some(view.metrics.fetched_at)),
        format::staleness(view.metrics.staleness)
    )));
    detail_box.append(&body_label(&format!(
        "CPU: {} · Memoria: {} · Disco: {} · Load: {}",
        format::format_percent(view.metrics.cpu_percent),
        format::format_percent(view.metrics.memory_percent),
        format::format_percent(view.metrics.disk_percent),
        format::format_load(view.metrics.load_avg.as_ref())
    )));

    detail_box.append(&section_label("Alertas"));
    for alert in &view.alerts {
        let threshold = alert
            .threshold
            .map(|value| format!("{value:.1}%"))
            .unwrap_or_else(|| "—".to_owned());
        let line = body_label(&format!(
            "{} — {}: valor {}, umbral {}, ventana {}",
            format::metric_name(alert.metric),
            format::alert_level(alert.level),
            format::format_percent(alert.current_value),
            threshold,
            format::format_duration_minutes(alert.window)
        ));
        line.add_css_class(format::alert_css(alert.level));
        detail_box.append(&line);

        let mut detail = format!(
            "Última muestra: {} · Activa desde: {}",
            format::format_time(alert.last_sample_at),
            format::format_time(alert.active_since)
        );
        if let Some(action) = &alert.suggested_action
            && !action.trim().is_empty()
        {
            detail.push_str(&format!(" · Acción sugerida: {action}"));
        }
        detail_box.append(&body_label(&detail));
    }

    if !view.summary.tags.is_empty() {
        detail_box.append(&section_label("Tags"));
        detail_box.append(&body_label(&view.summary.tags.join(", ")));
    }

    let writes_enabled = ui
        .borrow()
        .latest
        .as_ref()
        .map(|model| model.writes_enabled)
        .unwrap_or(false);
    let delete_button = gtk4::Button::with_label("Eliminar Droplet");
    delete_button.add_css_class("destructive-action");
    delete_button.set_halign(Align::Start);
    delete_button.set_margin_top(12);
    delete_button.set_sensitive(writes_enabled);
    if !writes_enabled {
        delete_button.set_tooltip_text(Some(
            "Las escrituras están deshabilitadas para esta sesión.",
        ));
    }
    let delete_ui = Rc::clone(ui);
    let delete_view = view.clone();
    delete_button.connect_clicked(move |_| {
        lifecycle::open_delete(&delete_ui, delete_view.clone());
    });
    detail_box.append(&delete_button);
}

fn update_preferences(ui: &Rc<RefCell<UiState>>) {
    let state = ui.borrow();
    let Some(preferences) = &state.preferences else {
        return;
    };
    let token_configured = state
        .latest
        .as_ref()
        .map(|view| view.token_configured)
        .unwrap_or(false);

    preferences.token_status.set_label(if token_configured {
        "Configurado"
    } else {
        "No configurado"
    });
    preferences.clear_button.set_sensitive(token_configured);
}

fn open_preferences(ui: &Rc<RefCell<UiState>>) {
    {
        let state = ui.borrow();
        if let Some(preferences) = &state.preferences {
            preferences.window.present();
            return;
        }
    }

    let (config, token_configured, command_tx, main_window) = {
        let state = ui.borrow();
        (
            state
                .latest
                .as_ref()
                .map(|view| view.config.clone())
                .unwrap_or_default(),
            state
                .latest
                .as_ref()
                .map(|view| view.token_configured)
                .unwrap_or(false),
            state.command_tx.clone(),
            state.window.clone(),
        )
    };

    let preferences_window = adw::PreferencesWindow::builder()
        .transient_for(&main_window)
        .modal(true)
        .title("Preferencias")
        .default_width(620)
        .default_height(760)
        .build();

    let page = adw::PreferencesPage::builder()
        .title("General")
        .icon_name("emblem-system-symbolic")
        .build();

    let token_group = adw::PreferencesGroup::builder()
        .title("Token de DigitalOcean")
        .description("Se guarda en el llavero del sistema. La UI solo muestra su estado.")
        .build();

    let token_row = adw::ActionRow::builder().title("Estado").build();
    let token_status = gtk4::Label::new(Some(if token_configured {
        "Configurado"
    } else {
        "No configurado"
    }));
    token_status.add_css_class("dim-label");
    token_row.add_suffix(&token_status);
    token_group.add(&token_row);

    let token_box = gtk4::Box::new(Orientation::Horizontal, 8);
    token_box.set_margin_top(6);
    token_box.set_margin_bottom(6);
    token_box.set_margin_start(12);
    token_box.set_margin_end(12);
    let token_entry = gtk4::PasswordEntry::new();
    token_entry.set_placeholder_text(Some("Nuevo token"));
    token_entry.set_hexpand(true);
    let save_token_button = gtk4::Button::with_label("Guardar token");
    let clear_button = gtk4::Button::with_label("Eliminar token");
    clear_button.add_css_class("destructive-action");
    clear_button.set_sensitive(token_configured);
    token_box.append(&token_entry);
    token_box.append(&save_token_button);
    token_box.append(&clear_button);
    token_group.add(&token_box);

    let save_entry = token_entry.clone();
    let save_tx = command_tx.clone();
    save_token_button.connect_clicked(move |_| {
        let text = save_entry.text();
        if text.is_empty() {
            return;
        }
        let _ = save_tx.send(AppCommand::SaveToken(text.to_string()));
        save_entry.set_text("");
    });

    let clear_tx = command_tx.clone();
    clear_button.connect_clicked(move |_| {
        let _ = clear_tx.send(AppCommand::ClearToken);
    });

    page.add(&token_group);

    let polling_group = adw::PreferencesGroup::builder().title("Sondeo").build();
    let poll_spin = spin_button(
        5.0,
        3600.0,
        5.0,
        0,
        config.poll_interval.whole_seconds() as f64,
    );
    add_spin_row(&polling_group, "Intervalo de sondeo (segundos)", &poll_spin);
    let backup_spin = spin_button(
        0.0,
        10_080.0,
        15.0,
        0,
        config.backup_grace.whole_minutes() as f64,
    );
    add_spin_row(&polling_group, "Gracia de backups (minutos)", &backup_spin);
    page.add(&polling_group);

    let (cpu_group, cpu_spins) = rule_group("Alertas de CPU", &config.alerts.cpu);
    let (memory_group, memory_spins) = rule_group("Alertas de memoria", &config.alerts.memory);
    let (disk_group, disk_spins) = rule_group("Alertas de disco", &config.alerts.disk);
    page.add(&cpu_group);
    page.add(&memory_group);
    page.add(&disk_group);

    let apply_group = adw::PreferencesGroup::new();
    let apply_row = adw::ActionRow::builder()
        .title("Aplicar preferencias")
        .build();
    let apply_button = gtk4::Button::with_label("Guardar");
    apply_button.add_css_class("suggested-action");
    apply_row.add_suffix(&apply_button);
    apply_group.add(&apply_row);
    page.add(&apply_group);

    let base_config = config;
    let apply_tx = command_tx.clone();
    apply_button.connect_clicked(move |_| {
        let mut updated = base_config.clone();
        updated.poll_interval = TimeDuration::seconds(poll_spin.value().round().max(1.0) as i64);
        updated.backup_grace = TimeDuration::minutes(backup_spin.value().round().max(0.0) as i64);
        apply_rule(&mut updated.alerts.cpu, &cpu_spins);
        apply_rule(&mut updated.alerts.memory, &memory_spins);
        apply_rule(&mut updated.alerts.disk, &disk_spins);
        let _ = apply_tx.send(AppCommand::UpdateSettings(Box::new(updated)));
    });

    preferences_window.add(&page);

    let close_ui = Rc::clone(ui);
    preferences_window.connect_close_request(move |_| {
        if let Ok(mut state) = close_ui.try_borrow_mut() {
            state.preferences = None;
        }
        glib::Propagation::Proceed
    });

    ui.borrow_mut().preferences = Some(PreferencesUi {
        window: preferences_window.clone(),
        token_status,
        clear_button,
    });
    preferences_window.present();
}

fn rule_group(title: &str, rule: &AlertRule) -> (adw::PreferencesGroup, RuleSpins) {
    let group = adw::PreferencesGroup::builder()
        .title(title)
        .description(rule.suggested_action.clone())
        .build();

    let warning = spin_button(0.0, 100.0, 1.0, 1, rule.warning_threshold);
    let critical = spin_button(0.0, 100.0, 1.0, 1, rule.critical_threshold);
    let warning_release = spin_button(0.0, 100.0, 1.0, 1, rule.warning_release_threshold);
    let critical_release = spin_button(0.0, 100.0, 1.0, 1, rule.critical_release_threshold);
    let min_sustained = spin_button(
        1.0,
        1440.0,
        1.0,
        0,
        rule.min_sustained.whole_minutes() as f64,
    );
    let cooldown = spin_button(
        1.0,
        1440.0,
        1.0,
        0,
        rule.clear_cooldown.whole_minutes() as f64,
    );

    add_spin_row(&group, "Umbral de advertencia (%)", &warning);
    add_spin_row(&group, "Umbral crítico (%)", &critical);
    add_spin_row(&group, "Release de advertencia (%)", &warning_release);
    add_spin_row(&group, "Release crítico (%)", &critical_release);
    add_spin_row(&group, "Sostenido mínimo (minutos)", &min_sustained);
    add_spin_row(&group, "Cooldown de limpieza (minutos)", &cooldown);

    (
        group,
        RuleSpins {
            warning,
            critical,
            warning_release,
            critical_release,
            min_sustained,
            cooldown,
        },
    )
}

fn apply_rule(rule: &mut AlertRule, spins: &RuleSpins) {
    rule.warning_threshold = spins.warning.value();
    rule.critical_threshold = spins.critical.value();
    rule.warning_release_threshold = spins.warning_release.value();
    rule.critical_release_threshold = spins.critical_release.value();
    rule.min_sustained = TimeDuration::minutes(spins.min_sustained.value().round().max(1.0) as i64);
    rule.clear_cooldown = TimeDuration::minutes(spins.cooldown.value().round().max(1.0) as i64);
}

fn add_spin_row(group: &adw::PreferencesGroup, title: &str, spin: &gtk4::SpinButton) {
    let row = adw::ActionRow::builder().title(title).build();
    spin.set_valign(Align::Center);
    row.add_suffix(spin);
    row.set_activatable_widget(Some(spin));
    group.add(&row);
}

fn spin_button(min: f64, max: f64, step: f64, digits: u32, value: f64) -> gtk4::SpinButton {
    let spin = gtk4::SpinButton::with_range(min, max, step);
    spin.set_digits(digits);
    spin.set_numeric(true);
    spin.set_value(value);
    spin
}

fn heading_label(text: &str) -> gtk4::Label {
    let label = gtk4::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.add_css_class("title-2");
    label
}

fn section_label(text: &str) -> gtk4::Label {
    let label = gtk4::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.add_css_class("heading");
    label.set_margin_top(8);
    label
}

fn body_label(text: &str) -> gtk4::Label {
    let label = gtk4::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_wrap(true);
    label
}
