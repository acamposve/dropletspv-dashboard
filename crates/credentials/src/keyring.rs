use std::collections::HashMap;

use dropletspv_domain::{CredentialError, DigitalOceanToken, SecretStore};
use secret_service::blocking::SecretService;
use secret_service::{EncryptionType, Error as SecretServiceError};

const DEFAULT_SERVICE: &str = "dropletspv-dashboard";
const DEFAULT_ACCOUNT: &str = "digitalocean-api-token";
const DEFAULT_LABEL: &str = "DigitalOcean API token — dropletspv-dashboard";

/// Attributes used to locate the DigitalOcean token in the Secret Service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretServiceConfig {
    pub service: String,
    pub account: String,
    pub label: String,
}

impl Default for SecretServiceConfig {
    fn default() -> Self {
        Self {
            service: DEFAULT_SERVICE.to_owned(),
            account: DEFAULT_ACCOUNT.to_owned(),
            label: DEFAULT_LABEL.to_owned(),
        }
    }
}

impl SecretServiceConfig {
    /// Builds a custom configuration, useful for isolated integration tests.
    pub fn new(
        service: impl Into<String>,
        account: impl Into<String>,
        label: impl Into<String>,
    ) -> Self {
        Self {
            service: service.into(),
            account: account.into(),
            label: label.into(),
        }
    }
}

/// Secret Service implementation of the credential port.
///
/// Every operation opens a fresh Secret Service session and must be invoked
/// from a blocking worker, never from the GTK main thread.
#[derive(Debug, Clone, Default)]
pub struct SecretServiceStore {
    config: SecretServiceConfig,
}

impl SecretServiceStore {
    /// Builds a store with the default project attributes.
    pub fn new() -> Self {
        Self::default()
    }

    /// Builds a store with custom attributes.
    pub fn with_config(config: SecretServiceConfig) -> Self {
        Self { config }
    }

    /// Returns the attributes used by this store.
    pub fn config(&self) -> &SecretServiceConfig {
        &self.config
    }

    fn attributes(&self) -> HashMap<&str, &str> {
        HashMap::from([
            ("service", self.config.service.as_str()),
            ("account", self.config.account.as_str()),
        ])
    }
}

impl SecretStore for SecretServiceStore {
    fn load_token(&self) -> Result<Option<DigitalOceanToken>, CredentialError> {
        let service = SecretService::connect(EncryptionType::Dh).map_err(map_connect_error)?;
        let collection = service
            .get_default_collection()
            .map_err(map_operation_error)?;
        collection.ensure_unlocked().map_err(map_operation_error)?;

        let items = collection
            .search_items(self.attributes())
            .map_err(map_operation_error)?;
        let Some(item) = items.into_iter().next() else {
            return Ok(None);
        };

        item.ensure_unlocked().map_err(map_operation_error)?;
        let secret = item.get_secret().map_err(map_operation_error)?;
        let secret = String::from_utf8(secret).map_err(|_| CredentialError::Backend {
            message: "stored secret is not valid UTF-8".to_owned(),
        })?;

        DigitalOceanToken::new(secret).map(Some)
    }

    fn store_token(&self, token: &DigitalOceanToken) -> Result<(), CredentialError> {
        let service = SecretService::connect(EncryptionType::Dh).map_err(map_connect_error)?;
        let collection = service
            .get_default_collection()
            .map_err(map_operation_error)?;
        collection.ensure_unlocked().map_err(map_operation_error)?;

        collection
            .create_item(
                &self.config.label,
                self.attributes(),
                token.expose_secret().as_bytes(),
                true,
                "text/plain",
            )
            .map_err(map_operation_error)?;

        Ok(())
    }

    fn delete_token(&self) -> Result<(), CredentialError> {
        let service = SecretService::connect(EncryptionType::Dh).map_err(map_connect_error)?;
        let collection = service
            .get_default_collection()
            .map_err(map_operation_error)?;
        collection.ensure_unlocked().map_err(map_operation_error)?;

        let items = collection
            .search_items(self.attributes())
            .map_err(map_operation_error)?;
        for item in items {
            item.ensure_unlocked().map_err(map_operation_error)?;
            item.delete().map_err(map_operation_error)?;
        }

        Ok(())
    }
}

fn map_connect_error(error: SecretServiceError) -> CredentialError {
    CredentialError::Unavailable {
        message: error.to_string(),
    }
}

fn map_operation_error(error: SecretServiceError) -> CredentialError {
    match error {
        SecretServiceError::Locked => CredentialError::Locked,
        SecretServiceError::Prompt | SecretServiceError::PromptDisconnected => {
            CredentialError::AccessDenied {
                message: "the secret service authorization prompt was dismissed".to_owned(),
            }
        }
        SecretServiceError::Unavailable => CredentialError::Unavailable {
            message: "the secret service provider is unavailable".to_owned(),
        },
        SecretServiceError::Crypto(reason) => CredentialError::Backend {
            message: format!("secret service crypto error: {reason}"),
        },
        SecretServiceError::NoResult => CredentialError::Backend {
            message: "the secret service returned no result".to_owned(),
        },
        other => CredentialError::Backend {
            message: other.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_configuration_matches_the_contract() {
        let config = SecretServiceConfig::default();

        assert_eq!(config.service, "dropletspv-dashboard");
        assert_eq!(config.account, "digitalocean-api-token");
        assert_eq!(
            config.label,
            "DigitalOcean API token — dropletspv-dashboard"
        );
    }

    #[test]
    fn secret_service_errors_are_normalized() {
        assert_eq!(
            map_operation_error(SecretServiceError::Locked),
            CredentialError::Locked
        );
        assert!(matches!(
            map_operation_error(SecretServiceError::Prompt),
            CredentialError::AccessDenied { .. }
        ));
        assert!(matches!(
            map_operation_error(SecretServiceError::PromptDisconnected),
            CredentialError::AccessDenied { .. }
        ));
        assert!(matches!(
            map_operation_error(SecretServiceError::Unavailable),
            CredentialError::Unavailable { .. }
        ));
        assert!(matches!(
            map_operation_error(SecretServiceError::Crypto("bad key")),
            CredentialError::Backend { .. }
        ));
        assert!(matches!(
            map_operation_error(SecretServiceError::NoResult),
            CredentialError::Backend { .. }
        ));
        assert!(matches!(
            map_connect_error(SecretServiceError::Unavailable),
            CredentialError::Unavailable { .. }
        ));
    }
}
