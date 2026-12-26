use std::sync::{Mutex, MutexGuard, PoisonError};

use dropletspv_domain::{CredentialError, DigitalOceanToken, SecretStore};

/// In-memory credential store for tests and local development.
///
/// It is compiled only for this crate's tests or with the `test-support` feature.
/// It is never selected by the production composition root.
#[derive(Default)]
pub struct MemorySecretStore {
    token: Mutex<Option<DigitalOceanToken>>,
    next_error: Mutex<Option<CredentialError>>,
}

impl MemorySecretStore {
    /// Creates an empty in-memory store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Makes the next operation fail with the provided error.
    ///
    /// The failure is consumed by the next call, making it useful for testing
    /// error propagation without a real keyring.
    pub fn fail_next(&self, error: CredentialError) {
        *lock(&self.next_error) = Some(error);
    }

    fn take_error(&self) -> Option<CredentialError> {
        lock(&self.next_error).take()
    }
}

impl SecretStore for MemorySecretStore {
    fn load_token(&self) -> Result<Option<DigitalOceanToken>, CredentialError> {
        if let Some(error) = self.take_error() {
            return Err(error);
        }

        Ok(lock(&self.token).clone())
    }

    fn store_token(&self, token: &DigitalOceanToken) -> Result<(), CredentialError> {
        if let Some(error) = self.take_error() {
            return Err(error);
        }

        *lock(&self.token) = Some(token.clone());
        Ok(())
    }

    fn delete_token(&self) -> Result<(), CredentialError> {
        if let Some(error) = self.take_error() {
            return Err(error);
        }

        *lock(&self.token) = None;
        Ok(())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN_A: &str = "dop_v1_first_test_token";
    const TOKEN_B: &str = "dop_v1_rotated_test_token";

    fn token(value: &str) -> DigitalOceanToken {
        DigitalOceanToken::new(value).unwrap()
    }

    #[test]
    fn roundtrip_store_load_rotate_delete() {
        let store = MemorySecretStore::new();
        assert!(store.load_token().unwrap().is_none());

        store.store_token(&token(TOKEN_A)).unwrap();
        assert_eq!(
            store.load_token().unwrap().unwrap().expose_secret(),
            TOKEN_A
        );

        store.rotate_token(&token(TOKEN_B)).unwrap();
        assert_eq!(
            store.load_token().unwrap().unwrap().expose_secret(),
            TOKEN_B
        );

        store.delete_token().unwrap();
        assert!(store.load_token().unwrap().is_none());
        store.delete_token().unwrap();
    }

    #[test]
    fn failures_are_propagated_without_changing_state() {
        let store = MemorySecretStore::new();
        store.store_token(&token(TOKEN_A)).unwrap();

        store.fail_next(CredentialError::Unavailable {
            message: "test unavailable".to_owned(),
        });
        assert!(matches!(
            store.load_token(),
            Err(CredentialError::Unavailable { .. })
        ));
        assert_eq!(
            store.load_token().unwrap().unwrap().expose_secret(),
            TOKEN_A
        );

        store.fail_next(CredentialError::Locked);
        assert!(matches!(
            store.store_token(&token(TOKEN_B)),
            Err(CredentialError::Locked)
        ));
        assert_eq!(
            store.load_token().unwrap().unwrap().expose_secret(),
            TOKEN_A
        );

        store.fail_next(CredentialError::AccessDenied {
            message: "denied".to_owned(),
        });
        assert!(matches!(
            store.delete_token(),
            Err(CredentialError::AccessDenied { .. })
        ));
        assert_eq!(
            store.load_token().unwrap().unwrap().expose_secret(),
            TOKEN_A
        );
    }
}
