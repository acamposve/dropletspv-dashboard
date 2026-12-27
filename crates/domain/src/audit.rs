use time::OffsetDateTime;

use crate::droplet::DropletId;
use crate::errors::DomainError;

const MAX_DETAIL_LEN: usize = 2048;
const SECRET_MARKERS: [&str; 5] = ["dop_v1_", "doo_v1_", "dor_v1_", "bearer ", "authorization:"];

/// Mutation kinds recorded by the local audit log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AuditAction {
    CreateDroplet,
    DeleteDroplet,
}

impl AuditAction {
    /// Stable textual representation used by persistence adapters.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CreateDroplet => "create_droplet",
            Self::DeleteDroplet => "delete_droplet",
        }
    }
}

/// Result of a recorded mutation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AuditOutcome {
    Succeeded,
    Failed,
    Rejected,
    Cancelled,
}

impl AuditOutcome {
    /// Stable textual representation used by persistence adapters.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Rejected => "rejected",
            Self::Cancelled => "cancelled",
        }
    }
}

/// One local audit record. It must never contain a DigitalOcean token or Authorization header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEntry {
    pub occurred_at: OffsetDateTime,
    pub action: AuditAction,
    pub droplet_id: Option<DropletId>,
    pub droplet_name: Option<String>,
    pub outcome: AuditOutcome,
    pub detail: Option<String>,
}

impl AuditEntry {
    /// Ensures the entry is traceable and free of recognizable secret markers.
    pub fn validate(&self) -> Result<(), DomainError> {
        if self.droplet_id.is_none() && self.droplet_name.is_none() {
            return Err(DomainError::InvalidAuditEntry {
                reason: "a droplet id or name is required",
            });
        }
        if matches!(self.droplet_id, Some(DropletId(0))) {
            return Err(DomainError::InvalidAuditEntry {
                reason: "droplet id must be positive",
            });
        }

        if let Some(name) = &self.droplet_name {
            validate_audit_text("droplet name", name)?;
        }
        if let Some(detail) = &self.detail {
            if detail.len() > MAX_DETAIL_LEN {
                return Err(DomainError::InvalidAuditEntry {
                    reason: "detail is longer than 2048 characters",
                });
            }
            validate_audit_text("detail", detail)?;
        }

        Ok(())
    }
}

fn validate_audit_text(field: &str, value: &str) -> Result<(), DomainError> {
    if value.trim().is_empty() {
        return Err(DomainError::InvalidAuditEntry {
            reason: match field {
                "detail" => "detail must not be empty when present",
                _ => "droplet name must not be empty when present",
            },
        });
    }
    if value.chars().any(char::is_control) {
        return Err(DomainError::InvalidAuditEntry {
            reason: "control characters are not allowed",
        });
    }

    let lower = value.to_ascii_lowercase();
    if SECRET_MARKERS.iter().any(|marker| lower.contains(marker)) {
        return Err(DomainError::InvalidAuditEntry {
            reason: "audit entries must not contain tokens or authorization headers",
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use time::OffsetDateTime;

    use super::*;

    fn sample_entry() -> AuditEntry {
        AuditEntry {
            occurred_at: OffsetDateTime::UNIX_EPOCH,
            action: AuditAction::CreateDroplet,
            droplet_id: Some(DropletId(1)),
            droplet_name: Some("web-01".to_owned()),
            outcome: AuditOutcome::Succeeded,
            detail: Some("created".to_owned()),
        }
    }

    #[test]
    fn valid_entry_passes_validation() {
        assert!(sample_entry().validate().is_ok());
    }

    #[test]
    fn entry_requires_an_identifier() {
        let mut entry = sample_entry();
        entry.droplet_id = None;
        entry.droplet_name = None;

        assert!(matches!(
            entry.validate(),
            Err(DomainError::InvalidAuditEntry { .. })
        ));
    }

    #[test]
    fn entry_rejects_zero_id_and_empty_name() {
        let mut entry = sample_entry();
        entry.droplet_id = Some(DropletId(0));
        assert!(matches!(
            entry.validate(),
            Err(DomainError::InvalidAuditEntry { .. })
        ));

        let mut entry = sample_entry();
        entry.droplet_name = Some("  ".to_owned());
        assert!(matches!(
            entry.validate(),
            Err(DomainError::InvalidAuditEntry { .. })
        ));
    }

    #[test]
    fn entry_rejects_secret_markers_in_text_fields() {
        for detail in [
            "Authorization: Bearer abc",
            "token dop_v1_fake_value",
            "doo_v1_fake",
            "dor_v1_fake",
            "bearer abc",
        ] {
            let mut entry = sample_entry();
            entry.detail = Some(detail.to_owned());
            assert!(
                matches!(entry.validate(), Err(DomainError::InvalidAuditEntry { .. })),
                "should reject {detail:?}"
            );
        }

        let mut entry = sample_entry();
        entry.droplet_name = Some("token-dop_v1_fake".to_owned());
        assert!(matches!(
            entry.validate(),
            Err(DomainError::InvalidAuditEntry { .. })
        ));
    }

    #[test]
    fn entry_rejects_control_characters_and_long_detail() {
        let mut entry = sample_entry();
        entry.detail = Some("line\nbreak".to_owned());
        assert!(matches!(
            entry.validate(),
            Err(DomainError::InvalidAuditEntry { .. })
        ));

        let mut entry = sample_entry();
        entry.detail = Some("a".repeat(MAX_DETAIL_LEN + 1));
        assert!(matches!(
            entry.validate(),
            Err(DomainError::InvalidAuditEntry { .. })
        ));
    }

    #[test]
    fn actions_and_outcomes_have_stable_string_forms() {
        assert_eq!(AuditAction::CreateDroplet.as_str(), "create_droplet");
        assert_eq!(AuditAction::DeleteDroplet.as_str(), "delete_droplet");
        assert_eq!(AuditOutcome::Succeeded.as_str(), "succeeded");
        assert_eq!(AuditOutcome::Failed.as_str(), "failed");
        assert_eq!(AuditOutcome::Rejected.as_str(), "rejected");
        assert_eq!(AuditOutcome::Cancelled.as_str(), "cancelled");
    }
}
