use std::cell::RefCell;
use std::rc::Rc;

use dropletspv_app::{
    CatalogViewModel, CreateDropletDraft, DashboardViewModel, DeleteDropletInput, DropletView,
};
use dropletspv_domain::{
    AuditOutcome, CreateDropletQuote, DropletDeletionPreview, Image, ImageRef, Region, Size,
    SshKeyRef,
};
use time::OffsetDateTime;

use super::*;

pub(super) struct CreateForm {
    window: adw::Window,
    name: gtk4::Entry,
    region: gtk4::DropDown,
    size: gtk4::DropDown,
    image: gtk4::DropDown,
    ssh_box: gtk4::Box,
    ssh_keys: Vec<(u64, gtk4::CheckButton)>,
    backups: gtk4::Switch,
    ipv6: gtk4::Switch,
    monitoring: gtk4::Switch,
    tags: gtk4::Entry,
    review_button: gtk4::Button,
    create_button: gtk4::Button,
    confirm: gtk4::CheckButton,
    catalog_label: gtk4::Label,
    summary: gtk4::Label,
    mismatch: gtk4::Label,
    duplicate: gtk4::Label,
    error: gtk4::Label,
    result: gtk4::Label,
    catalog_key: Option<(Option<OffsetDateTime>, usize, usize, usize, usize)>,
    regions: Vec<Region>,
    sizes: Vec<Size>,
    images: Vec<Image>,
    busy: bool,
    started: bool,
}

pub(super) struct DeleteForm {
    window: adw::Window,
    preview_label: gtk4::Label,
    acknowledge: gtk4::CheckButton,
    name_entry: gtk4::Entry,
    delete_button: gtk4::Button,
    error: gtk4::Label,
    result: gtk4::Label,
    preview: Option<DropletDeletionPreview>,
    busy: bool,
    started: bool,
}

pub(super) fn open_create(ui: &Rc<RefCell<UiState>>) {
    if let Ok(state) = ui.try_borrow()
        && let Some(form) = &state.create_ui
    {
        form.window.present();
        return;
    }

    let form = build_create_form(ui);
    let window = form.window.clone();
    ui.borrow_mut().create_ui = Some(form);
    window.present();
    if let Ok(state) = ui.try_borrow() {
        let _ = state.command_tx.send(AppCommand::RefreshCatalogs);
    }
}

pub(super) fn open_delete(ui: &Rc<RefCell<UiState>>, droplet: DropletView) {
    if let Ok(state) = ui.try_borrow()
        && let Some(form) = &state.delete_ui
    {
        form.window.present();
        return;
    }

    let preview = preview_from_view(&droplet);
    let form = build_delete_form(ui, &preview);
    let window = form.window.clone();
    ui.borrow_mut().delete_ui = Some(form);
    window.present();
    if let Ok(state) = ui.try_borrow() {
        let _ = state.command_tx.send(AppCommand::PrepareDelete(preview.id));
    }
}

pub(super) fn update(ui: &Rc<RefCell<UiState>>) {
    let (mut create, mut delete, model) = {
        let mut state = ui.borrow_mut();
        (
            state.create_ui.take(),
            state.delete_ui.take(),
            state.latest.clone(),
        )
    };

    if let Some(model) = &model {
        if let Some(form) = &mut create {
            form.update(ui, model);
        }
        if let Some(form) = &mut delete {
            form.update(model);
        }
    }

    {
        let mut state = ui.borrow_mut();
        state.create_ui = create;
        state.delete_ui = delete;
    }

    refresh_create_controls(ui);
    refresh_delete_controls(ui);
}

