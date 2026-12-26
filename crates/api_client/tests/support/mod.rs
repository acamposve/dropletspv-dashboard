#![allow(dead_code)]

use std::sync::Arc;
use std::time::Duration;

use dropletspv_api_client::{ClientConfig, DigitalOceanClient, RetryPolicy};
use dropletspv_domain::{
    Clock, CreateDropletRequest, DeleteDropletConfirmation, DigitalOceanToken,
    DropletDeletionPreview, DropletId, DropletName, ImageRef, RegionSlug, SizeSlug, SshKeyRef,
    SystemClock,
};
use reqwest::Url;
use rust_decimal::Decimal;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use wiremock::ResponseTemplate;

pub const TOKEN: &str = "dop_v1_fake_api_client_test_token_never_real";

pub const DROPLETS_PAGE1: &str = include_str!("../fixtures/droplets_page1.json");
pub const DROPLETS_PAGE2: &str = include_str!("../fixtures/droplets_page2.json");
pub const DROPLETS_GPU: &str = include_str!("../fixtures/droplets_gpu.json");
pub const DROPLET: &str = include_str!("../fixtures/droplet.json");
pub const DROPLETS_BY_NAME: &str = include_str!("../fixtures/droplets_by_name.json");
pub const CREATE_DROPLET: &str = include_str!("../fixtures/create_droplet.json");
pub const SIZES: &str = include_str!("../fixtures/sizes.json");
pub const REGIONS: &str = include_str!("../fixtures/regions.json");
pub const IMAGES: &str = include_str!("../fixtures/images.json");
pub const SSH_KEYS: &str = include_str!("../fixtures/ssh_keys.json");
pub const BACKUPS: &str = include_str!("../fixtures/backups.json");
pub const SNAPSHOTS: &str = include_str!("../fixtures/snapshots.json");
pub const BACKUP_POLICY: &str = include_str!("../fixtures/backup_policy.json");
pub const ACTION: &str = include_str!("../fixtures/action.json");

pub const MONITORING_CPU: &str = include_str!("../fixtures/monitoring/cpu.json");
pub const MONITORING_MEMORY_TOTAL: &str = include_str!("../fixtures/monitoring/memory_total.json");
pub const MONITORING_MEMORY_AVAILABLE: &str =
    include_str!("../fixtures/monitoring/memory_available.json");
pub const MONITORING_FILESYSTEM_FREE: &str =
    include_str!("../fixtures/monitoring/filesystem_free.json");
pub const MONITORING_FILESYSTEM_SIZE: &str =
    include_str!("../fixtures/monitoring/filesystem_size.json");
pub const MONITORING_LOAD_1: &str = include_str!("../fixtures/monitoring/load_1.json");
pub const MONITORING_LOAD_5: &str = include_str!("../fixtures/monitoring/load_5.json");
pub const MONITORING_LOAD_15: &str = include_str!("../fixtures/monitoring/load_15.json");
pub const MONITORING_EMPTY: &str = include_str!("../fixtures/monitoring/empty.json");

pub fn fake_token() -> DigitalOceanToken {
    DigitalOceanToken::new(TOKEN).expect("the fake test token is valid")
}

pub fn fast_retry(max_attempts: u32) -> RetryPolicy {
    RetryPolicy {
        max_attempts,
        base_delay: Duration::ZERO,
        max_delay: Duration::from_secs(120),
        jitter_percent: 0,
    }
}

pub fn test_config(server: &wiremock::MockServer, retry: RetryPolicy) -> ClientConfig {
    ClientConfig {
        base_url: Url::parse(&server.uri()).expect("the mock server URL is valid"),
        allow_insecure_http: true,
        retry,
        timeout: Duration::from_secs(5),
        clock: Arc::new(SystemClock),
        ..ClientConfig::default()
    }
}

pub fn client(server: &wiremock::MockServer, retry: RetryPolicy) -> DigitalOceanClient {
    DigitalOceanClient::with_config(fake_token(), test_config(server, retry))
        .expect("the test client configuration is valid")
}

pub fn client_with_timeout(
    server: &wiremock::MockServer,
    retry: RetryPolicy,
    timeout: Duration,
) -> DigitalOceanClient {
    let mut config = test_config(server, retry);
    config.timeout = timeout;
    DigitalOceanClient::with_config(fake_token(), config)
        .expect("the test client configuration is valid")
}

pub fn json_response(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body, "application/json")
}

pub fn authorization_header() -> String {
    format!("Bearer {TOKEN}")
}

pub fn create_request() -> CreateDropletRequest {
    CreateDropletRequest {
        name: DropletName::new("web-01").expect("valid name"),
        region: RegionSlug::new("nyc3").expect("valid region"),
        size: SizeSlug::new("s-1vcpu-1gb").expect("valid size"),
        image: ImageRef::from_slug("ubuntu-24-04-x64").expect("valid image"),
        ssh_keys: vec![SshKeyRef::from_id(10).expect("valid key")],
        backups: true,
        ipv6: false,
        monitoring: true,
        tags: vec!["web".to_owned()],
    }
}

pub fn at(value: &str) -> OffsetDateTime {
    OffsetDateTime::parse(value, &Rfc3339).expect("valid RFC3339 test timestamp")
}

pub fn delete_confirmation() -> DeleteDropletConfirmation {
    DeleteDropletConfirmation {
        preview: DropletDeletionPreview {
            id: DropletId(1),
            name: "web-01".to_owned(),
            ip_v4: Some("203.0.113.10".parse().expect("valid documentation IPv4")),
            region: "nyc3".to_owned(),
            size_slug: "s-1vcpu-1gb".to_owned(),
            monthly_cost_usd: Decimal::new(600, 2),
        },
        typed_name: "web-01".to_owned(),
        acknowledged_irreversible: true,
        confirmed_at: at("2026-01-05T00:00:00Z"),
    }
}

pub struct FixedClock {
    now: OffsetDateTime,
}

impl FixedClock {
    pub fn new(now: OffsetDateTime) -> Self {
        Self { now }
    }
}

impl Clock for FixedClock {
    fn now(&self) -> OffsetDateTime {
        self.now
    }
}
