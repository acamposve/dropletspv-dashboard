use rust_decimal::Decimal;
use serde::Serialize;
use time::OffsetDateTime;

use crate::cost::validate_monthly_cost_usd;
use crate::errors::DomainError;
use crate::validation::{DropletName, ImageRef, RegionSlug, SizeSlug, SshKeyRef, validate_tags};

/// Validated request for creating a Droplet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CreateDropletRequest {
    pub name: DropletName,
    pub region: RegionSlug,
    pub size: SizeSlug,
    pub image: ImageRef,
    pub ssh_keys: Vec<SshKeyRef>,
    pub backups: bool,
    pub ipv6: bool,
    pub monitoring: bool,
    pub tags: Vec<String>,
}

impl CreateDropletRequest {
    /// Performs the domain validations that require cross-field checks.
    pub fn validate(&self) -> Result<(), DomainError> {
        if self.ssh_keys.is_empty() {
            return Err(DomainError::SshKeysRequired);
        }

        self.image.validate()?;
        for ssh_key in &self.ssh_keys {
            ssh_key.validate()?;
        }
        validate_tags(&self.tags)?;

        Ok(())
    }
}

/// Cost summary that must be displayed before confirming a creation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CreateDropletQuote {
    pub request: CreateDropletRequest,
    pub monthly_cost_usd: Decimal,
    pub catalog_fetched_at: OffsetDateTime,
}

impl CreateDropletQuote {
    /// Builds and validates a creation quote.
    pub fn new(
        request: CreateDropletRequest,
        monthly_cost_usd: Decimal,
        catalog_fetched_at: OffsetDateTime,
    ) -> Result<Self, DomainError> {
        request.validate()?;
        validate_monthly_cost_usd(monthly_cost_usd)?;

        Ok(Self {
            request,
            monthly_cost_usd,
            catalog_fetched_at,
        })
    }

    /// Validates an existing quote.
    pub fn validate(&self) -> Result<(), DomainError> {
        self.request.validate()?;
        validate_monthly_cost_usd(self.monthly_cost_usd)
    }
}

/// Data shown in the first confirmation modal before deleting a Droplet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DropletDeletionPreview {
    pub id: crate::droplet::DropletId,
    pub name: String,
    pub ip_v4: Option<std::net::Ipv4Addr>,
    pub region: String,
    pub size_slug: String,
    pub monthly_cost_usd: Decimal,
}

/// Two-step confirmation required before sending `DELETE`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeleteDropletConfirmation {
    pub preview: DropletDeletionPreview,
    pub typed_name: String,
    pub acknowledged_irreversible: bool,
    pub confirmed_at: OffsetDateTime,
}

impl DeleteDropletConfirmation {
    /// Validates the preview, the irreversible acknowledgement and the exact typed name.
    pub fn validate(&self) -> Result<(), DomainError> {
        validate_deletion_preview(&self.preview)?;

        if !self.acknowledged_irreversible {
            return Err(DomainError::DeletionNotAcknowledged);
        }
        if self.typed_name != self.preview.name {
            return Err(DomainError::DeletionNameMismatch);
        }

        Ok(())
    }
}

