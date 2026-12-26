//! Operating-system credential storage.
//!
//! The token is stored through the D-Bus Secret Service API (GNOME Keyring,
//! KWallet or another Secret Service provider). The in-memory backend is only
//! compiled for tests or when the `test-support` feature is explicitly enabled.

mod keyring;
#[cfg(any(test, feature = "test-support"))]
mod memory;

pub use dropletspv_domain::{CredentialError, DigitalOceanToken, SecretStore};
pub use keyring::{SecretServiceConfig, SecretServiceStore};
#[cfg(any(test, feature = "test-support"))]
pub use memory::MemorySecretStore;