fn build_create_form(ui: &Rc<RefCell<UiState>>) -> CreateForm {
    let main_window = ui.borrow().window.clone();
    let window = adw::Window::builder()
        .transient_for(&main_window)
        .modal(true)
        .title("Crear Droplet")
        .default_width(720)
        .default_height(820)
        .build();
    let toolbar = build_toolbar("Crear Droplet", "DigitalOcean");
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(PolicyType::Never, PolicyType::Automatic);
    let content = gtk4::Box::new(Orientation::Vertical, 10);
    content.set_margin_top(18);
    content.set_margin_bottom(18);
    content.set_margin_start(20);
    content.set_margin_end(20);

    let name = gtk4::Entry::new();
    name.set_placeholder_text(Some("web-01"));
    name.set_hexpand(true);
    append_field(&content, "Nombre del Droplet", &name);

    let region = gtk4::DropDown::from_strings(&[]);
    append_field(&content, "Región", &region);
    let size = gtk4::DropDown::from_strings(&[]);
    append_field(&content, "Tamaño mensual", &size);
    let image = gtk4::DropDown::from_strings(&[]);
    append_field(&content, "Imagen de distribución", &image);

    let ssh_box = gtk4::Box::new(Orientation::Vertical, 4);
    append_field(&content, "SSH keys (al menos una)", &ssh_box);

    let backups = gtk4::Switch::new();
    let ipv6 = gtk4::Switch::new();
    let monitoring = gtk4::Switch::new();
    monitoring.set_active(true);
    content.append(&switch_row("Backups", &backups));
    content.append(&switch_row("IPv6", &ipv6));
    content.append(&switch_row("Monitoring", &monitoring));

    let tags = gtk4::Entry::new();
    tags.set_placeholder_text(Some("web, env:prod"));
    append_field(&content, "Tags (separados por coma)", &tags);

    let catalog_label = gtk4::Label::new(Some("Catálogos no cargados."));
    catalog_label.set_xalign(0.0);
    catalog_label.set_wrap(true);
    catalog_label.add_css_class("dim-label");
    content.append(&catalog_label);

    let summary = gtk4::Label::new(Some(
        "Completá el formulario y presioná Revisar para calcular la cotización.",
    ));
    summary.set_xalign(0.0);
    summary.set_wrap(true);
    content.append(&summary);

    let mismatch = gtk4::Label::new(Some(
        "Los campos cambiaron. Presioná Revisar para actualizar la cotización.",
    ));
    mismatch.set_xalign(0.0);
    mismatch.set_wrap(true);
    mismatch.add_css_class("warning");
    mismatch.set_visible(false);
    content.append(&mismatch);

    let duplicate = gtk4::Label::new(Some(
        "Ya existe un Droplet con ese nombre. DigitalOcean permite duplicados, pero verificá el nombre.",
    ));
    duplicate.set_xalign(0.0);
    duplicate.set_wrap(true);
    duplicate.add_css_class("warning");
    duplicate.set_visible(false);
    content.append(&duplicate);

    let error = gtk4::Label::new(None);
    error.set_xalign(0.0);
    error.set_wrap(true);
    error.add_css_class("error");
    error.set_visible(false);
    content.append(&error);

    let result = gtk4::Label::new(None);
    result.set_xalign(0.0);
    result.set_wrap(true);
    result.set_visible(false);
    content.append(&result);

    let confirm = gtk4::CheckButton::with_label(
        "Confirmo la creación con el costo mensual estimado mostrado",
    );
    confirm.set_margin_top(6);
    confirm.set_sensitive(false);
    content.append(&confirm);

    let buttons = gtk4::Box::new(Orientation::Horizontal, 8);
    let cancel_button = gtk4::Button::with_label("Cancelar");
    let review_button = gtk4::Button::with_label("Revisar y calcular");
    let create_button = gtk4::Button::with_label("Crear Droplet");
    create_button.add_css_class("suggested-action");
    create_button.set_sensitive(false);
    buttons.append(&cancel_button);
    buttons.append(&review_button);
    buttons.append(&create_button);
    content.append(&buttons);

    scroll.set_child(Some(&content));
    toolbar.set_content(Some(&scroll));
    window.set_content(Some(&toolbar));

    let form_ui = Rc::clone(ui);
    let refresh = move |_: &gtk4::Entry| refresh_create_controls(&form_ui);
    name.connect_changed(refresh);
    let form_ui = Rc::clone(ui);
    region.connect_selected_notify(move |_| refresh_create_controls(&form_ui));
    let form_ui = Rc::clone(ui);
    size.connect_selected_notify(move |_| refresh_create_controls(&form_ui));
    let form_ui = Rc::clone(ui);
    image.connect_selected_notify(move |_| refresh_create_controls(&form_ui));
    let form_ui = Rc::clone(ui);
    backups.connect_active_notify(move |_| refresh_create_controls(&form_ui));
    let form_ui = Rc::clone(ui);
    ipv6.connect_active_notify(move |_| refresh_create_controls(&form_ui));
    let form_ui = Rc::clone(ui);
    monitoring.connect_active_notify(move |_| refresh_create_controls(&form_ui));
    let form_ui = Rc::clone(ui);
    tags.connect_changed(move |_| refresh_create_controls(&form_ui));
    let form_ui = Rc::clone(ui);
    confirm.connect_toggled(move |_| refresh_create_controls(&form_ui));

    let review_ui = Rc::clone(ui);
    review_button.connect_clicked(move |_| {
        let (draft, confirm_widget) = {
            let Ok(state) = review_ui.try_borrow() else {
                return;
            };
            let Some(form) = &state.create_ui else {
                return;
            };
            if form.busy {
                return;
            }
            (form.draft(), form.confirm.clone())
        };
        confirm_widget.set_active(false);
        if let Ok(state) = review_ui.try_borrow() {
            let _ = state
                .command_tx
                .send(AppCommand::PrepareCreate(Box::new(draft)));
        }
    });

    let create_ui = Rc::clone(ui);
    create_button.connect_clicked(move |_| {
        let should_send = {
            let Ok(mut state) = create_ui.try_borrow_mut() else {
                return;
            };
            let Some(form) = &mut state.create_ui else {
                return;
            };
            if form.busy || !form.create_button.is_sensitive() {
                return;
            }
            form.busy = true;
            form.started = true;
            form.create_button.set_sensitive(false);
            form.review_button.set_sensitive(false);
            true
        };
        if should_send && let Ok(state) = create_ui.try_borrow() {
            let _ = state.command_tx.send(AppCommand::ExecuteCreate);
        }
    });

    let cancel_ui = Rc::clone(ui);
    cancel_button.connect_clicked(move |_| {
        let window = cancel_ui
            .borrow()
            .create_ui
            .as_ref()
            .map(|form| form.window.clone());
        if let Some(window) = window {
            window.close();
        }
    });

    let close_ui = Rc::clone(ui);
    window.connect_close_request(move |_| {
        let (name, started) = close_ui
            .borrow()
            .create_ui
            .as_ref()
            .map(|form| (form.name.text().to_string(), form.started))
            .unwrap_or((String::new(), true));
        if !started && let Ok(state) = close_ui.try_borrow() {
            let _ = state.command_tx.send(AppCommand::CancelCreate(name));
        }
        if let Ok(mut state) = close_ui.try_borrow_mut() {
            state.create_ui = None;
        }
        glib::Propagation::Proceed
    });

    CreateForm {
        window,
        name,
        region,
        size,
        image,
        ssh_box,
        ssh_keys: Vec::new(),
        backups,
        ipv6,
        monitoring,
        tags,
        review_button,
        create_button,
        confirm,
        catalog_label,
        summary,
        mismatch,
        duplicate,
        error,
        result,
        catalog_key: None,
        regions: Vec::new(),
        sizes: Vec::new(),
        images: Vec::new(),
        busy: false,
        started: false,
    }
}

