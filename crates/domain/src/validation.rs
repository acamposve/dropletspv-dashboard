use std::collections::HashSet;
use std::fmt;

use serde::Serialize;

use crate::errors::DomainError;

/// Maximum number of tags accepted for a Droplet creation request.
pub const MAX_TAGS: usize = 20;
/// Maximum length in bytes of a tag.
pub const MAX_TAG_LEN: usize = 255;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct DropletName(String);

impl DropletName {
    /// Builds a validated Droplet name.
    pub fn new(value: impl Into<String>) -> Result<Self, DomainError> {
        let value = value.into();
        validate_droplet_name(&value)?;
        Ok(Self(value))
    }

    /// Borrows the validated name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for DropletName {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for DropletName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct RegionSlug(String);

impl RegionSlug {
    /// Builds a validated region slug.
    pub fn new(value: impl Into<String>) -> Result<Self, DomainError> {
        let value = value.into();
        validate_region_slug(&value)?;
        Ok(Self(value))
    }

    /// Borrows the validated region slug.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for RegionSlug {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for RegionSlug {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct SizeSlug(String);

impl SizeSlug {
    /// Builds a validated size slug.
    pub fn new(value: impl Into<String>) -> Result<Self, DomainError> {
        let value = value.into();
        validate_size_slug(&value)?;
        Ok(Self(value))
    }

    /// Borrows the validated size slug.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for SizeSlug {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for SizeSlug {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A DigitalOcean image reference: a numeric image ID or a distribution slug.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(untagged)]
pub enum ImageRef {
    Id(u64),
    Slug(String),
}

impl ImageRef {
    /// Builds an image reference from a numeric image ID.
    pub fn from_id(id: u64) -> Result<Self, DomainError> {
        let reference = Self::Id(id);
        reference.validate()?;
        Ok(reference)
    }

    /// Builds an image reference from a distribution slug.
    pub fn from_slug(slug: impl Into<String>) -> Result<Self, DomainError> {
        let slug = slug.into();
        let reference = Self::Slug(slug);
        reference.validate()?;
        Ok(reference)
    }

    /// Validates the image reference.
    pub fn validate(&self) -> Result<(), DomainError> {
        match self {
            Self::Id(0) => Err(DomainError::InvalidImageRef {
                reason: "image id must be positive",
            }),
            Self::Id(_) => Ok(()),
            Self::Slug(slug) => validate_image_slug(slug),
        }
    }
}

/// An SSH key reference: a numeric key ID or a key fingerprint.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(untagged)]
pub enum SshKeyRef {
    Id(u64),
    Fingerprint(String),
}

impl SshKeyRef {
    /// Builds an SSH key reference from a numeric key ID.
    pub fn from_id(id: u64) -> Result<Self, DomainError> {
        let reference = Self::Id(id);
        reference.validate()?;
        Ok(reference)
    }

    /// Builds an SSH key reference from a fingerprint.
    pub fn from_fingerprint(value: impl Into<String>) -> Result<Self, DomainError> {
        let value = value.into();
        let reference = Self::Fingerprint(value);
        reference.validate()?;
        Ok(reference)
    }

    /// Validates the SSH key reference.
    pub fn validate(&self) -> Result<(), DomainError> {
        match self {
            Self::Id(0) => Err(DomainError::InvalidSshKeyRef {
                reason: "SSH key id must be positive",
            }),
            Self::Id(_) => Ok(()),
            Self::Fingerprint(value) => validate_ssh_key_fingerprint(value),
        }
    }
}

/// Validates the tags that accompany a Droplet creation request.
pub fn validate_tags(tags: &[String]) -> Result<(), DomainError> {
    if tags.len() > MAX_TAGS {
        return Err(DomainError::TooManyTags { max: MAX_TAGS });
    }

    let mut seen = HashSet::with_capacity(tags.len());
    for tag in tags {
        validate_tag(tag)?;
        if !seen.insert(tag.as_str()) {
            return Err(DomainError::DuplicateTag { tag: tag.clone() });
        }
    }

    Ok(())
}

fn validate_droplet_name(value: &str) -> Result<(), DomainError> {
    if value.is_empty() || value.len() > 63 {
        return Err(DomainError::InvalidDropletName {
            reason: "length must be between 1 and 63 ASCII characters",
        });
    }
    if !value.is_ascii() {
        return Err(DomainError::InvalidDropletName {
            reason: "only ASCII characters are allowed",
        });
    }

    let bytes = value.as_bytes();
    if !bytes[0].is_ascii_alphanumeric() || !bytes[bytes.len() - 1].is_ascii_alphanumeric() {
        return Err(DomainError::InvalidDropletName {
            reason: "must start and end with a letter or digit",
        });
    }
    if !bytes
        .iter()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
    {
        return Err(DomainError::InvalidDropletName {
            reason: "only letters, digits, '.' and '-' are allowed",
        });
    }

    Ok(())
}

fn validate_region_slug(value: &str) -> Result<(), DomainError> {
    if value.is_empty() || value.len() > 64 {
        return Err(DomainError::InvalidRegionSlug {
            reason: "length must be between 1 and 64 ASCII characters",
        });
    }
    if !value.is_ascii() {
        return Err(DomainError::InvalidRegionSlug {
            reason: "only ASCII characters are allowed",
        });
    }
    if !value
        .bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err(DomainError::InvalidRegionSlug {
            reason: "only lowercase letters, digits and '-' are allowed",
        });
    }
    if value.starts_with('-') || value.ends_with('-') {
        return Err(DomainError::InvalidRegionSlug {
            reason: "must not start or end with '-'",
        });
    }

