use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use dropletspv_domain::{
    Action, ApiError, ApiErrorKind, Backup, BackupPolicy, Clock, CreateDropletOutcome,
    CreateDropletRequest, CreationReconciliation, DeleteDropletConfirmation,
    DeletionReconciliation, DigitalOceanApi, DigitalOceanToken, DropletId, DropletName,
    DropletSummary, Image, Region, Size, Snapshot, SshKey, SystemClock,
};
use dropletspv_metrics::{
    MonitoringBundle, MonitoringResponse, MonitoringWindow, NormalizedMetrics, normalize,
};
use dropletspv_observability::redact;
use reqwest::header::{ACCEPT, HeaderMap};
use reqwest::{Method, RequestBuilder, Response, StatusCode, Url};
use serde::de::DeserializeOwned;
use time::OffsetDateTime;
use tracing::{debug, warn};

use crate::dto::{
    ActionResponse, BackupsResponse, CreateDropletResponse, DropletDto, DropletResponse,
    DropletsResponse, ErrorBody, ImagesResponse, RegionsResponse, SizesResponse, SnapshotsResponse,
    SshKeysResponse,
};
use crate::mapping::{self, MappingError};
use crate::pagination::PageResponse;
use crate::rate_limit::RateLimiter;
use crate::retry::{RetryPolicy, server_retry_delay};

const API_BASE_URL: &str = "https://api.digitalocean.com";
const DEFAULT_USER_AGENT: &str = concat!("dropletspv-dashboard/", env!("CARGO_PKG_VERSION"));

/// Configuration for the DigitalOcean HTTP adapter.
#[derive(Clone)]
pub struct ClientConfig {
    pub base_url: Url,
    pub allow_insecure_http: bool,
    pub timeout: Duration,
    pub user_agent: String,
    pub max_pages: usize,
    pub retry: RetryPolicy,
    pub clock: Arc<dyn Clock>,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            base_url: Url::parse(API_BASE_URL).expect("the default DigitalOcean URL is valid"),
            allow_insecure_http: false,
            timeout: Duration::from_secs(30),
            user_agent: DEFAULT_USER_AGENT.to_owned(),
            max_pages: 50,
            retry: RetryPolicy::default(),
            clock: Arc::new(SystemClock),
        }
    }
}

/// DigitalOcean API v2 client.
#[derive(Clone)]
pub struct DigitalOceanClient {
    http: reqwest::Client,
    base_url: Url,
    token: DigitalOceanToken,
    retry: RetryPolicy,
    max_pages: usize,
    clock: Arc<dyn Clock>,
    rate_limiter: Arc<RateLimiter>,
}

struct Parsed<T> {
    value: T,
    request_id: Option<String>,
}

struct Paged<T> {
    items: Vec<T>,
    request_id: Option<String>,
}

impl DigitalOceanClient {
    /// Builds a client with the production HTTPS configuration.
    pub fn new(token: DigitalOceanToken) -> Result<Self, ApiError> {
        Self::with_config(token, ClientConfig::default())
    }

    /// Builds a client with an explicit configuration.
    pub fn with_config(token: DigitalOceanToken, config: ClientConfig) -> Result<Self, ApiError> {
        if config.base_url.scheme() != "https" && !config.allow_insecure_http {
            return Err(config_error(
                "the DigitalOcean base URL must use HTTPS unless explicitly overridden",
            ));
        }
        if config.base_url.host_str().is_none() {
            return Err(config_error(
                "the DigitalOcean base URL must include a host",
            ));
        }
        if config.max_pages == 0 {
            return Err(config_error("max_pages must be positive"));
        }
        if config.retry.max_attempts == 0 {
            return Err(config_error("retry max_attempts must be positive"));
        }

        let http = reqwest::Client::builder()
            .timeout(config.timeout)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(&config.user_agent)
            .build()
            .map_err(|error| config_error(format!("could not build the HTTP client: {error}")))?;

        Ok(Self {
            http,
            base_url: config.base_url,
            token,
            retry: config.retry,
            max_pages: config.max_pages,
            clock: config.clock,
            rate_limiter: Arc::new(RateLimiter::new()),
        })
    }