impl CreateForm {
    fn update(&mut self, ui: &Rc<RefCell<UiState>>, model: &DashboardViewModel) {
        self.sync_catalogs(ui, &model.catalogs);

        if let Some(error) = &model.catalogs.error {
            self.catalog_label.set_label(&format!("Catálogos: {error}"));
            self.catalog_label.add_css_class("error");
        } else if let Some(fetched_at) = model.catalogs.fetched_at {
            let suffix = if model.catalogs.stale {
                " (desactualizados)"
            } else {
                ""
            };
            self.catalog_label.set_label(&format!(
                "Catálogos actualizados: {}{}",
                format::format_time(Some(fetched_at)),
                suffix
            ));
            self.catalog_label.remove_css_class("error");
        } else {
            self.catalog_label.set_label("Catálogos no cargados.");
        }

        if let Some(error) = &model.create.error {
            self.error.set_label(&error.to_string());
            self.error.set_visible(true);
        } else if let Some(error) = &model.catalogs.error {
            self.error.set_label(&error.to_string());
            self.error.set_visible(true);
        } else {
            self.error.set_visible(false);
        }

        if let Some(result) = &model.create.last_result {
            let mut label = result.message.clone();
            if result.outcome != AuditOutcome::Succeeded {
                label.push_str(" (revisá el detalle y volvé a intentar)");
            }
            self.result.set_label(&label);
            self.result.set_visible(true);
        } else {
            self.result.set_visible(false);
        }

        if let Some(quote) = &model.create.prepared {
            self.summary.set_label(&quote_summary(quote));
        } else {
            self.summary.set_label(
                "Completá el formulario y presioná Revisar para calcular la cotización.",
            );
        }
        self.duplicate
            .set_visible(model.create.duplicate_name_warning && model.create.prepared.is_some());
        self.busy = false;
    }

