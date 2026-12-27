use dropletspv_domain::{
    ActionStatus, AlertLevel, AlertMetric, BackupStatus, DropletStatus, ImageRef, LoadAverage,
    SshKeyRef, Staleness,
};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// Formats a UTC timestamp or a placeholder.
pub fn format_time(value: Option<OffsetDateTime>) -> String {
    match value {
        Some(value) => value.format(&Rfc3339).unwrap_or_else(|_| value.to_string()),
        None => "—".to_owned(),
    }
}

/// Formats a percentage, including the missing-value placeholder.
pub fn format_percent(value: Option<f64>) -> String {
    match value {
        Some(value) => format!("{value:.1}%"),
        None => "—".to_owned(),
    }
}

/// Formats the three load averages.
pub fn format_load(value: Option<&LoadAverage>) -> String {
    match value {
        Some(value) => format!(
            "{:.2} / {:.2} / {:.2}",
            value.one, value.five, value.fifteen
        ),
        None => "—".to_owned(),
    }
}

/// Formats a duration as minutes and optional seconds.
pub fn format_duration_minutes(value: time::Duration) -> String {
    let minutes = value.whole_minutes();
    let seconds = value.whole_seconds() % 60;
    if seconds == 0 {
        format!("{minutes} min")
    } else {
        format!("{minutes} min {seconds} s")
    }
}

/// Human label for a Droplet status.
pub fn droplet_status(status: &DropletStatus) -> String {
    match status {
        DropletStatus::New => "Nuevo".to_owned(),
        DropletStatus::Active => "Activo".to_owned(),
        DropletStatus::Off => "Apagado".to_owned(),
        DropletStatus::Archive => "Archivado".to_owned(),
        DropletStatus::Unknown(value) if value.trim().is_empty() => "Desconocido".to_owned(),
        DropletStatus::Unknown(value) => value.clone(),
    }
}

/// Human label for backup health.
pub const fn backup_status(status: BackupStatus) -> &'static str {
    match status {
        BackupStatus::Disabled => "Deshabilitados",
        BackupStatus::Pending => "Pendientes",
        BackupStatus::Current => "Al día",
        BackupStatus::Overdue => "Vencidos",
        BackupStatus::Unknown => "Desconocido",
    }
}

/// Contract label for freshness.
pub const fn staleness(status: Staleness) -> &'static str {
    match status {
        Staleness::Fresh => "FRESH",
        Staleness::Stale => "STALE",
        Staleness::Unavailable => "UNAVAILABLE",
    }
}

/// Human label for an alert level.
pub const fn alert_level(level: AlertLevel) -> &'static str {
    match level {
        AlertLevel::Ok => "OK",
        AlertLevel::Warning => "Advertencia",
        AlertLevel::Critical => "Crítico",
    }
}

/// Human label for an alert metric.
pub const fn metric_name(metric: AlertMetric) -> &'static str {
    match metric {
        AlertMetric::Cpu => "CPU",
        AlertMetric::Memory => "Memoria",
        AlertMetric::Disk => "Disco",
    }
}

/// Adwaita CSS class for an alert level.
pub const fn alert_css(level: AlertLevel) -> &'static str {
    match level {
        AlertLevel::Ok => "success",
        AlertLevel::Warning => "warning",
        AlertLevel::Critical => "error",
    }
}

/// Human label for a tracked DigitalOcean action.
pub fn action_status(status: &ActionStatus) -> &'static str {
    match status {
        ActionStatus::InProgress => "en progreso",
        ActionStatus::Completed => "completada",
        ActionStatus::Errored => "con error",
        ActionStatus::Unknown(_) => "desconocida",
    }
}

/// Human label for an image reference.
pub fn image_ref(reference: &ImageRef) -> String {
    match reference {
        ImageRef::Id(id) => format!("id {id}"),
        ImageRef::Slug(slug) => slug.clone(),
    }
}

/// Human label for an SSH key reference.
pub fn ssh_key_ref(reference: &SshKeyRef) -> String {
    match reference {
        SshKeyRef::Id(id) => format!("id {id}"),
        SshKeyRef::Fingerprint(fingerprint) => fingerprint.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::Duration as TimeDuration;

    #[test]
    fn formats_missing_and_present_values() {
        assert_eq!(format_time(None), "—");
        assert_eq!(format_percent(None), "—");
        assert_eq!(format_percent(Some(42.25)), "42.2%");
        assert_eq!(format_load(None), "—");
        assert_eq!(
            format_load(Some(&LoadAverage {
                one: 0.1,
                five: 0.2,
                fifteen: 0.3,
            })),
            "0.10 / 0.20 / 0.30"
        );
    }

    #[test]
    fn formats_time_as_utc_rfc3339() {
        assert_eq!(
            format_time(Some(OffsetDateTime::UNIX_EPOCH)),
            "1970-01-01T00:00:00Z"
        );
    }

    #[test]
    fn formats_durations() {
        assert_eq!(format_duration_minutes(TimeDuration::minutes(3)), "3 min");
        assert_eq!(
            format_duration_minutes(TimeDuration::seconds(90)),
            "1 min 30 s"
        );
    }

    #[test]
    fn labels_match_the_contract() {
        assert_eq!(staleness(Staleness::Fresh), "FRESH");
        assert_eq!(staleness(Staleness::Stale), "STALE");
        assert_eq!(staleness(Staleness::Unavailable), "UNAVAILABLE");
        assert_eq!(backup_status(BackupStatus::Overdue), "Vencidos");
        assert_eq!(alert_level(AlertLevel::Critical), "Crítico");
        assert_eq!(metric_name(AlertMetric::Disk), "Disco");
        assert_eq!(alert_css(AlertLevel::Critical), "error");
        assert_eq!(droplet_status(&DropletStatus::Active), "Activo");
        assert_eq!(action_status(&ActionStatus::Completed), "completada");
        assert_eq!(image_ref(&ImageRef::from_slug("ubuntu").unwrap()), "ubuntu");
        assert_eq!(ssh_key_ref(&SshKeyRef::from_id(7).unwrap()), "id 7");
    }
}