    /// Fetches and normalizes the Monitoring bundle for one Droplet.
    ///
    /// A successful HTTP response with no telemetry is normalized to
    /// `Unavailable`; HTTP failures are returned as [`ApiError`] so the
    /// metrics service can apply the SQLite fallback.
    pub async fn fetch_metrics_snapshot(
        &self,
        droplet_id: DropletId,
        window: MonitoringWindow,
    ) -> Result<NormalizedMetrics, ApiError> {
        let cpu = self
            .monitoring_response(
                "get_droplet_cpu_metrics",
                "/v2/monitoring/metrics/droplet/cpu",
                droplet_id,
                window,
            )
            .await?;
        let memory_total = self
            .monitoring_response(
                "get_droplet_memory_total_metrics",
                "/v2/monitoring/metrics/droplet/memory_total",
                droplet_id,
                window,
            )
            .await?;
        let memory_available = self
            .monitoring_response(
                "get_droplet_memory_available_metrics",
                "/v2/monitoring/metrics/droplet/memory_available",
                droplet_id,
                window,
            )
            .await?;
        let filesystem_free = self
            .monitoring_response(
                "get_droplet_filesystem_free_metrics",
                "/v2/monitoring/metrics/droplet/filesystem_free",
                droplet_id,
                window,
            )
            .await?;
        let filesystem_size = self
            .monitoring_response(
                "get_droplet_filesystem_size_metrics",
                "/v2/monitoring/metrics/droplet/filesystem_size",
                droplet_id,
                window,
            )
            .await?;
        let load_1 = self
            .monitoring_response(
                "get_droplet_load_1_metrics",
                "/v2/monitoring/metrics/droplet/load_1",
                droplet_id,
                window,
            )
            .await?;
        let load_5 = self
            .monitoring_response(
                "get_droplet_load_5_metrics",
                "/v2/monitoring/metrics/droplet/load_5",
                droplet_id,
                window,
            )
            .await?;
        let load_15 = self
            .monitoring_response(
                "get_droplet_load_15_metrics",
                "/v2/monitoring/metrics/droplet/load_15",
                droplet_id,
                window,
            )
            .await?;

        let bundle = MonitoringBundle {
            host_id: droplet_id,
            cpu,
            memory_total,
            memory_available,
            filesystem_free,
            filesystem_size,
            load_1,
            load_5,
            load_15,
        };
        let normalized = normalize(&bundle, window.end);
        for warning in &normalized.warnings {
            warn!(
                operation = "fetch_metrics",
                droplet_id = droplet_id.0,
                warning = ?warning,
                "monitoring metric unavailable"
            );
        }

        Ok(normalized)
    }

    async fn monitoring_response(
        &self,
        operation: &'static str,
        path: &str,
        droplet_id: DropletId,
        window: MonitoringWindow,
    ) -> Result<MonitoringResponse, ApiError> {
        let query = vec![
            ("host_id".to_owned(), droplet_id.0.to_string()),
            (
                "start".to_owned(),
                window.start.unix_timestamp().to_string(),
            ),
            ("end".to_owned(), window.end.unix_timestamp().to_string()),
        ];
        let parsed = self
            .get_json::<MonitoringResponse>(operation, path, &query)
            .await?;
        Ok(parsed.value)
    }

    async fn get_json<T: DeserializeOwned>(
        &self,
        operation: &'static str,
        path: &str,
        query: &[(String, String)],
    ) -> Result<Parsed<T>, ApiError> {
        let mut url = self.endpoint(path);
        url.query_pairs_mut().extend_pairs(
            query
                .iter()
                .map(|(key, value)| (key.as_str(), value.as_str())),
        );
        let response = self.send_get(operation, url).await?;
        self.parse_json_response(operation, response).await
    }

