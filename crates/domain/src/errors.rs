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
