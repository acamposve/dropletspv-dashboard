use std::collections::HashSet;
use std::fmt;
use std::net::Ipv4Addr;
use std::str::FromStr;

use dropletspv_domain::{
    Action, ActionStatus, Backup, BackupPolicy, BackupWindow, DropletId, DropletStatus,
    DropletSummary, Image, Region, Size, Snapshot, SshKey,
};
use rust_decimal::Decimal;
use serde_json::Number;

use crate::dto::{
    ActionDto, BackupDto, BackupPolicyDto, BackupWindowDto, DropletDto, FlexibleId, ImageDto,
    RegionDto, SizeDto, SnapshotDto, SshKeyDto,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MappingError {
    message: String,
}

impl MappingError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for MappingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

type MappingResult<T> = Result<T, MappingError>;

pub(crate) fn droplet(dto: DropletDto) -> MappingResult<DropletSummary> {
    let DropletDto {
        id,
        name,
        status,
        memory,
        vcpus,
        disk,
        size_slug,
        size,
        region,
        networks,
        tags,
        created_at: _,
    } = dto;

    let ip_v4 = networks
        .v4
        .iter()
        .filter(|network| network.kind == "public")
        .filter_map(|network| network.ip_address.as_deref())
        .next()
        .map(|raw| raw.parse::<Ipv4Addr>())
        .transpose()
        .map_err(|_| MappingError::new("public IPv4 address is invalid"))?;

    let mut seen = HashSet::new();
    let tags = tags
        .into_iter()
        .filter(|tag| seen.insert(tag.clone()))
        .collect();

    let summary = DropletSummary {
        id: DropletId(id),
        name,
        status: map_status(status),
        region: region.slug,
        size_slug,
        vcpus,
        memory_mb: memory,
        disk_gb: disk,
        ip_v4,
        tags,
        monthly_cost_usd: parse_decimal(&size.price_monthly)?,
        backup_status: dropletspv_domain::BackupStatus::Unknown,
        last_backup_at: None,
        last_snapshot_at: None,
    };
    summary
        .validate()
        .map_err(|error| MappingError::new(error.to_string()))?;

    Ok(summary)
}

pub(crate) fn size(dto: SizeDto) -> MappingResult<Size> {
    require_non_empty(&dto.slug, "size slug")?;
    if dto.vcpus == 0 || dto.memory == 0 || dto.disk == 0 {
        return Err(MappingError::new("size resources must be positive"));
    }
    let price = parse_decimal(&dto.price_monthly)?;
    if price.is_sign_negative() {
        return Err(MappingError::new("size monthly price must not be negative"));
    }

    Ok(Size {
        slug: dto.slug,
        vcpus: dto.vcpus,
        memory_mb: dto.memory,
        disk_gb: dto.disk,
        price_monthly_usd: price,
        regions: dto.regions,
        available: dto.available,
    })
}

pub(crate) fn region(dto: RegionDto) -> MappingResult<Region> {
    require_non_empty(&dto.slug, "region slug")?;
    require_non_empty(&dto.name, "region name")?;

    Ok(Region {
        slug: dto.slug,
        name: dto.name,
        available: dto.available,
        sizes: dto.sizes,
    })
}

pub(crate) fn image(dto: ImageDto) -> MappingResult<Image> {
    if dto.id == 0 {
        return Err(MappingError::new("image id must be positive"));
    }
    require_non_empty(&dto.name, "image name")?;

    Ok(Image {
        id: dto.id,
        name: dto.name,
        slug: dto.slug,
        distribution: dto.distribution,
        regions: dto.regions,
        available: dto.status.as_deref() == Some("available"),
    })
}

pub(crate) fn ssh_key(dto: SshKeyDto) -> MappingResult<SshKey> {
    if dto.id == 0 {
        return Err(MappingError::new("SSH key id must be positive"));
    }
    require_non_empty(&dto.name, "SSH key name")?;
    require_non_empty(&dto.fingerprint, "SSH key fingerprint")?;

    Ok(SshKey {
        id: dto.id,
        name: dto.name,
        fingerprint: dto.fingerprint,
    })
}

pub(crate) fn backup(dto: BackupDto) -> MappingResult<Backup> {
    let id = flexible_id(dto.id, "backup id")?;

    Ok(Backup {
        id,
        name: dto.name,
        created_at: dto.created_at,
    })
}

pub(crate) fn snapshot(dto: SnapshotDto) -> MappingResult<Snapshot> {
    let id = flexible_id(dto.id, "snapshot id")?;
    require_non_empty(&dto.name, "snapshot name")?;

    Ok(Snapshot {
        id,
        name: dto.name,
        created_at: dto.created_at,
    })
}

pub(crate) fn backup_policy(dto: BackupPolicyDto) -> MappingResult<BackupPolicy> {
    let plan = dto
        .backup_policy
        .and_then(|policy| policy.plan)
        .filter(|plan| !plan.trim().is_empty());
    let next_backup_window = dto.next_backup_window.map(backup_window).transpose()?;

    Ok(BackupPolicy {
        backup_enabled: dto.backup_enabled,
        plan,
        next_backup_window,
    })
}

fn backup_window(dto: BackupWindowDto) -> MappingResult<BackupWindow> {
    if dto.start > dto.end {
        return Err(MappingError::new(
            "backup window start must not be after its end",
        ));
    }

    Ok(BackupWindow {
        start: dto.start,
        end: dto.end,
    })
}

pub(crate) fn action(dto: ActionDto) -> MappingResult<Action> {
    if dto.id == 0 {
        return Err(MappingError::new("action id must be positive"));
    }

    Ok(Action {
        id: dto.id,
        status: action_status(&dto.status),
        resource_id: dto.resource_id,
        resource_type: dto.resource_type,
        started_at: dto.started_at,
        completed_at: dto.completed_at,
        action_type: dto.action_type,
    })
}

fn map_status(status: String) -> DropletStatus {
    match status.as_str() {
        "new" => DropletStatus::New,
        "active" => DropletStatus::Active,
        "off" => DropletStatus::Off,
        "archive" => DropletStatus::Archive,
        _ => DropletStatus::Unknown(status),
    }
}

fn action_status(status: &str) -> ActionStatus {
    match status {
        "in-progress" => ActionStatus::InProgress,
        "completed" => ActionStatus::Completed,
        "errored" => ActionStatus::Errored,
        other => ActionStatus::Unknown(other.to_owned()),
    }
}

fn parse_decimal(number: &Number) -> MappingResult<Decimal> {
    Decimal::from_str(&number.to_string())
        .map_err(|_| MappingError::new("monthly price is not a valid decimal"))
}

fn flexible_id(id: FlexibleId, field: &'static str) -> MappingResult<u64> {
    let parsed = match id {
        FlexibleId::Number(value) => value,
        FlexibleId::Text(value) => value
            .parse::<u64>()
            .map_err(|_| MappingError::new(format!("{field} is not a valid integer")))?,
    };
    if parsed == 0 {
        return Err(MappingError::new(format!("{field} must be positive")));
    }
    Ok(parsed)
}

fn require_non_empty(value: &str, field: &'static str) -> MappingResult<()> {
    if value.trim().is_empty() {
        return Err(MappingError::new(format!("{field} must not be empty")));
    }
    Ok(())
}