    async fn parse_json_response<T: DeserializeOwned>(
        &self,
        operation: &'static str,
        response: Response,
    ) -> Result<Parsed<T>, ApiError> {
        let request_id = request_id_from_headers(response.headers());
        let bytes = response
            .bytes()
            .await
            .map_err(|error| reqwest_error(operation, error))?;
        let value = serde_json::from_slice(&bytes).map_err(|error| {
            api_error(
                ApiErrorKind::InvalidResponse,
                operation,
                request_id.clone(),
                error.to_string(),
            )
        })?;

        Ok(Parsed { value, request_id })
    }

    async fn get_all_pages<T: PageResponse>(
        &self,
        operation: &'static str,
        path: &str,
        filters: &[(&str, &str)],
    ) -> Result<Paged<T::Item>, ApiError> {
        let mut page = 1u32;
        let mut items = Vec::new();

        loop {
            let mut query = filters
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect::<Vec<_>>();
            query.push(("per_page".to_owned(), "200".to_owned()));
            query.push(("page".to_owned(), page.to_string()));

            let parsed = self.get_json::<T>(operation, path, &query).await?;
            let request_id = parsed.request_id;
            let (mut page_items, has_next) = parsed.value.into_items();
            items.append(&mut page_items);

            if !has_next {
                return Ok(Paged { items, request_id });
            }
            if usize::try_from(page).unwrap_or(usize::MAX) >= self.max_pages {
                return Err(api_error(
                    ApiErrorKind::InvalidResponse,
                    operation,
                    request_id,
                    "pagination safety limit exceeded",
                ));
            }
            page += 1;
        }
    }

