use std::fmt;

use dropletspv_domain::{ApiError, ApiErrorKind, CredentialError, DomainError, StorageError};
use thiserror::Error;

/// Category shown to the user for a normalized error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCategory {
    Authentication,
    Forbidden,
    RateLimited,
    NotFound,
    Network,
    Timeout,
    Upstream,
    InvalidResponse,
    Validation,
    Storage,
    Credentials,
    Configuration,
    Unknown,
}

impl ErrorCategory {
    /// Short label used by the UI.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Authentication => "Autenticación",
            Self::Forbidden => "Permiso denegado",
            Self::RateLimited => "Límite de la API",
            Self::NotFound => "No encontrado",
            Self::Network => "Red",
            Self::Timeout => "Tiempo agotado",
            Self::Upstream => "DigitalOcean",
            Self::InvalidResponse => "Respuesta inválida",
            Self::Validation => "Validación",
            Self::Storage => "Almacenamiento local",
            Self::Credentials => "Llavero",
            Self::Configuration => "Configuración",
            Self::Unknown => "Error",
        }
    }
}

impl fmt::Display for ErrorCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Safe error that can be sent to the UI.
///
/// The message never contains a token, an Authorization header or an API body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserFacingError {
    pub category: ErrorCategory,
    pub message: String,
    pub request_id: Option<String>,
}

impl UserFacingError {
    /// Creates a normalized error with a safe message.
    pub fn new(category: ErrorCategory, message: impl Into<String>) -> Self {
        Self {
            category,
            message: message.into(),
            request_id: None,
        }
    }

    /// Maps an API error without discarding its normalized request id.
    pub fn from_api(error: &ApiError) -> Self {
        let category = match error.kind {
            ApiErrorKind::Unauthorized => ErrorCategory::Authentication,
            ApiErrorKind::Forbidden => ErrorCategory::Forbidden,
            ApiErrorKind::RateLimited { .. } => ErrorCategory::RateLimited,
            ApiErrorKind::Upstream { .. } => ErrorCategory::Upstream,
            ApiErrorKind::NotFound => ErrorCategory::NotFound,
            ApiErrorKind::Network => ErrorCategory::Network,
            ApiErrorKind::Timeout => ErrorCategory::Timeout,
            ApiErrorKind::InvalidResponse => ErrorCategory::InvalidResponse,
            ApiErrorKind::Validation => ErrorCategory::Validation,
            ApiErrorKind::UnexpectedStatus { .. } => ErrorCategory::Unknown,
        };

        let detail = if error.message.trim().is_empty() {
            format!("{} durante {}", error.kind, error.operation)
        } else {
            format!(
                "{} durante {}: {}",
                error.kind, error.operation, error.message
            )
        };

        Self {
            category,
            message: detail,
            request_id: error.request_id.clone(),
        }
    }

    /// Maps a credential error; the token value is never included.
    pub fn from_credential(error: &CredentialError) -> Self {
        let message = match error {
            CredentialError::Unavailable { .. } => {
                "El llavero no está disponible. Verificá que oo7-daemon o GNOME Keyring esté activo."
                    .to_owned()
            }
            CredentialError::Locked => {
                "El llavero está bloqueado. Desbloquealo e intentá de nuevo.".to_owned()
            }
            CredentialError::AccessDenied { .. } => {
                "Se denegó el acceso al llavero del sistema.".to_owned()
            }
            CredentialError::InvalidToken { reason } => {
                format!("El token no es válido: {reason}.")
            }
            CredentialError::Backend { message } => {
                format!("Error del llavero: {message}")
            }
        };

        Self::new(ErrorCategory::Credentials, message)
    }

    /// Maps a local storage error.
    pub fn from_storage(error: &StorageError) -> Self {
        Self::new(
            ErrorCategory::Storage,
            format!("Error de almacenamiento local: {error}"),
        )
    }

    /// Maps a domain validation or configuration error.
    pub fn from_domain(error: &DomainError) -> Self {
        let category = match error {
            DomainError::InvalidAppConfig { .. } | DomainError::InvalidAlertRule { .. } => {
                ErrorCategory::Configuration
            }
            _ => ErrorCategory::Validation,
        };
        Self::new(category, error.to_string())
    }

    /// Maps a session construction or credential error.
    pub fn from_session(error: &SessionError) -> Self {
        match error {
            SessionError::Credentials(error) => Self::from_credential(error),
            SessionError::Api(error) => Self::from_api(error),
            SessionError::Backend { message } => Self::new(
                ErrorCategory::Unknown,
                format!("Error de sesión: {message}"),
            ),
        }
    }
}

impl fmt::Display for UserFacingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.category, self.message)?;
        if let Some(request_id) = &self.request_id {
            write!(f, " (request_id: {request_id})")?;
        }
        Ok(())
    }
}

impl std::error::Error for UserFacingError {}

/// Error produced while constructing an authenticated session.
#[derive(Debug, Error)]
pub enum SessionError {
    #[error(transparent)]
    Credentials(#[from] CredentialError),
    #[error(transparent)]
    Api(#[from] ApiError),
    #[error("session worker failed: {message}")]
    Backend { message: String },
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn api_errors_keep_request_id_without_raw_token() {
        let api_error = ApiError {
            kind: ApiErrorKind::RateLimited {
                retry_after: Some(Duration::from_secs(7)),
            },
            operation: "list_droplets".to_owned(),
            request_id: Some("req-123".to_owned()),
            message: "slow down".to_owned(),
        };

        let error = UserFacingError::from_api(&api_error);

        assert_eq!(error.category, ErrorCategory::RateLimited);
        assert_eq!(error.request_id.as_deref(), Some("req-123"));
        assert!(error.to_string().contains("list_droplets"));
        assert!(!error.to_string().contains("dop_v1_"));
    }

    #[test]
    fn credential_errors_do_not_expose_a_token() {
        let error = UserFacingError::from_credential(&CredentialError::InvalidToken {
            reason: "length must be between 1 and 512 characters",
        });

        assert_eq!(error.category, ErrorCategory::Credentials);
        assert!(!error.to_string().contains("dop_v1_"));
    }
}