fn validate_deletion_preview(preview: &DropletDeletionPreview) -> Result<(), DomainError> {
    if preview.id.0 == 0 {
        return Err(DomainError::InvalidDeletionPreview {
            reason: "droplet id must be positive",
        });
    }
    if preview.name.trim().is_empty() {
        return Err(DomainError::InvalidDeletionPreview {
            reason: "droplet name must not be empty",
        });
    }
    if preview.region.trim().is_empty() {
        return Err(DomainError::InvalidDeletionPreview {
            reason: "region must not be empty",
        });
    }
    if preview.size_slug.trim().is_empty() {
        return Err(DomainError::InvalidDeletionPreview {
            reason: "size slug must not be empty",
        });
    }

    validate_monthly_cost_usd(preview.monthly_cost_usd)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use time::OffsetDateTime;

    use super::*;
    use crate::droplet::DropletId;

    fn sample_request() -> CreateDropletRequest {
        CreateDropletRequest {
            name: DropletName::new("web-01").unwrap(),
            region: RegionSlug::new("nyc3").unwrap(),
            size: SizeSlug::new("s-1vcpu-1gb").unwrap(),
            image: ImageRef::from_slug("ubuntu-24-04-x64").unwrap(),
            ssh_keys: vec![
                SshKeyRef::from_id(123).unwrap(),
                SshKeyRef::from_fingerprint("SHA256:abcDEF0123+/=").unwrap(),
            ],
            backups: true,
            ipv6: false,
            monitoring: true,
            tags: vec!["web".to_owned(), "env:prod".to_owned()],
        }
    }

    fn preview() -> DropletDeletionPreview {
        DropletDeletionPreview {
            id: DropletId(42),
            name: "web-01".to_owned(),
            ip_v4: Some(std::net::Ipv4Addr::new(203, 0, 113, 10)),
            region: "nyc3".to_owned(),
            size_slug: "s-1vcpu-1gb".to_owned(),
            monthly_cost_usd: Decimal::new(600, 2),
        }
    }

    fn sample_confirmation() -> DeleteDropletConfirmation {
        DeleteDropletConfirmation {
            preview: preview(),
            typed_name: "web-01".to_owned(),
            acknowledged_irreversible: true,
            confirmed_at: OffsetDateTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn valid_request_passes_validation() {
        assert!(sample_request().validate().is_ok());
    }

    #[test]
    fn request_requires_at_least_one_ssh_key() {
        let mut request = sample_request();
        request.ssh_keys.clear();

        assert_eq!(request.validate(), Err(DomainError::SshKeysRequired));
    }

    #[test]
    fn request_rejects_invalid_image_and_ssh_ids() {
        let mut request = sample_request();
        request.image = ImageRef::Id(0);
        assert!(matches!(
            request.validate(),
            Err(DomainError::InvalidImageRef { .. })
        ));

        let mut request = sample_request();
        request.ssh_keys = vec![SshKeyRef::Id(0)];
        assert!(matches!(
            request.validate(),
            Err(DomainError::InvalidSshKeyRef { .. })
        ));
    }

    #[test]
    fn request_rejects_invalid_tags() {
        let mut request = sample_request();
        request.tags = vec!["web".to_owned(), "web".to_owned()];
        assert!(matches!(
            request.validate(),
            Err(DomainError::DuplicateTag { .. })
        ));

        request.tags = vec!["not valid".to_owned()];
        assert!(matches!(
            request.validate(),
            Err(DomainError::InvalidTag { .. })
        ));
    }

    #[test]
    fn request_serialization_matches_the_api_body_shape() {
        let value = serde_json::to_value(sample_request()).unwrap();

        assert_eq!(value["name"], json!("web-01"));
        assert_eq!(value["region"], json!("nyc3"));
        assert_eq!(value["size"], json!("s-1vcpu-1gb"));
        assert_eq!(value["image"], json!("ubuntu-24-04-x64"));
        assert_eq!(value["ssh_keys"][0], json!(123));
        assert_eq!(value["ssh_keys"][1], json!("SHA256:abcDEF0123+/="));
        assert_eq!(value["backups"], json!(true));
        assert_eq!(value["ipv6"], json!(false));
        assert_eq!(value["monitoring"], json!(true));
        assert_eq!(value["tags"], json!(["web", "env:prod"]));
    }

    #[test]
    fn quote_is_validated_before_creation() {
        let quote = CreateDropletQuote::new(
            sample_request(),
            Decimal::new(600, 2),
            OffsetDateTime::UNIX_EPOCH,
        )
        .unwrap();

        assert_eq!(quote.monthly_cost_usd, Decimal::new(600, 2));
        assert!(quote.validate().is_ok());
    }

    #[test]
    fn quote_rejects_negative_cost_and_invalid_request() {
        let error = CreateDropletQuote::new(
            sample_request(),
            Decimal::new(-1, 2),
            OffsetDateTime::UNIX_EPOCH,
        )
        .unwrap_err();
        assert_eq!(error, DomainError::NegativeMonthlyCost);

        let mut invalid_request = sample_request();
        invalid_request.ssh_keys.clear();
        let error = CreateDropletQuote::new(
            invalid_request,
            Decimal::new(600, 2),
            OffsetDateTime::UNIX_EPOCH,
        )
        .unwrap_err();
        assert_eq!(error, DomainError::SshKeysRequired);
    }

    #[test]
    fn valid_delete_confirmation_matches_name_and_acknowledges() {
        assert!(sample_confirmation().validate().is_ok());
    }

    #[test]
    fn delete_confirmation_requires_exact_name() {
        for typed_name in ["WEB-01", "web-01 ", "web-1"] {
            let mut confirmation = sample_confirmation();
            confirmation.typed_name = typed_name.to_owned();

            assert_eq!(
                confirmation.validate(),
                Err(DomainError::DeletionNameMismatch)
            );
        }
    }

    #[test]
    fn delete_confirmation_requires_acknowledgement() {
        let mut confirmation = sample_confirmation();
        confirmation.acknowledged_irreversible = false;

        assert_eq!(
            confirmation.validate(),
            Err(DomainError::DeletionNotAcknowledged)
        );
    }

    #[test]
    fn delete_confirmation_rejects_invalid_preview() {
        let mut confirmation = sample_confirmation();
        confirmation.preview.id = DropletId(0);
        assert!(matches!(
            confirmation.validate(),
            Err(DomainError::InvalidDeletionPreview { .. })
        ));

        let mut confirmation = sample_confirmation();
        confirmation.preview.name = " ".to_owned();
        confirmation.typed_name = " ".to_owned();
        assert!(matches!(
            confirmation.validate(),
            Err(DomainError::InvalidDeletionPreview { .. })
        ));

        let mut confirmation = sample_confirmation();
        confirmation.preview.monthly_cost_usd = Decimal::new(-1, 2);
        assert_eq!(
            confirmation.validate(),
            Err(DomainError::NegativeMonthlyCost)
        );
    }
}