    async fn send_get(&self, operation: &'static str, url: Url) -> Result<Response, ApiError> {
        let max_attempts = self.retry.max_attempts.max(1);
        let mut attempt = 1u32;

        loop {
            self.rate_limiter.wait(self.clock.as_ref()).await;
            let started = Instant::now();
            let path = url.path();
            debug!(
                operation = operation,
                method = "GET",
                path = path,
                attempt = u64::from(attempt),
                "sending DigitalOcean request"
            );

            match self.request(Method::GET, url.clone()).send().await {
                Ok(response) => {
                    let status = response.status();
                    let request_id = request_id_from_headers(response.headers());
                    self.rate_limiter.observe(response.headers());
                    debug!(
                        operation = operation,
                        method = "GET",
                        path = path,
                        status = status.as_u16(),
                        duration_ms = duration_millis(started),
                        request_id = request_id.as_deref().unwrap_or("-"),
                        "received DigitalOcean response"
                    );

                    if status == StatusCode::OK {
                        return Ok(response);
                    }
                    if status == StatusCode::UNAUTHORIZED {
                        return Err(self
                            .error_with_body(
                                operation,
                                response,
                                ApiErrorKind::Unauthorized,
                                "the DigitalOcean token was rejected",
                            )
                            .await);
                    }
                    if status == StatusCode::FORBIDDEN {
                        return Err(self
                            .error_with_body(
                                operation,
                                response,
                                ApiErrorKind::Forbidden,
                                "the DigitalOcean token lacks the required scope",
                            )
                            .await);
                    }
                    if status == StatusCode::NOT_FOUND {
                        return Err(self
                            .error_with_body(
                                operation,
                                response,
                                ApiErrorKind::NotFound,
                                "the requested DigitalOcean resource was not found",
                            )
                            .await);
                    }
                    if status == StatusCode::TOO_MANY_REQUESTS {
                        let header_delay = server_retry_delay(response.headers(), self.clock.now());
                        if header_delay.is_some_and(|delay| delay > self.retry.max_delay)
                            || attempt >= max_attempts
                        {
                            let kind = ApiErrorKind::RateLimited {
                                retry_after: header_delay,
                            };
                            return Err(self
                                .error_with_body(
                                    operation,
                                    response,
                                    kind,
                                    "DigitalOcean rate limit exceeded",
                                )
                                .await);
                        }

                        let delay = header_delay.unwrap_or_else(|| self.retry.backoff(attempt));
                        warn!(
                            operation = operation,
                            attempt = u64::from(attempt),
                            retry_after_s = delay.as_secs(),
                            "retrying rate-limited GET"
                        );
                        tokio::time::sleep(delay).await;
                        attempt += 1;
                        continue;
                    }
                    if status.is_server_error() {
                        if attempt >= max_attempts {
                            return Err(self
                                .error_with_body(
                                    operation,
                                    response,
                                    ApiErrorKind::Upstream {
                                        status: status.as_u16(),
                                    },
                                    "DigitalOcean returned an upstream error",
                                )
                                .await);
                        }

                        let delay = self.retry.backoff(attempt);
                        warn!(
                            operation = operation,
                            attempt = u64::from(attempt),
                            status = status.as_u16(),
                            retry_after_s = delay.as_secs(),
                            "retrying failed GET"
                        );
                        tokio::time::sleep(delay).await;
                        attempt += 1;
                        continue;
                    }
                    if status.is_success() {
                        return Err(api_error(
                            ApiErrorKind::InvalidResponse,
                            operation,
                            request_id,
                            format!("unexpected HTTP status {status}"),
                        ));
                    }

                    return Err(self
                        .error_with_body(
                            operation,
                            response,
                            ApiErrorKind::UnexpectedStatus {
                                status: status.as_u16(),
                            },
                            "DigitalOcean returned an unexpected status",
                        )
                        .await);
                }
                Err(error) => {
                    let kind = if error.is_timeout() {
                        ApiErrorKind::Timeout
                    } else {
                        ApiErrorKind::Network
                    };
                    let message = if error.is_timeout() {
                        "request timed out".to_owned()
                    } else {
                        error.to_string()
                    };

                    if attempt >= max_attempts {
                        return Err(api_error(kind, operation, None, message));
                    }

                    let delay = self.retry.backoff(attempt);
                    warn!(
                        operation = operation,
                        attempt = u64::from(attempt),
                        retry_after_s = delay.as_secs(),
                        "retrying failed GET"
                    );
                    tokio::time::sleep(delay).await;
                    attempt += 1;
                }
            }
        }
    }

    async fn send_once(
        &self,
        operation: &'static str,
        method: Method,
        path: &str,
        request: RequestBuilder,
        expected: StatusCode,
    ) -> Result<Response, ApiError> {
        self.rate_limiter.wait(self.clock.as_ref()).await;
        let started = Instant::now();
        debug!(
            operation = operation,
            method = method.as_str(),
            path = path,
            "sending DigitalOcean write request"
        );

        match request.send().await {
            Ok(response) => {
                let status = response.status();
                let request_id = request_id_from_headers(response.headers());
                self.rate_limiter.observe(response.headers());
                debug!(
                    operation = operation,
                    method = method.as_str(),
                    path = path,
                    status = status.as_u16(),
                    duration_ms = duration_millis(started),
                    request_id = request_id.as_deref().unwrap_or("-"),
                    "received DigitalOcean write response"
                );

                if status == expected {
                    return Ok(response);
                }
                if status == StatusCode::UNAUTHORIZED {
                    return Err(self
                        .error_with_body(
                            operation,
                            response,
                            ApiErrorKind::Unauthorized,
                            "the DigitalOcean token was rejected",
                        )
                        .await);
                }
                if status == StatusCode::FORBIDDEN {
                    return Err(self
                        .error_with_body(
                            operation,
                            response,
                            ApiErrorKind::Forbidden,
                            "the DigitalOcean token lacks the required scope",
                        )
                        .await);
                }
                if status == StatusCode::NOT_FOUND {
                    return Err(self
                        .error_with_body(
                            operation,
                            response,
                            ApiErrorKind::NotFound,
                            "the requested DigitalOcean resource was not found",
                        )
                        .await);
                }
                if status == StatusCode::TOO_MANY_REQUESTS {
                    let header_delay = server_retry_delay(response.headers(), self.clock.now());
                    let kind = ApiErrorKind::RateLimited {
                        retry_after: header_delay,
                    };
                    return Err(self
                        .error_with_body(
                            operation,
                            response,
                            kind,
                            "DigitalOcean rate limit exceeded; writes are not retried automatically",
                        )
                        .await);
                }
                if status.is_server_error() {
                    return Err(self
                        .error_with_body(
                            operation,
                            response,
                            ApiErrorKind::Upstream {
                                status: status.as_u16(),
                            },
                            "DigitalOcean returned an upstream error; writes are not retried automatically",
                        )
                        .await);
                }
                if status.is_success() {
                    return Err(api_error(
                        ApiErrorKind::InvalidResponse,
                        operation,
                        request_id,
                        format!("unexpected HTTP status {status}, expected {expected}"),
                    ));
                }

                Err(self
                    .error_with_body(
                        operation,
                        response,
                        ApiErrorKind::UnexpectedStatus {
                            status: status.as_u16(),
                        },
                        "DigitalOcean returned an unexpected status",
                    )
                    .await)
            }
            Err(error) => Err(reqwest_error(operation, error)),
        }
    }

