use rust_decimal::Decimal;

use crate::droplet::DropletSummary;
use crate::errors::DomainError;

/// Validates a monthly cost expressed in US dollars.
pub fn validate_monthly_cost_usd(amount: Decimal) -> Result<(), DomainError> {
    if amount < Decimal::ZERO {
        return Err(DomainError::NegativeMonthlyCost);
    }
    Ok(())
}

/// Sums the monthly plan cost of the provided Droplets.
///
/// Backups, snapshots, transfer, reserved IPs and taxes are outside this estimate.
pub fn total_monthly_cost_usd(droplets: &[DropletSummary]) -> Result<Decimal, DomainError> {
    let mut total = Decimal::ZERO;
    for droplet in droplets {
        validate_monthly_cost_usd(droplet.monthly_cost_usd)?;
        total = total
            .checked_add(droplet.monthly_cost_usd)
            .ok_or(DomainError::CostOverflow)?;
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use rust_decimal::Decimal;
    use time::OffsetDateTime;

    use super::*;
    use crate::droplet::{BackupStatus, DropletId, DropletStatus};

    fn summary(id: u64, monthly_cost_usd: Decimal) -> DropletSummary {
        DropletSummary {
            id: DropletId(id),
            name: format!("web-{id}"),
            status: DropletStatus::Active,
            region: "nyc3".to_owned(),
            size_slug: "s-1vcpu-1gb".to_owned(),
            vcpus: 1,
            memory_mb: 1024,
            disk_gb: 25,
            ip_v4: Some(Ipv4Addr::new(203, 0, 113, 10)),
            tags: vec!["web".to_owned()],
            monthly_cost_usd,
            backup_status: BackupStatus::Current,
            last_backup_at: Some(OffsetDateTime::UNIX_EPOCH),
            last_snapshot_at: None,
        }
    }

    #[test]
    fn validate_monthly_cost_accepts_zero_and_positive_amounts() {
        assert!(validate_monthly_cost_usd(Decimal::ZERO).is_ok());
        assert!(validate_monthly_cost_usd(Decimal::new(600, 2)).is_ok());
    }

    #[test]
    fn validate_monthly_cost_rejects_negative_amounts() {
        assert_eq!(
            validate_monthly_cost_usd(Decimal::new(-1, 0)),
            Err(DomainError::NegativeMonthlyCost)
        );
    }

    #[test]
    fn total_cost_of_an_empty_list_is_zero() {
        assert_eq!(total_monthly_cost_usd(&[]).unwrap(), Decimal::ZERO);
    }

    #[test]
    fn total_cost_sums_plan_prices_without_floating_point() {
        let droplets = vec![
            summary(1, Decimal::new(600, 2)),
            summary(2, Decimal::new(1250, 2)),
            summary(3, Decimal::new(0, 2)),
        ];

        assert_eq!(
            total_monthly_cost_usd(&droplets).unwrap(),
            Decimal::new(1850, 2)
        );
    }

    #[test]
    fn total_cost_rejects_a_negative_plan_price() {
        let droplets = vec![summary(1, Decimal::new(-1, 2))];
        assert_eq!(
            total_monthly_cost_usd(&droplets),
            Err(DomainError::NegativeMonthlyCost)
        );
    }
}