    fn sync_catalogs(&mut self, ui: &Rc<RefCell<UiState>>, catalogs: &CatalogViewModel) {
        let key = (
            catalogs.fetched_at,
            catalogs.sizes.len(),
            catalogs.regions.len(),
            catalogs.images.len(),
            catalogs.ssh_keys.len(),
        );
        if self.catalog_key.as_ref() == Some(&key) {
            return;
        }
        self.catalog_key = Some(key);
        self.regions = catalogs.regions.clone();
        self.sizes = catalogs.sizes.clone();
        self.images = catalogs.images.clone();

        let region_labels = self
            .regions
            .iter()
            .map(|region| format!("{} ({})", region.name, region.slug))
            .collect::<Vec<_>>();
        set_dropdown_options(&self.region, &region_labels);
        let size_labels = self
            .sizes
            .iter()
            .map(|size| {
                format!(
                    "{} — {} vCPU / {} MB / {} GB — US$ {:.2}/mes",
                    size.slug, size.vcpus, size.memory_mb, size.disk_gb, size.price_monthly_usd
                )
            })
            .collect::<Vec<_>>();
        set_dropdown_options(&self.size, &size_labels);
        let image_labels = self
            .images
            .iter()
            .map(|image| {
                format!(
                    "{} ({})",
                    image.name,
                    image.slug.clone().unwrap_or_else(|| image.id.to_string())
                )
            })
            .collect::<Vec<_>>();
        set_dropdown_options(&self.image, &image_labels);

        while let Some(child) = self.ssh_box.first_child() {
            self.ssh_box.remove(&child);
        }
        self.ssh_keys.clear();
        for key in &catalogs.ssh_keys {
            let check =
                gtk4::CheckButton::with_label(&format!("{} ({})", key.name, key.fingerprint));
            let check_ui = Rc::clone(ui);
            check.connect_toggled(move |_| refresh_create_controls(&check_ui));
            self.ssh_box.append(&check);
            self.ssh_keys.push((key.id, check));
        }
    }

    fn draft(&self) -> CreateDropletDraft {
        let region = self
            .regions
            .get(self.region.selected() as usize)
            .map(|region| region.slug.clone())
            .unwrap_or_default();
        let size = self
            .sizes
            .get(self.size.selected() as usize)
            .map(|size| size.slug.clone())
            .unwrap_or_default();
        let image = self
            .images
            .get(self.image.selected() as usize)
            .map(|image| image.slug.clone().unwrap_or_else(|| image.id.to_string()))
            .unwrap_or_default();
        let ssh_key_ids = self
            .ssh_keys
            .iter()
            .filter(|(_, check)| check.is_active())
            .map(|(id, _)| *id)
            .collect();
        let tags = self
            .tags
            .text()
            .split(',')
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
            .map(str::to_owned)
            .collect();

        CreateDropletDraft {
            name: self.name.text().to_string(),
            region,
            size_slug: size,
            image_ref: image,
            ssh_key_ids,
            backups: self.backups.is_active(),
            ipv6: self.ipv6.is_active(),
            monitoring: self.monitoring.is_active(),
            tags,
        }
    }
}

fn refresh_create_controls(ui: &Rc<RefCell<UiState>>) {
    let Ok(state) = ui.try_borrow() else {
        return;
    };
    let Some(form) = &state.create_ui else {
        return;
    };
    let Some(model) = &state.latest else {
        form.review_button.set_sensitive(false);
        form.create_button.set_sensitive(false);
        return;
    };

    let prepared = model.create.prepared.as_ref();
    let matches = prepared.is_some_and(|quote| draft_matches_quote(&form.draft(), quote));
    let writes = model.writes_enabled;
    form.review_button.set_sensitive(writes && !form.busy);
    form.confirm
        .set_sensitive(prepared.is_some() && matches && !form.busy);
    form.create_button.set_sensitive(
        writes && prepared.is_some() && matches && form.confirm.is_active() && !form.busy,
    );
    form.mismatch.set_visible(prepared.is_some() && !matches);
}