    async fn error_with_body(
        &self,
        operation: &'static str,
        response: Response,
        kind: ApiErrorKind,
        message: &'static str,
    ) -> ApiError {
        let header_id = request_id_from_headers(response.headers());
        let body_id = if header_id.is_none() {
            response
                .bytes()
                .await
                .ok()
                .and_then(|bytes| serde_json::from_slice::<ErrorBody>(&bytes).ok())
                .and_then(|body| body.request_id)
        } else {
            None
        };
        api_error(kind, operation, header_id.or(body_id), message)
    }

    fn endpoint(&self, path: &str) -> Url {
        let mut url = self.base_url.clone();
        url.set_path(path);
        url.set_query(None);
        url.set_fragment(None);
        url
    }

    fn request(&self, method: Method, url: Url) -> RequestBuilder {
        self.http
            .request(method, url)
            .header(ACCEPT, "application/json")
            .bearer_auth(self.token.expose_secret())
    }

    async fn droplet_dtos_by_name(
        &self,
        operation: &'static str,
        name: &DropletName,
    ) -> Result<Paged<DropletDto>, ApiError> {
        self.get_all_pages::<DropletsResponse>(
            operation,
            "/v2/droplets",
            &[("name", name.as_str())],
        )
        .await
    }

    fn map_droplets(
        &self,
        operation: &'static str,
        items: Vec<DropletDto>,
        request_id: Option<String>,
    ) -> Result<Vec<DropletSummary>, ApiError> {
        items
            .into_iter()
            .map(|dto| self.map_droplet(operation, dto, request_id.clone()))
            .collect()
    }

    fn map_droplet(
        &self,
        operation: &'static str,
        dto: DropletDto,
        request_id: Option<String>,
    ) -> Result<DropletSummary, ApiError> {
        mapping::droplet(dto).map_err(|error| mapping_error(operation, request_id, error))
    }

    fn map_sizes(
        &self,
        operation: &'static str,
        items: Vec<crate::dto::SizeDto>,
        request_id: Option<String>,
    ) -> Result<Vec<Size>, ApiError> {
        items
            .into_iter()
            .map(|dto| {
                mapping::size(dto)
                    .map_err(|error| mapping_error(operation, request_id.clone(), error))
            })
            .collect()
    }

    fn map_regions(
        &self,
        operation: &'static str,
        items: Vec<crate::dto::RegionDto>,
        request_id: Option<String>,
    ) -> Result<Vec<Region>, ApiError> {
        items
            .into_iter()
            .map(|dto| {
                mapping::region(dto)
                    .map_err(|error| mapping_error(operation, request_id.clone(), error))
            })
            .collect()
    }

