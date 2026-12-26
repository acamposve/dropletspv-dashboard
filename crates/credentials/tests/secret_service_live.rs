use std::process;
use std::time::{SystemTime, UNIX_EPOCH};

use dropletspv_credentials::{
    CredentialError, DigitalOceanToken, SecretServiceConfig, SecretServiceStore, SecretStore,
};

struct Cleanup {
    store: SecretServiceStore,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = self.store.delete_token();
    }
}

fn unique_config() -> SecretServiceConfig {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock should be after the Unix epoch")
        .as_nanos();
    SecretServiceConfig::new(
        format!("dropletspv-dashboard-test-{}-{nanos}", process::id()),
        "digitalocean-api-token-test",
        "dropletspv-dashboard integration test",
    )
}

fn is_environment_unavailable(error: &CredentialError) -> bool {
    matches!(
        error,
        CredentialError::Unavailable { .. } | CredentialError::Locked
    )
}

/// Manual integration test for an unlocked Secret Service provider.
///
/// Run it explicitly with:
/// `cargo test -p dropletspv-credentials --test secret_service_live -- --ignored`
#[test]
#[ignore = "requires an unlocked Secret Service provider (oo7-daemon/GNOME Keyring)"]
fn real_secret_service_roundtrip_when_available() {
    let store = SecretServiceStore::with_config(unique_config());

    if let Err(error) = store.delete_token() {
        if is_environment_unavailable(&error) {
            eprintln!("skipping live Secret Service test: {error}");
            return;
        }
        panic!("could not prepare live Secret Service test: {error}");
    }

    let _cleanup = Cleanup {
        store: store.clone(),
    };

    let first =
        DigitalOceanToken::new(format!("dop_v1_live_test_first_{}", process::id())).unwrap();
    let rotated =
        DigitalOceanToken::new(format!("dop_v1_live_test_rotated_{}", process::id())).unwrap();

    store.store_token(&first).unwrap();
    assert_eq!(
        store
            .load_token()
            .unwrap()
            .expect("token should be present")
            .expose_secret(),
        first.expose_secret()
    );

    store.rotate_token(&rotated).unwrap();
    assert_eq!(
        store
            .load_token()
            .unwrap()
            .expect("rotated token should be present")
            .expose_secret(),
        rotated.expose_secret()
    );

    store.delete_token().unwrap();
    assert!(store.load_token().unwrap().is_none());
}