fn draft_matches_quote(draft: &CreateDropletDraft, quote: &CreateDropletQuote) -> bool {
    let request = &quote.request;
    let ssh_ids = request
        .ssh_keys
        .iter()
        .filter_map(|reference| match reference {
            SshKeyRef::Id(id) => Some(*id),
            SshKeyRef::Fingerprint(_) => None,
        })
        .collect::<Vec<_>>();
    let image_matches = match &request.image {
        ImageRef::Id(id) => draft.image_ref == id.to_string(),
        ImageRef::Slug(slug) => draft.image_ref == *slug,
    };

    request.name.as_str() == draft.name
        && request.region.as_str() == draft.region
        && request.size.as_str() == draft.size_slug
        && image_matches
        && ssh_ids == draft.ssh_key_ids
        && request.ssh_keys.len() == draft.ssh_key_ids.len()
        && request.backups == draft.backups
        && request.ipv6 == draft.ipv6
        && request.monitoring == draft.monitoring
        && request.tags == draft.tags
}

fn quote_summary(quote: &CreateDropletQuote) -> String {
    let request = &quote.request;
    let ssh_keys = request
        .ssh_keys
        .iter()
        .map(format::ssh_key_ref)
        .collect::<Vec<_>>()
        .join(", ");
    let tags = if request.tags.is_empty() {
        "—".to_owned()
    } else {
        request.tags.join(", ")
    };
    format!(
        "Nombre: {}\nRegión: {}\nTamaño: {}\nImagen: {}\nSSH keys: {}\nBackups: {} · IPv6: {} · Monitoring: {}\nTags: {}\nCosto mensual estimado: US$ {:.2}\nNo incluye backups, snapshots, transferencia ni impuestos.",
        request.name,
        request.region,
        request.size,
        format::image_ref(&request.image),
        ssh_keys,
        yes_no(request.backups),
        yes_no(request.ipv6),
        yes_no(request.monitoring),
        tags,
        quote.monthly_cost_usd
    )
}

fn build_delete_form(ui: &Rc<RefCell<UiState>>, preview: &DropletDeletionPreview) -> DeleteForm {
    let main_window = ui.borrow().window.clone();
    let window = adw::Window::builder()
        .transient_for(&main_window)
        .modal(true)
        .title("Eliminar Droplet")
        .default_width(640)
        .default_height(620)
        .build();
    let toolbar = build_toolbar("Eliminar Droplet", "DigitalOcean");
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(PolicyType::Never, PolicyType::Automatic);
    let content = gtk4::Box::new(Orientation::Vertical, 10);
    content.set_margin_top(18);
    content.set_margin_bottom(18);
    content.set_margin_start(20);
    content.set_margin_end(20);

    let preview_label = gtk4::Label::new(Some(&preview_text(preview)));
    preview_label.set_xalign(0.0);
    preview_label.set_wrap(true);
    content.append(&preview_label);

    let warning = gtk4::Label::new(Some(
        "Esta acción es irreversible y elimina el Droplet y su configuración asociada. No se reintentará automáticamente.",
    ));
    warning.set_xalign(0.0);
    warning.set_wrap(true);
    warning.add_css_class("error");
    content.append(&warning);

    let acknowledge = gtk4::CheckButton::with_label("Entiendo que la eliminación es irreversible");
    content.append(&acknowledge);

    let name_entry = gtk4::Entry::new();
    name_entry.set_placeholder_text(Some("Escribí el nombre exacto del Droplet"));
    name_entry.set_hexpand(true);
    append_field(&content, "Confirmación exacta", &name_entry);

    let error = gtk4::Label::new(None);
    error.set_xalign(0.0);
    error.set_wrap(true);
    error.add_css_class("error");
    error.set_visible(false);
    content.append(&error);

    let result = gtk4::Label::new(None);
    result.set_xalign(0.0);
    result.set_wrap(true);
    result.set_visible(false);
    content.append(&result);

    let buttons = gtk4::Box::new(Orientation::Horizontal, 8);
    let cancel_button = gtk4::Button::with_label("Cancelar");
    let delete_button = gtk4::Button::with_label("Eliminar Droplet");
    delete_button.add_css_class("destructive-action");
    delete_button.set_sensitive(false);
    buttons.append(&cancel_button);
    buttons.append(&delete_button);
    content.append(&buttons);

    scroll.set_child(Some(&content));
    toolbar.set_content(Some(&scroll));
    window.set_content(Some(&toolbar));

    let form_ui = Rc::clone(ui);
    acknowledge.connect_toggled(move |_| refresh_delete_controls(&form_ui));
    let form_ui = Rc::clone(ui);
    name_entry.connect_changed(move |_| refresh_delete_controls(&form_ui));

    let delete_ui = Rc::clone(ui);
    delete_button.connect_clicked(move |_| {
        let input = {
            let Ok(mut state) = delete_ui.try_borrow_mut() else {
                return;
            };
            let Some(form) = &mut state.delete_ui else {
                return;
            };
            if form.busy || !form.delete_button.is_sensitive() {
                return;
            }
            let Some(preview) = form.preview.clone() else {
                return;
            };
            form.busy = true;
            form.started = true;
            form.delete_button.set_sensitive(false);
            DeleteDropletInput {
                preview,
                typed_name: form.name_entry.text().to_string(),
                acknowledged_irreversible: form.acknowledge.is_active(),
            }
        };
        if let Ok(state) = delete_ui.try_borrow() {
            let _ = state
                .command_tx
                .send(AppCommand::ExecuteDelete(Box::new(input)));
        }
    });

    let cancel_ui = Rc::clone(ui);
    cancel_button.connect_clicked(move |_| {
        let window = cancel_ui
            .borrow()
            .delete_ui
            .as_ref()
            .map(|form| form.window.clone());
        if let Some(window) = window {
            window.close();
        }
    });

    let close_ui = Rc::clone(ui);
    window.connect_close_request(move |_| {
        let (preview, started) = close_ui
            .borrow()
            .delete_ui
            .as_ref()
            .map(|form| (form.preview.clone(), form.started))
            .unwrap_or((None, true));
        if !started
            && let Some(preview) = preview
            && let Ok(state) = close_ui.try_borrow()
        {
            let _ = state
                .command_tx
                .send(AppCommand::CancelDelete(Some(Box::new(preview))));
        }
        if let Ok(mut state) = close_ui.try_borrow_mut() {
            state.delete_ui = None;
        }
        glib::Propagation::Proceed
    });

    DeleteForm {
        window,
        preview_label,
        acknowledge,
        name_entry,
        delete_button,
        error,
        result,
        preview: Some(preview.clone()),
        busy: false,
        started: false,
    }
}