    Ok(())
}

fn validate_size_slug(value: &str) -> Result<(), DomainError> {
    if value.is_empty() || value.len() > 64 {
        return Err(DomainError::InvalidSizeSlug {
            reason: "length must be between 1 and 64 ASCII characters",
        });
    }
    if !value.is_ascii() {
        return Err(DomainError::InvalidSizeSlug {
            reason: "only ASCII characters are allowed",
        });
    }

    let bytes = value.as_bytes();
    if !bytes[0].is_ascii_lowercase() && !bytes[0].is_ascii_digit() {
        return Err(DomainError::InvalidSizeSlug {
            reason: "must start with a lowercase letter or digit",
        });
    }
    if !bytes.iter().all(|byte| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'-' | b'_')
    }) {
        return Err(DomainError::InvalidSizeSlug {
            reason: "only lowercase letters, digits, '.', '-' and '_' are allowed",
        });
    }

    Ok(())
}

fn validate_image_slug(value: &str) -> Result<(), DomainError> {
    if value.is_empty() || value.len() > 128 {
        return Err(DomainError::InvalidImageRef {
            reason: "image slug length must be between 1 and 128 ASCII characters",
        });
    }
    if !value.is_ascii() {
        return Err(DomainError::InvalidImageRef {
            reason: "only ASCII characters are allowed",
        });
    }

    let bytes = value.as_bytes();
    if !bytes[0].is_ascii_lowercase() && !bytes[0].is_ascii_digit() {
        return Err(DomainError::InvalidImageRef {
            reason: "image slug must start with a lowercase letter or digit",
        });
    }
    if !bytes.iter().all(|byte| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'-' | b'_')
    }) {
        return Err(DomainError::InvalidImageRef {
            reason: "only lowercase letters, digits, '.', '-' and '_' are allowed",
        });
    }

    Ok(())
}

fn validate_ssh_key_fingerprint(value: &str) -> Result<(), DomainError> {
    if value.is_empty() || value.len() > 512 {
        return Err(DomainError::InvalidSshKeyRef {
            reason: "fingerprint length must be between 1 and 512 characters",
        });
    }
    if !value.is_ascii() {
        return Err(DomainError::InvalidSshKeyRef {
            reason: "only ASCII characters are allowed",
        });
    }
    if value
        .bytes()
        .any(|byte| byte.is_ascii_control() || byte.is_ascii_whitespace())
    {
        return Err(DomainError::InvalidSshKeyRef {
            reason: "fingerprint must not contain whitespace or control characters",
        });
    }

    Ok(())
}

