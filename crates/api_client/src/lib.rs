//! DigitalOcean API v2 adapter.
//!
//! The crate owns HTTP transport, authentication, pagination, rate limiting,
//! retry/backoff, strict boundary validation, error normalization and metrics
//! cache degradation. It implements the async ports declared in `domain`.

mod client;
mod dto;
mod mapping;
mod metrics_service;
mod pagination;
mod rate_limit;
mod retry;

pub use client::{ClientConfig, DigitalOceanClient};
pub use metrics_service::MetricsService;
pub use retry::RetryPolicy;