    fn map_images(
        &self,
        operation: &'static str,
        items: Vec<crate::dto::ImageDto>,
        request_id: Option<String>,
    ) -> Result<Vec<Image>, ApiError> {
        items
            .into_iter()
            .map(|dto| {
                mapping::image(dto)
                    .map_err(|error| mapping_error(operation, request_id.clone(), error))
            })
            .collect()
    }

    fn map_ssh_keys(
        &self,
        operation: &'static str,
        items: Vec<crate::dto::SshKeyDto>,
        request_id: Option<String>,
    ) -> Result<Vec<SshKey>, ApiError> {
        items
            .into_iter()
            .map(|dto| {
                mapping::ssh_key(dto)
                    .map_err(|error| mapping_error(operation, request_id.clone(), error))
            })
            .collect()
    }

    fn map_backups(
        &self,
        operation: &'static str,
        items: Vec<crate::dto::BackupDto>,
        request_id: Option<String>,
    ) -> Result<Vec<Backup>, ApiError> {
        items
            .into_iter()
            .map(|dto| {
                mapping::backup(dto)
                    .map_err(|error| mapping_error(operation, request_id.clone(), error))
            })
            .collect()
    }

    fn map_snapshots(
        &self,
        operation: &'static str,
        items: Vec<crate::dto::SnapshotDto>,
        request_id: Option<String>,
    ) -> Result<Vec<Snapshot>, ApiError> {
        items
            .into_iter()
            .map(|dto| {
                mapping::snapshot(dto)
                    .map_err(|error| mapping_error(operation, request_id.clone(), error))
            })
            .collect()
    }
}

#[async_trait]
impl DigitalOceanApi for DigitalOceanClient {
    async fn list_droplets(&self) -> Result<Vec<DropletSummary>, ApiError> {
        let standard = self
            .get_all_pages::<DropletsResponse>("list_droplets", "/v2/droplets", &[])
            .await?;
        let gpu = self
            .get_all_pages::<DropletsResponse>("list_droplets", "/v2/droplets", &[("type", "gpus")])
            .await?;

        let standard_summaries =
            self.map_droplets("list_droplets", standard.items, standard.request_id)?;
        let gpu_summaries = self.map_droplets("list_droplets", gpu.items, gpu.request_id)?;

        let mut seen = HashSet::new();
        let mut droplets = Vec::new();
        for summary in standard_summaries.into_iter().chain(gpu_summaries) {
            if seen.insert(summary.id) {
                droplets.push(summary);
            }
        }
        Ok(droplets)
    }

    async fn get_droplet(&self, droplet_id: DropletId) -> Result<DropletSummary, ApiError> {
        if droplet_id.0 == 0 {
            return Err(api_error(
                ApiErrorKind::Validation,
                "get_droplet",
                None,
                "droplet id must be positive",
            ));
        }

        let path = format!("/v2/droplets/{}", droplet_id.0);
        let parsed = self
            .get_json::<DropletResponse>("get_droplet", &path, &[])
            .await?;
        self.map_droplet("get_droplet", parsed.value.droplet, parsed.request_id)
    }

    async fn find_droplets_by_name(
        &self,
        name: &DropletName,
    ) -> Result<Vec<DropletSummary>, ApiError> {
        let paged = self
            .droplet_dtos_by_name("find_droplets_by_name", name)
            .await?;
        self.map_droplets("find_droplets_by_name", paged.items, paged.request_id)
    }

    async fn list_sizes(&self) -> Result<Vec<Size>, ApiError> {
        let paged = self
            .get_all_pages::<SizesResponse>("list_sizes", "/v2/sizes", &[])
            .await?;
        self.map_sizes("list_sizes", paged.items, paged.request_id)
    }