fn validate_tag(tag: &str) -> Result<(), DomainError> {
    if tag.is_empty() {
        return Err(DomainError::InvalidTag {
            reason: "tag must not be empty",
        });
    }
    if tag.len() > MAX_TAG_LEN {
        return Err(DomainError::InvalidTag {
            reason: "tag is longer than 255 characters",
        });
    }
    if !tag.is_ascii() {
        return Err(DomainError::InvalidTag {
            reason: "only ASCII characters are allowed",
        });
    }
    if !tag
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b':' | b'-'))
    {
        return Err(DomainError::InvalidTag {
            reason: "only letters, digits, '.', '_', ':' and '-' are allowed",
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn droplet_name_accepts_hostname_like_values() {
        let max_length_name = "a".repeat(63);
        for value in [
            "web",
            "web-01",
            "web-01.example.com",
            "A1",
            max_length_name.as_str(),
        ] {
            assert!(DropletName::new(value).is_ok(), "should accept {value:?}");
        }
    }

    #[test]
    fn droplet_name_rejects_invalid_values() {
        let too_long = "a".repeat(64);
        for value in [
            "",
            "-web",
            "web-",
            "web_01",
            "web 01",
            "web\n01",
            "webé",
            too_long.as_str(),
        ] {
            let error = DropletName::new(value).unwrap_err();
            assert!(
                matches!(error, DomainError::InvalidDropletName { .. }),
                "unexpected error for {value:?}: {error:?}"
            );
        }
    }

    #[test]
    fn region_slug_is_lowercase_and_not_edged_by_hyphen() {
        assert_eq!(RegionSlug::new("nyc3").unwrap().as_str(), "nyc3");
        assert_eq!(RegionSlug::new("us-east-1").unwrap().as_str(), "us-east-1");

        for value in ["", "NYC3", "-nyc3", "nyc3-", "nyc 3", "nyc_3"] {
            assert!(
                matches!(
                    RegionSlug::new(value),
                    Err(DomainError::InvalidRegionSlug { .. })
                ),
                "should reject {value:?}"
            );
        }
    }

    #[test]
    fn size_slug_accepts_digitalocean_style_slugs() {
        assert!(SizeSlug::new("s-1vcpu-1gb").is_ok());
        assert!(SizeSlug::new("g-2vcpu-8gb").is_ok());
        assert!(SizeSlug::new("m-2vcpu-4gb").is_ok());

        for value in ["", "S-1VCPU-1GB", "-s-1vcpu-1gb", "s 1vcpu 1gb", "s/1vcpu"] {
            assert!(
                matches!(
                    SizeSlug::new(value),
                    Err(DomainError::InvalidSizeSlug { .. })
                ),
                "should reject {value:?}"
            );
        }
    }

    #[test]
    fn image_refs_accept_positive_ids_and_distribution_slugs() {
        assert_eq!(ImageRef::from_id(123).unwrap(), ImageRef::Id(123));
        assert_eq!(
            ImageRef::from_slug("ubuntu-24-04-x64").unwrap(),
            ImageRef::Slug("ubuntu-24-04-x64".to_owned())
        );
        assert!(matches!(
            ImageRef::from_id(0),
            Err(DomainError::InvalidImageRef { .. })
        ));
        assert!(matches!(
            ImageRef::from_slug(""),
            Err(DomainError::InvalidImageRef { .. })
        ));
        assert!(matches!(
            ImageRef::from_slug("Ubuntu"),
            Err(DomainError::InvalidImageRef { .. })
        ));
    }

    #[test]
    fn ssh_key_refs_accept_ids_and_fingerprints() {
        assert_eq!(SshKeyRef::from_id(42).unwrap(), SshKeyRef::Id(42));
        assert_eq!(
            SshKeyRef::from_fingerprint("SHA256:abcDEF0123+/=").unwrap(),
            SshKeyRef::Fingerprint("SHA256:abcDEF0123+/=".to_owned())
        );

        assert!(matches!(
            SshKeyRef::from_id(0),
            Err(DomainError::InvalidSshKeyRef { .. })
        ));
        for value in ["", "with space", "line\nbreak"] {
            assert!(matches!(
                SshKeyRef::from_fingerprint(value),
                Err(DomainError::InvalidSshKeyRef { .. })
            ));
        }
    }

    #[test]
    fn tags_accept_the_documented_alphabet() {
        let tags = vec![
            "web".to_owned(),
            "env:prod".to_owned(),
            "team.backend_1".to_owned(),
            "a-b".to_owned(),
        ];
        assert!(validate_tags(&tags).is_ok());
    }

    #[test]
    fn tags_reject_invalid_values_and_duplicates() {
        for tag in ["", "with space", "slash/tag", "tilde~", "acentué"] {
            assert!(
                matches!(
                    validate_tags(&[tag.to_owned()]),
                    Err(DomainError::InvalidTag { .. })
                ),
                "should reject {tag:?}"
            );
        }

        let too_long = "a".repeat(MAX_TAG_LEN + 1);
        assert!(matches!(
            validate_tags(&[too_long]),
            Err(DomainError::InvalidTag { .. })
        ));

        let duplicate = vec!["web".to_owned(), "web".to_owned()];
        assert!(matches!(
            validate_tags(&duplicate),
            Err(DomainError::DuplicateTag { .. })
        ));
    }

    #[test]
    fn tags_limit_is_twenty() {
        let tags = (0..MAX_TAGS)
            .map(|i| format!("tag-{i}"))
            .collect::<Vec<_>>();
        assert!(validate_tags(&tags).is_ok());

        let mut too_many = tags;
        too_many.push("tag-20".to_owned());
        assert!(matches!(
            validate_tags(&too_many),
            Err(DomainError::TooManyTags { max: MAX_TAGS })
        ));
    }
}
