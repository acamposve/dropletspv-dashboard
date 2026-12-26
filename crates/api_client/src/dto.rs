use serde::Deserialize;
use serde_json::Number;
use time::OffsetDateTime;

use crate::pagination::PageResponse;

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct DropletDto {
    pub id: u64,
    pub name: String,
    pub status: String,
    pub memory: u32,
    pub vcpus: u32,
    pub disk: u32,
    pub size_slug: String,
    pub size: SizeDto,
    pub region: RegionRefDto,
    pub networks: NetworksDto,
    pub tags: Vec<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct SizeDto {
    pub slug: String,
    pub vcpus: u32,
    pub memory: u32,
    pub disk: u32,
    pub price_monthly: Number,
    #[serde(default)]
    pub regions: Vec<String>,
    pub available: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct RegionRefDto {
    pub slug: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct NetworksDto {
    #[serde(default)]
    pub v4: Vec<NetworkV4Dto>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct NetworkV4Dto {
    #[serde(default)]
    pub ip_address: Option<String>,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct RegionDto {
    pub slug: String,
    pub name: String,
    pub available: bool,
    #[serde(default)]
    pub sizes: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ImageDto {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default)]
    pub distribution: Option<String>,
    #[serde(default)]
    pub regions: Vec<String>,
    #[serde(default)]
    pub status: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct SshKeyDto {
    pub id: u64,
    pub name: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub(crate) enum FlexibleId {
    Number(u64),
    Text(String),
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct BackupDto {
    pub id: FlexibleId,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct SnapshotDto {
    pub id: FlexibleId,
    pub name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct BackupPolicyResponse {
    pub policy: BackupPolicyDto,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct BackupPolicyDto {
    pub backup_enabled: bool,
    #[serde(default)]
    pub backup_policy: Option<BackupPolicyDetailDto>,
    #[serde(default)]
    pub next_backup_window: Option<BackupWindowDto>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct BackupPolicyDetailDto {
    #[serde(default)]
    pub plan: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct BackupWindowDto {
    #[serde(with = "time::serde::rfc3339")]
    pub start: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub end: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ActionResponse {
    pub action: ActionDto,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ActionDto {
    pub id: u64,
    pub status: String,
    #[serde(default)]
    pub resource_id: Option<u64>,
    #[serde(default)]
    pub resource_type: Option<String>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub started_at: Option<OffsetDateTime>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub completed_at: Option<OffsetDateTime>,
    #[serde(default, rename = "type")]
    pub action_type: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ActionLinkDto {
    pub id: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct PagesDto {
    #[serde(default)]
    pub next: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct LinksDto {
    #[serde(default)]
    pub pages: Option<PagesDto>,
    #[serde(default)]
    pub next: Option<String>,
    #[serde(default)]
    pub actions: Option<Vec<ActionLinkDto>>,
}

impl LinksDto {
    pub(crate) fn has_next(&self) -> bool {
        self.pages
            .as_ref()
            .and_then(|pages| pages.next.as_ref())
            .is_some()
            || self.next.is_some()
    }

    pub(crate) fn action_ids(&self) -> Vec<u64> {
        self.actions
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(|action| action.id)
            .collect()
    }
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct DropletsResponse {
    pub droplets: Vec<DropletDto>,
    #[serde(default)]
    pub links: Option<LinksDto>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct DropletResponse {
    pub droplet: DropletDto,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct CreateDropletResponse {
    pub droplet: DropletDto,
    #[serde(default)]
    pub links: Option<LinksDto>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct SizesResponse {
    pub sizes: Vec<SizeDto>,
    #[serde(default)]
    pub links: Option<LinksDto>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct RegionsResponse {
    pub regions: Vec<RegionDto>,
    #[serde(default)]
    pub links: Option<LinksDto>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ImagesResponse {
    pub images: Vec<ImageDto>,
    #[serde(default)]
    pub links: Option<LinksDto>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct SshKeysResponse {
    pub ssh_keys: Vec<SshKeyDto>,
    #[serde(default)]
    pub links: Option<LinksDto>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct BackupsResponse {
    pub backups: Vec<BackupDto>,
    #[serde(default)]
    pub links: Option<LinksDto>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct SnapshotsResponse {
    pub snapshots: Vec<SnapshotDto>,
    #[serde(default)]
    pub links: Option<LinksDto>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ErrorBody {
    #[serde(default)]
    pub request_id: Option<String>,
}

impl PageResponse for DropletsResponse {
    type Item = DropletDto;

    fn into_items(self) -> (Vec<Self::Item>, bool) {
        let has_next = self.links.as_ref().is_some_and(LinksDto::has_next);
        (self.droplets, has_next)
    }
}

impl PageResponse for SizesResponse {
    type Item = SizeDto;

    fn into_items(self) -> (Vec<Self::Item>, bool) {
        let has_next = self.links.as_ref().is_some_and(LinksDto::has_next);
        (self.sizes, has_next)
    }
}

impl PageResponse for RegionsResponse {
    type Item = RegionDto;

    fn into_items(self) -> (Vec<Self::Item>, bool) {
        let has_next = self.links.as_ref().is_some_and(LinksDto::has_next);
        (self.regions, has_next)
    }
}

impl PageResponse for ImagesResponse {
    type Item = ImageDto;

    fn into_items(self) -> (Vec<Self::Item>, bool) {
        let has_next = self.links.as_ref().is_some_and(LinksDto::has_next);
        (self.images, has_next)
    }
}

impl PageResponse for SshKeysResponse {
    type Item = SshKeyDto;

    fn into_items(self) -> (Vec<Self::Item>, bool) {
        let has_next = self.links.as_ref().is_some_and(LinksDto::has_next);
        (self.ssh_keys, has_next)
    }
}

impl PageResponse for BackupsResponse {
    type Item = BackupDto;

    fn into_items(self) -> (Vec<Self::Item>, bool) {
        let has_next = self.links.as_ref().is_some_and(LinksDto::has_next);
        (self.backups, has_next)
    }
}

impl PageResponse for SnapshotsResponse {
    type Item = SnapshotDto;

    fn into_items(self) -> (Vec<Self::Item>, bool) {
        let has_next = self.links.as_ref().is_some_and(LinksDto::has_next);
        (self.snapshots, has_next)
    }
}