impl DeleteForm {
    fn update(&mut self, model: &DashboardViewModel) {
        if let Some(preview) = &model.delete.preview {
            if self.preview.as_ref() != Some(preview) {
                self.preview = Some(preview.clone());
                self.preview_label.set_label(&preview_text(preview));
                self.acknowledge.set_active(false);
                self.name_entry.set_text("");
            }
        } else if model
            .delete
            .last_result
            .as_ref()
            .is_some_and(|result| result.outcome == AuditOutcome::Succeeded)
        {
            self.preview = None;
        }

        if let Some(error) = &model.delete.error {
            self.error.set_label(&error.to_string());
            self.error.set_visible(true);
        } else {
            self.error.set_visible(false);
        }
        if let Some(result) = &model.delete.last_result {
            self.result.set_label(&result.message);
            self.result.set_visible(true);
        } else {
            self.result.set_visible(false);
        }
        self.busy = false;
    }
}

fn refresh_delete_controls(ui: &Rc<RefCell<UiState>>) {
    let Ok(state) = ui.try_borrow() else {
        return;
    };
    let Some(form) = &state.delete_ui else {
        return;
    };
    let writes = state
        .latest
        .as_ref()
        .map(|model| model.writes_enabled)
        .unwrap_or(false);
    let Some(preview) = &form.preview else {
        form.delete_button.set_sensitive(false);
        return;
    };

    let exact = form.name_entry.text().as_str() == preview.name;
    form.delete_button
        .set_sensitive(writes && form.acknowledge.is_active() && exact && !form.busy);
    form.acknowledge.set_sensitive(!form.busy);
    form.name_entry.set_sensitive(!form.busy);
}

fn preview_from_view(view: &DropletView) -> DropletDeletionPreview {
    let summary = &view.summary;
    DropletDeletionPreview {
        id: summary.id,
        name: summary.name.clone(),
        ip_v4: summary.ip_v4,
        region: summary.region.clone(),
        size_slug: summary.size_slug.clone(),
        monthly_cost_usd: summary.monthly_cost_usd,
    }
}

fn preview_text(preview: &DropletDeletionPreview) -> String {
    format!(
        "Nombre: {}\nID: {}\nIP: {}\nRegión: {}\nTamaño: {}\nCosto mensual estimado: US$ {:.2}",
        preview.name,
        preview.id.0,
        preview
            .ip_v4
            .map(|ip| ip.to_string())
            .unwrap_or_else(|| "—".to_owned()),
        preview.region,
        preview.size_slug,
        preview.monthly_cost_usd
    )
}