    async fn list_regions(&self) -> Result<Vec<Region>, ApiError> {
        let paged = self
            .get_all_pages::<RegionsResponse>("list_regions", "/v2/regions", &[])
            .await?;
        self.map_regions("list_regions", paged.items, paged.request_id)
    }

    async fn list_images(&self) -> Result<Vec<Image>, ApiError> {
        let paged = self
            .get_all_pages::<ImagesResponse>(
                "list_images",
                "/v2/images",
                &[("type", "distribution")],
            )
            .await?;
        self.map_images("list_images", paged.items, paged.request_id)
    }

    async fn list_ssh_keys(&self) -> Result<Vec<SshKey>, ApiError> {
        let paged = self
            .get_all_pages::<SshKeysResponse>("list_ssh_keys", "/v2/account/keys", &[])
            .await?;
        self.map_ssh_keys("list_ssh_keys", paged.items, paged.request_id)
    }

    async fn list_backups(&self, droplet_id: DropletId) -> Result<Vec<Backup>, ApiError> {
        if droplet_id.0 == 0 {
            return Err(api_error(
                ApiErrorKind::Validation,
                "list_backups",
                None,
                "droplet id must be positive",
            ));
        }

        let path = format!("/v2/droplets/{}/backups", droplet_id.0);
        let paged = self
            .get_all_pages::<BackupsResponse>("list_backups", &path, &[])
            .await?;
        self.map_backups("list_backups", paged.items, paged.request_id)
    }

    async fn list_snapshots(&self, droplet_id: DropletId) -> Result<Vec<Snapshot>, ApiError> {
        if droplet_id.0 == 0 {
            return Err(api_error(
                ApiErrorKind::Validation,
                "list_snapshots",
                None,
                "droplet id must be positive",
            ));
        }

        let path = format!("/v2/droplets/{}/snapshots", droplet_id.0);
        let paged = self
            .get_all_pages::<SnapshotsResponse>("list_snapshots", &path, &[])
            .await?;
        self.map_snapshots("list_snapshots", paged.items, paged.request_id)
    }

    async fn get_backup_policy(&self, droplet_id: DropletId) -> Result<BackupPolicy, ApiError> {
        if droplet_id.0 == 0 {
            return Err(api_error(
                ApiErrorKind::Validation,
                "get_backup_policy",
                None,
                "droplet id must be positive",
            ));
        }

        let path = format!("/v2/droplets/{}/backups/policy", droplet_id.0);
        let parsed = self
            .get_json::<crate::dto::BackupPolicyResponse>("get_backup_policy", &path, &[])
            .await?;
        mapping::backup_policy(parsed.value.policy)
            .map_err(|error| mapping_error("get_backup_policy", parsed.request_id, error))
    }

    async fn create_droplet(
        &self,
        request: &CreateDropletRequest,
    ) -> Result<CreateDropletOutcome, ApiError> {
        request.validate().map_err(|error| {
            api_error(
                ApiErrorKind::Validation,
                "create_droplet",
                None,
                error.to_string(),
            )
        })?;

        let url = self.endpoint("/v2/droplets");
        let http_request = self.request(Method::POST, url).json(request);
        let response = self
            .send_once(
                "create_droplet",
                Method::POST,
                "/v2/droplets",
                http_request,
                StatusCode::ACCEPTED,
            )
            .await?;
        let parsed = self
            .parse_json_response::<CreateDropletResponse>("create_droplet", response)
            .await?;
        let action_ids = parsed
            .value
            .links
            .as_ref()
            .map(crate::dto::LinksDto::action_ids)
            .unwrap_or_default();
        let droplet = mapping::droplet(parsed.value.droplet)
            .map_err(|error| mapping_error("create_droplet", parsed.request_id, error))?;

        Ok(CreateDropletOutcome {
            droplet,
            action_ids,
        })
    }

