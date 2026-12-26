use std::fmt;
use std::time::Duration;

use thiserror::Error;

/// Normalized errors produced by domain validation.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DomainError {
    #[error("invalid droplet name: {reason}")]
    InvalidDropletName { reason: &'static str },
    #[error("invalid region slug: {reason}")]
    InvalidRegionSlug { reason: &'static str },
    #[error("invalid size slug: {reason}")]
    InvalidSizeSlug { reason: &'static str },
    #[error("invalid image reference: {reason}")]
    InvalidImageRef { reason: &'static str },
    #[error("invalid SSH key reference: {reason}")]
    InvalidSshKeyRef { reason: &'static str },
    #[error("at least one SSH key is required")]
    SshKeysRequired,
    #[error("invalid tag: {reason}")]
    InvalidTag { reason: &'static str },
    #[error("duplicate tag: {tag}")]
    DuplicateTag { tag: String },
    #[error("too many tags: maximum is {max}")]
    TooManyTags { max: usize },
    #[error("monthly cost must not be negative")]
    NegativeMonthlyCost,
    #[error("monthly cost total overflowed")]
    CostOverflow,
    #[error("invalid metric value for {field}: {reason}")]
    InvalidMetricValue {
        field: &'static str,
        reason: &'static str,
    },
    #[error("invalid alert rule: {reason}")]
    InvalidAlertRule { reason: &'static str },
    #[error("invalid droplet summary: {reason}")]
    InvalidDropletSummary { reason: &'static str },
    #[error("invalid deletion preview: {reason}")]
    InvalidDeletionPreview { reason: &'static str },
    #[error("deletion confirmation was not acknowledged as irreversible")]
    DeletionNotAcknowledged,
    #[error("typed droplet name does not match the droplet name")]
    DeletionNameMismatch,
    #[error("invalid application configuration: {reason}")]
    InvalidAppConfig { reason: &'static str },
    #[error("invalid audit entry: {reason}")]
    InvalidAuditEntry { reason: &'static str },
}

/// Normalized errors produced by the local storage port.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum StorageError {
    #[error("storage backend error: {message}")]
    Backend { message: String },
    #[error("storage migration error: {message}")]
    Migration { message: String },
    #[error("invalid stored data: {message}")]
    InvalidData { message: String },
    #[error("storage constraint violation: {message}")]
    Constraint { message: String },
}

/// Normalized errors produced by the credential storage port.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CredentialError {
    #[error("secret service is unavailable: {message}")]
    Unavailable { message: String },
    #[error("the keyring is locked")]
    Locked,
    #[error("access to the secret service was denied: {message}")]
    AccessDenied { message: String },
    #[error("invalid token: {reason}")]
    InvalidToken { reason: &'static str },
    #[error("credential backend error: {message}")]
    Backend { message: String },
}

/// Normalized category for DigitalOcean API failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiErrorKind {
    Unauthorized,
    Forbidden,
    RateLimited { retry_after: Option<Duration> },
    Upstream { status: u16 },
    NotFound,
    Network,
    Timeout,
    InvalidResponse,
    Validation,
    UnexpectedStatus { status: u16 },
}

impl fmt::Display for ApiErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unauthorized => f.write_str("unauthorized"),
            Self::Forbidden => f.write_str("forbidden"),
            Self::RateLimited { .. } => f.write_str("rate limited"),
            Self::Upstream { status } => write!(f, "upstream error (HTTP {status})"),
            Self::NotFound => f.write_str("not found"),
            Self::Network => f.write_str("network error"),
            Self::Timeout => f.write_str("timeout"),
            Self::InvalidResponse => f.write_str("invalid response"),
            Self::Validation => f.write_str("validation error"),
            Self::UnexpectedStatus { status } => {
                write!(f, "unexpected HTTP status {status}")
            }
        }
    }
}

/// Safe, normalized error returned by the DigitalOcean API port.
///
/// The message is sanitized by the adapter. It never contains a token, an
/// `Authorization` header, or a raw request/response body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub kind: ApiErrorKind,
    pub operation: String,
    pub request_id: Option<String>,
    pub message: String,
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} during {}", self.kind, self.operation)?;
        if let Some(request_id) = &self.request_id {
            write!(f, " (request_id: {request_id})")?;
        }
        if !self.message.is_empty() {
            write!(f, ": {}", self.message)?;
        }
        Ok(())
    }
}

impl std::error::Error for ApiError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_error_display_includes_category_operation_and_request_id() {
        let error = ApiError {
            kind: ApiErrorKind::RateLimited {
                retry_after: Some(Duration::from_secs(7)),
            },
            operation: "list_droplets".to_owned(),
            request_id: Some("req-123".to_owned()),
            message: "slow down".to_owned(),
        };

        assert_eq!(
            error.to_string(),
            "rate limited during list_droplets (request_id: req-123): slow down"
        );
        assert!(error.to_string().contains("req-123"));
    }

    #[test]
    fn api_error_display_handles_missing_request_id() {
        let error = ApiError {
            kind: ApiErrorKind::Upstream { status: 503 },
            operation: "create_droplet".to_owned(),
            request_id: None,
            message: String::new(),
        };

        assert_eq!(
            error.to_string(),
            "upstream error (HTTP 503) during create_droplet"
        );
    }
}
