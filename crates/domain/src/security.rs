use std::fmt;

use secrecy::{ExposeSecret, SecretString};

use crate::errors::CredentialError;

const MAX_TOKEN_LEN: usize = 512;

/// A DigitalOcean token whose value is redacted from `Debug` and zeroized on drop.
#[derive(Clone)]
pub struct DigitalOceanToken(SecretString);

impl DigitalOceanToken {
    /// Validates and wraps a token.
    pub fn new(value: impl Into<String>) -> Result<Self, CredentialError> {
        let value = value.into();
        validate_token(&value)?;
        Ok(Self(SecretString::from(value)))
    }

    /// Explicitly exposes the token to the transport layer.
    ///
    /// Callers must never log, serialize or persist the returned value.
    pub fn expose_secret(&self) -> &str {
        self.0.expose_secret()
    }
}

impl fmt::Debug for DigitalOceanToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DigitalOceanToken([REDACTED])")
    }
}

fn validate_token(value: &str) -> Result<(), CredentialError> {
    if value.is_empty() || value.len() > MAX_TOKEN_LEN {
        return Err(CredentialError::InvalidToken {
            reason: "length must be between 1 and 512 characters",
        });
    }
    if !value.is_ascii() {
        return Err(CredentialError::InvalidToken {
            reason: "only ASCII characters are allowed",
        });
    }
    if value
        .bytes()
        .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
    {
        return Err(CredentialError::InvalidToken {
            reason: "whitespace and control characters are not allowed",
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAKE_TOKEN: &str = "dop_v1_fake_token_for_tests_only";

    #[test]
    fn token_accepts_a_valid_value() {
        let token = DigitalOceanToken::new(FAKE_TOKEN).unwrap();
        assert_eq!(token.expose_secret(), FAKE_TOKEN);
    }

    #[test]
    fn token_rejects_invalid_values() {
        for value in [
            String::new(),
            " with-space".to_owned(),
            "line\nbreak".to_owned(),
            "non-ascii-é".to_owned(),
            "a".repeat(MAX_TOKEN_LEN + 1),
        ] {
            assert!(
                matches!(
                    DigitalOceanToken::new(value.as_str()),
                    Err(CredentialError::InvalidToken { .. })
                ),
                "should reject {value:?}"
            );
        }
    }

    #[test]
    fn debug_output_never_contains_the_secret() {
        let token = DigitalOceanToken::new(FAKE_TOKEN).unwrap();
        let debug = format!("{token:?}");

        assert_eq!(debug, "DigitalOceanToken([REDACTED])");
        assert!(!debug.contains(FAKE_TOKEN));
    }
}
