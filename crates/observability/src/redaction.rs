use std::sync::LazyLock;

use regex::Regex;

static SENSITIVE_TEXT_FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)\b(?:authorization|token|secret|password)\s*[:=]\s*(?:"(?:[^"\\]|\\.)*"|[^\s,}"'\]]+)"#,
    )
    .expect("the sensitive-field redaction pattern is valid")
});

static AUTHORIZATION_HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bauthorization\s*[:=]\s*(?:[a-z][a-z0-9.-]*\s+)?[^\s,}"'\]]+"#)
        .expect("the authorization header redaction pattern is valid")
});

static SENSITIVE_JSON_FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)"(?:authorization|token|secret|password)"\s*:\s*(?:"(?:[^"\\]|\\.)*"|null|true|false|-?\d+(?:\.\d+)?)"#,
    )
    .expect("the JSON field redaction pattern is valid")
});

static BEARER_TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bBearer\s+[A-Za-z0-9._~+/=-]+")
        .expect("the Bearer token redaction pattern is valid")
});

static DIGITALOCEAN_TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:dop_v1_|doo_v1_|dor_v1_)[A-Za-z0-9._-]+")
        .expect("the DigitalOcean token redaction pattern is valid")
});

/// Removes credentials and sensitive fields from one log line or error message.
///
/// The policy is intentionally conservative: values associated with
/// `authorization`, `token`, `secret` or `password` are removed, as are
/// DigitalOcean token prefixes and `Bearer` values. Non-sensitive text is
/// preserved.
pub fn redact(input: &str) -> String {
    let mut output = AUTHORIZATION_HEADER
        .replace_all(input, "[REDACTED]")
        .into_owned();
    output = SENSITIVE_JSON_FIELD
        .replace_all(&output, "\"[REDACTED]\":\"[REDACTED]\"")
        .into_owned();
    output = SENSITIVE_TEXT_FIELD
        .replace_all(&output, "[REDACTED]")
        .into_owned();
    output = BEARER_TOKEN.replace_all(&output, "[REDACTED]").into_owned();
    output = DIGITALOCEAN_TOKEN
        .replace_all(&output, "[REDACTED]")
        .into_owned();
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAKE_TOKEN: &str = "dop_v1_fake_redaction_test_token";

    #[test]
    fn removes_digital_ocean_token_prefixes() {
        for token in [
            FAKE_TOKEN,
            "doo_v1_application_token",
            "dor_v1_refresh_token",
        ] {
            let output = redact(&format!("request failed with {token} in the body"));
            assert!(!output.contains(token), "leaked {token}: {output}");
        }
    }

    #[test]
    fn removes_authorization_headers_and_bearer_values() {
        let input = format!("Authorization: Bearer {FAKE_TOKEN}");
        let output = redact(&input);

        assert!(!output.contains("Authorization"), "{output}");
        assert!(!output.contains("Bearer"), "{output}");
        assert!(!output.contains(FAKE_TOKEN), "{output}");
        assert_eq!(output, "[REDACTED]");

        assert_eq!(redact("Authorization: Basic dXNlcjpwYXNz"), "[REDACTED]");
    }

    #[test]
    fn removes_sensitive_json_and_key_value_fields() {
        let json = format!(
            r#"{{"message":"x","authorization":"Bearer {FAKE_TOKEN}","token":"another-secret"}}"#
        );
        let output = redact(&json);
        assert!(!output.contains(FAKE_TOKEN), "{output}");
        assert!(!output.contains("authorization"), "{output}");
        assert!(!output.contains("another-secret"), "{output}");

        let key_value = format!("token={FAKE_TOKEN} password=secret secret=value");
        let output = redact(&key_value);
        assert!(!output.contains(FAKE_TOKEN), "{output}");
        assert!(!output.contains("password="), "{output}");
        assert!(!output.contains("secret=value"), "{output}");
    }

    #[test]
    fn preserves_non_sensitive_text() {
        assert_eq!(
            redact("the token is configured and the request is pending"),
            "the token is configured and the request is pending"
        );
        assert_eq!(
            redact("request rate limited for 7 seconds"),
            "request rate limited for 7 seconds"
        );
    }
}