    async fn delete_droplet(
        &self,
        confirmation: &DeleteDropletConfirmation,
    ) -> Result<(), ApiError> {
        confirmation.validate().map_err(|error| {
            api_error(
                ApiErrorKind::Validation,
                "delete_droplet",
                None,
                error.to_string(),
            )
        })?;

        let path_string = format!("/v2/droplets/{}", confirmation.preview.id.0);
        let url = self.endpoint(&path_string);
        let http_request = self.request(Method::DELETE, url);
        self.send_once(
            "delete_droplet",
            Method::DELETE,
            &path_string,
            http_request,
            StatusCode::NO_CONTENT,
        )
        .await?;
        Ok(())
    }

    async fn get_action(&self, action_id: u64) -> Result<Action, ApiError> {
        if action_id == 0 {
            return Err(api_error(
                ApiErrorKind::Validation,
                "get_action",
                None,
                "action id must be positive",
            ));
        }

        let path = format!("/v2/actions/{action_id}");
        let parsed = self
            .get_json::<ActionResponse>("get_action", &path, &[])
            .await?;
        mapping::action(parsed.value.action)
            .map_err(|error| mapping_error("get_action", parsed.request_id, error))
    }

    async fn reconcile_creation(
        &self,
        name: &DropletName,
        requested_at: OffsetDateTime,
    ) -> Result<CreationReconciliation, ApiError> {
        let paged = self
            .droplet_dtos_by_name("reconcile_creation", name)
            .await?;
        let matching = paged
            .items
            .into_iter()
            .filter(|dto| dto.created_at >= requested_at);

        let mut matching = matching;
        let first = matching.next();
        let second = matching.next();
        let request_id = paged.request_id;

        match first {
            None => Ok(CreationReconciliation::NotCreated),
            Some(one) => match second {
                None => Ok(CreationReconciliation::Created(self.map_droplet(
                    "reconcile_creation",
                    one,
                    request_id,
                )?)),
                Some(two) => {
                    let mut found = vec![
                        self.map_droplet("reconcile_creation", one, request_id.clone())?,
                        self.map_droplet("reconcile_creation", two, request_id.clone())?,
                    ];
                    for dto in matching {
                        found.push(self.map_droplet(
                            "reconcile_creation",
                            dto,
                            request_id.clone(),
                        )?);
                    }
                    Ok(CreationReconciliation::Ambiguous(found))
                }
            },
        }
    }

    async fn reconcile_deletion(
        &self,
        droplet_id: DropletId,
    ) -> Result<DeletionReconciliation, ApiError> {
        match self.get_droplet(droplet_id).await {
            Ok(summary) => Ok(DeletionReconciliation::StillExists(summary)),
            Err(error) if matches!(error.kind, ApiErrorKind::NotFound) => {
                Ok(DeletionReconciliation::Deleted)
            }
            Err(error) => Err(error),
        }
    }
}

fn api_error(
    kind: ApiErrorKind,
    operation: &'static str,
    request_id: Option<String>,
    message: impl Into<String>,
) -> ApiError {
    ApiError {
        kind,
        operation: operation.to_owned(),
        request_id: request_id.map(|value| redact(&value)),
        message: redact(&message.into()),
    }
}

fn config_error(message: impl Into<String>) -> ApiError {
    api_error(ApiErrorKind::Validation, "client_config", None, message)
}

fn mapping_error(
    operation: &'static str,
    request_id: Option<String>,
    error: MappingError,
) -> ApiError {
    api_error(
        ApiErrorKind::InvalidResponse,
        operation,
        request_id,
        error.to_string(),
    )
}

fn reqwest_error(operation: &'static str, error: reqwest::Error) -> ApiError {
    if error.is_timeout() {
        api_error(ApiErrorKind::Timeout, operation, None, "request timed out")
    } else {
        api_error(ApiErrorKind::Network, operation, None, error.to_string())
    }
}

fn request_id_from_headers(headers: &HeaderMap) -> Option<String> {
    let value = headers
        .get("x-request-id")
        .or_else(|| headers.get("request-id"))?;
    let value = value.to_str().ok()?.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn duration_millis(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}