fn build_toolbar(title: &str, subtitle: &str) -> adw::ToolbarView {
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::WindowTitle::new(title, subtitle)));
    toolbar.add_top_bar(&header);
    toolbar
}

fn append_field(content: &gtk4::Box, text: &str, widget: &impl IsA<gtk4::Widget>) {
    let label = gtk4::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_margin_top(6);
    content.append(&label);
    content.append(widget);
}

fn switch_row(label: &str, switch: &gtk4::Switch) -> gtk4::Box {
    let row = gtk4::Box::new(Orientation::Horizontal, 12);
    let label = gtk4::Label::new(Some(label));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    switch.set_halign(Align::End);
    row.append(&label);
    row.append(switch);
    row
}

fn set_dropdown_options(dropdown: &gtk4::DropDown, labels: &[String]) {
    let refs = labels.iter().map(String::as_str).collect::<Vec<_>>();
    let model = gtk4::StringList::new(&refs);
    dropdown.set_model(Some(&model));
    if !labels.is_empty() {
        dropdown.set_selected(0);
    }
}

fn yes_no(value: bool) -> &'static str {
    if value { "Sí" } else { "No" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dropletspv_domain::{
        CreateDropletRequest, DropletId, DropletName, ImageRef, RegionSlug, SizeSlug, SshKeyRef,
    };
    use rust_decimal::Decimal;
    use std::net::Ipv4Addr;
    use time::OffsetDateTime;

    fn quote() -> CreateDropletQuote {
        let request = CreateDropletRequest {
            name: DropletName::new("web-01").unwrap(),
            region: RegionSlug::new("nyc3").unwrap(),
            size: SizeSlug::new("s-1vcpu-1gb").unwrap(),
            image: ImageRef::from_slug("ubuntu-24-04-x64").unwrap(),
            ssh_keys: vec![SshKeyRef::from_id(7).unwrap()],
            backups: false,
            ipv6: false,
            monitoring: true,
            tags: vec!["web".to_owned()],
        };
        CreateDropletQuote::new(request, Decimal::new(600, 2), OffsetDateTime::UNIX_EPOCH).unwrap()
    }

    fn draft() -> CreateDropletDraft {
        CreateDropletDraft {
            name: "web-01".to_owned(),
            region: "nyc3".to_owned(),
            size_slug: "s-1vcpu-1gb".to_owned(),
            image_ref: "ubuntu-24-04-x64".to_owned(),
            ssh_key_ids: vec![7],
            backups: false,
            ipv6: false,
            monitoring: true,
            tags: vec!["web".to_owned()],
        }
    }

    #[test]
    fn quote_matches_only_the_reviewed_draft() {
        let quote = quote();
        assert!(draft_matches_quote(&draft(), &quote));

        let mut changed = draft();
        changed.name = "web-02".to_owned();
        assert!(!draft_matches_quote(&changed, &quote));

        let mut changed = draft();
        changed.ssh_key_ids.clear();
        assert!(!draft_matches_quote(&changed, &quote));

        let mut changed = draft();
        changed.tags.push("env:prod".to_owned());
        assert!(!draft_matches_quote(&changed, &quote));
    }

    #[test]
    fn quote_summary_includes_plan_price_and_exclusions() {
        let summary = quote_summary(&quote());
        assert!(summary.contains("Costo mensual estimado: US$ 6.00"));
        assert!(summary.contains("No incluye backups, snapshots"));
        assert!(summary.contains("SSH keys: id 7"));
    }

    #[test]
    fn deletion_preview_shows_all_required_fields() {
        let preview = DropletDeletionPreview {
            id: DropletId(42),
            name: "web-01".to_owned(),
            ip_v4: Some(Ipv4Addr::new(203, 0, 113, 10)),
            region: "nyc3".to_owned(),
            size_slug: "s-1vcpu-1gb".to_owned(),
            monthly_cost_usd: Decimal::new(600, 2),
        };
        let text = preview_text(&preview);
        assert!(text.contains("ID: 42"));
        assert!(text.contains("IP: 203.0.113.10"));
        assert!(text.contains("Región: nyc3"));
        assert!(text.contains("US$ 6.00"));
    }
}
