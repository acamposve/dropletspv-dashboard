mod support;

use dropletspv_app::{CreateDropletDraft, DeleteDropletInput, ErrorCategory};
use dropletspv_domain::{
    Action, ActionStatus, ApiErrorKind, AuditAction, AuditEntry, AuditOutcome,
    CreateDropletOutcome, CreationReconciliation, DeletionReconciliation, DropletId, Image, Region,
    Size, SshKey,
};
use rust_decimal::Decimal;
use support::*;

fn catalogs() -> (Vec<Size>, Vec<Region>, Vec<Image>, Vec<SshKey>) {
    (
        vec![Size {
            slug: "s-1vcpu-1gb".to_owned(),
            vcpus: 1,
            memory_mb: 1024,
            disk_gb: 25,
            price_monthly_usd: Decimal::new(600, 2),
            regions: vec!["nyc3".to_owned()],
            available: true,
        }],
        vec![Region {
            slug: "nyc3".to_owned(),
            name: "New York 3".to_owned(),
            available: true,
            sizes: vec!["s-1vcpu-1gb".to_owned()],
        }],
        vec![Image {
            id: 100,
            name: "Ubuntu 24.04".to_owned(),
            slug: Some("ubuntu-24-04-x64".to_owned()),
            distribution: Some("Ubuntu".to_owned()),
            regions: vec!["nyc3".to_owned()],
            available: true,
        }],
        vec![SshKey {
            id: 7,
            name: "laptop".to_owned(),
            fingerprint: "SHA256:test".to_owned(),
        }],
    )
}

fn configure_catalogs(harness: &Harness) {
    let (sizes, regions, images, ssh_keys) = catalogs();
    harness.api.set_catalogs(sizes, regions, images, ssh_keys);
}

fn draft(name: &str) -> CreateDropletDraft {
    CreateDropletDraft {
        name: name.to_owned(),
        region: "nyc3".to_owned(),
        size_slug: "s-1vcpu-1gb".to_owned(),
        image_ref: "ubuntu-24-04-x64".to_owned(),
        ssh_key_ids: vec![7],
        backups: false,
        ipv6: false,
        monitoring: true,
        tags: vec!["web".to_owned()],
    }
}

fn last_audit(harness: &Harness) -> AuditEntry {
    harness
        .storage
        .lock()
        .unwrap()
        .audit
        .last()
        .cloned()
        .expect("an audit entry should exist")
}

fn assert_clean_audit(harness: &Harness) {
    for entry in &harness.storage.lock().unwrap().audit {
        let text = format!("{entry:?}").to_ascii_lowercase();
        assert!(!text.contains("dop_v1_"));
        assert!(!text.contains("authorization"));
        assert!(!text.contains("bearer "));
    }
}

async fn prepare_ready_create(harness: &mut Harness) {
    let view = harness.service.prepare_create(draft("web-02")).await;
    assert!(
        view.create.prepared.is_some(),
        "creation should be prepared: {:?}",
        view.create.error
    );
}

#[tokio::test]
async fn prepare_create_builds_quote_and_warns_on_duplicate_name() {
    let mut harness = Harness::new();
    harness.set_token();
    configure_catalogs(&harness);
    harness
        .api
        .set_droplets(Ok(vec![summary(1, "web-01", 600)]));
    let _ = harness.service.refresh_dashboard().await;

    let view = harness.service.prepare_create(draft("web-01")).await;
    let quote = view.create.prepared.expect("quote should be prepared");

    assert_eq!(quote.monthly_cost_usd, Decimal::new(600, 2));
    assert_eq!(quote.request.name.as_str(), "web-01");
    assert_eq!(quote.request.region.as_str(), "nyc3");
    assert_eq!(quote.request.size.as_str(), "s-1vcpu-1gb");
    assert!(view.create.duplicate_name_warning);
    assert!(view.create.error.is_none());
    assert!(harness.storage.lock().unwrap().audit.is_empty());
}

#[tokio::test]
async fn prepare_create_rejects_invalid_region_and_audits_rejection() {
    let mut harness = Harness::new();
    harness.set_token();
    configure_catalogs(&harness);

    let mut invalid = draft("web-01");
    invalid.region = "moon-1".to_owned();
    let view = harness.service.prepare_create(invalid).await;

    assert!(view.create.prepared.is_none());
    let error = view.create.error.expect("validation error expected");
    assert_eq!(error.category, ErrorCategory::Validation);
    let entry = last_audit(&harness);
    assert_eq!(entry.action, AuditAction::CreateDroplet);
    assert_eq!(entry.outcome, AuditOutcome::Rejected);
    assert_eq!(entry.droplet_name.as_deref(), Some("web-01"));
    assert_eq!(entry.detail.as_deref(), Some("validation rejected"));
    assert_clean_audit(&harness);
}

#[tokio::test]
async fn prepare_create_requires_fresh_catalogs() {
    let mut harness = Harness::new();
    harness.set_token();
    configure_catalogs(&harness);
    *harness.api.sizes.lock().unwrap() = Err(api_error(ApiErrorKind::Network, "list_sizes"));

    let view = harness.service.prepare_create(draft("web-01")).await;

    assert!(view.create.prepared.is_none());
    assert!(view.catalogs.error.is_some());
    assert!(view.create.error.is_some());
    assert_eq!(last_audit(&harness).outcome, AuditOutcome::Rejected);
    assert_eq!(
        last_audit(&harness).detail.as_deref(),
        Some("catalogs unavailable")
    );
}

#[tokio::test]
async fn execute_create_success_audits_tracks_action_and_refreshes() {
    let mut harness = Harness::new();
    harness.set_token();
    configure_catalogs(&harness);
    let created = summary(2, "web-02", 600);
    harness.api.set_droplets(Ok(vec![created.clone()]));
    harness.api.set_create_result(Ok(CreateDropletOutcome {
        droplet: created.clone(),
        action_ids: vec![42],
    }));
    harness.api.actions.lock().unwrap().insert(
        42,
        Action {
            id: 42,
            status: ActionStatus::InProgress,
            resource_id: Some(2),
            resource_type: Some("droplet".to_owned()),
            started_at: None,
            completed_at: None,
            action_type: Some("create".to_owned()),
        },
    );

    prepare_ready_create(&mut harness).await;
    let view = harness.service.execute_create().await;

    let result = view.create.last_result.expect("mutation result expected");
    assert_eq!(result.outcome, AuditOutcome::Succeeded);
    assert!(view.create.prepared.is_none());
    assert!(view.create.error.is_none());
    assert_eq!(view.actions.len(), 1);
    assert_eq!(view.actions[0].id, 42);
    assert_eq!(view.droplets.len(), 1);
    assert_eq!(view.droplets[0].summary.name, "web-02");

    let entry = last_audit(&harness);
    assert_eq!(entry.action, AuditAction::CreateDroplet);
    assert_eq!(entry.outcome, AuditOutcome::Succeeded);
    assert_eq!(entry.droplet_id, Some(DropletId(2)));
    assert_eq!(entry.droplet_name.as_deref(), Some("web-02"));
    assert_clean_audit(&harness);
}

#[tokio::test]
async fn execute_create_reconciles_an_ambiguous_post_without_retrying() {
    let mut harness = Harness::new();
    harness.set_token();
    configure_catalogs(&harness);
    let created = summary(2, "web-02", 600);
    harness.api.set_droplets(Ok(vec![created.clone()]));
    harness.api.set_create_result(Err(api_error(
        ApiErrorKind::Upstream { status: 503 },
        "create_droplet",
    )));
    harness
        .api
        .set_reconcile_creation_result(Ok(CreationReconciliation::Created(created)));

    prepare_ready_create(&mut harness).await;
    let view = harness.service.execute_create().await;

    assert_eq!(
        view.create.last_result.unwrap().outcome,
        AuditOutcome::Succeeded
    );
    let entry = last_audit(&harness);
    assert_eq!(entry.outcome, AuditOutcome::Succeeded);
    assert!(
        entry
            .detail
            .as_deref()
            .unwrap_or_default()
            .contains("reconciled after ambiguous POST")
    );
    assert_clean_audit(&harness);
}

#[tokio::test]
async fn forbidden_write_blocks_writes_until_token_change() {
    let mut harness = Harness::new();
    harness.set_token();
    configure_catalogs(&harness);
    harness
        .api
        .set_create_result(Err(api_error(ApiErrorKind::Forbidden, "create_droplet")));

    prepare_ready_create(&mut harness).await;
    let view = harness.service.execute_create().await;
    assert!(!view.writes_enabled);
    assert_eq!(
        view.create.last_result.unwrap().outcome,
        AuditOutcome::Failed
    );
    assert_eq!(
        view.create.error.unwrap().category,
        ErrorCategory::Forbidden
    );

    let blocked = harness.service.prepare_create(draft("web-03")).await;
    assert!(blocked.create.prepared.is_none());
    assert!(blocked.create.error.is_some());
    assert_eq!(
        last_audit(&harness).detail.as_deref(),
        Some("writes disabled")
    );

    let reset = harness
        .service
        .save_token("dop_v1_other_fake_token".to_owned())
        .await;
    assert!(reset.writes_enabled);
    assert_eq!(last_audit(&harness).outcome, AuditOutcome::Rejected);
}

#[tokio::test]
async fn execute_delete_success_audits_and_clears_preview() {
    let mut harness = Harness::new();
    harness.set_token();
    let droplet = summary(1, "web-01", 600);
    harness.api.set_droplets(Ok(vec![droplet.clone()]));
    harness.api.set_delete_result(Ok(()));
    let _ = harness.service.refresh_dashboard().await;

    let prepared = harness.service.prepare_delete(droplet.id).await;
    let preview = prepared.delete.preview.expect("delete preview expected");
    let view = harness
        .service
        .execute_delete(DeleteDropletInput {
            preview,
            typed_name: "web-01".to_owned(),
            acknowledged_irreversible: true,
        })
        .await;

    assert_eq!(
        view.delete.last_result.unwrap().outcome,
        AuditOutcome::Succeeded
    );
    assert!(view.delete.preview.is_none());
    let entry = last_audit(&harness);
    assert_eq!(entry.action, AuditAction::DeleteDroplet);
    assert_eq!(entry.outcome, AuditOutcome::Succeeded);
    assert_eq!(entry.droplet_id, Some(droplet.id));
    assert_clean_audit(&harness);
}

#[tokio::test]
async fn execute_delete_rejects_wrong_name_and_changed_preview() {
    let mut harness = Harness::new();
    harness.set_token();
    let droplet = summary(1, "web-01", 600);
    harness.api.set_droplets(Ok(vec![droplet.clone()]));
    harness.api.set_delete_result(Ok(()));
    let _ = harness.service.refresh_dashboard().await;
    let prepared = harness.service.prepare_delete(droplet.id).await;
    let preview = prepared.delete.preview.expect("delete preview expected");

    let view = harness
        .service
        .execute_delete(DeleteDropletInput {
            preview: preview.clone(),
            typed_name: "web-1".to_owned(),
            acknowledged_irreversible: true,
        })
        .await;
    assert_eq!(
        view.delete.error.unwrap().category,
        ErrorCategory::Validation
    );
    assert!(view.delete.preview.is_some());
    assert_eq!(
        last_audit(&harness).detail.as_deref(),
        Some("validation rejected")
    );

    harness
        .api
        .set_get_droplet_result(Ok(summary(1, "web-01-renamed", 600)));
    let view = harness
        .service
        .execute_delete(DeleteDropletInput {
            preview,
            typed_name: "web-01".to_owned(),
            acknowledged_irreversible: true,
        })
        .await;
    assert_eq!(
        view.delete.last_result.unwrap().outcome,
        AuditOutcome::Rejected
    );
    assert_eq!(view.delete.preview.unwrap().name, "web-01-renamed");
    assert_eq!(
        last_audit(&harness).detail.as_deref(),
        Some("preview changed before delete")
    );
    assert_clean_audit(&harness);
}

#[tokio::test]
async fn execute_delete_reconciles_an_ambiguous_delete() {
    let mut harness = Harness::new();
    harness.set_token();
    let droplet = summary(1, "web-01", 600);
    harness.api.set_droplets(Ok(vec![droplet.clone()]));
    harness
        .api
        .set_delete_result(Err(api_error(ApiErrorKind::Network, "delete_droplet")));
    harness
        .api
        .set_reconcile_deletion_result(Ok(DeletionReconciliation::Deleted));
    let _ = harness.service.refresh_dashboard().await;
    let preview = harness
        .service
        .prepare_delete(droplet.id)
        .await
        .delete
        .preview
        .expect("delete preview expected");

    let view = harness
        .service
        .execute_delete(DeleteDropletInput {
            preview,
            typed_name: "web-01".to_owned(),
            acknowledged_irreversible: true,
        })
        .await;

    assert_eq!(
        view.delete.last_result.unwrap().outcome,
        AuditOutcome::Succeeded
    );
    assert!(view.delete.preview.is_none());
    assert!(
        last_audit(&harness)
            .detail
            .as_deref()
            .unwrap_or_default()
            .contains("reconciled after ambiguous DELETE")
    );
    assert_clean_audit(&harness);
}

#[tokio::test]
async fn cancel_create_and_delete_are_audited() {
    let mut harness = Harness::new();
    harness.set_token();
    configure_catalogs(&harness);
    prepare_ready_create(&mut harness).await;
    let view = harness.service.cancel_create("web-02".to_owned()).await;
    assert!(view.create.prepared.is_none());
    let entry = last_audit(&harness);
    assert_eq!(entry.action, AuditAction::CreateDroplet);
    assert_eq!(entry.outcome, AuditOutcome::Cancelled);
    assert_eq!(entry.droplet_name.as_deref(), Some("web-02"));

    let droplet = summary(1, "web-01", 600);
    harness.api.set_droplets(Ok(vec![droplet.clone()]));
    let _ = harness.service.refresh_dashboard().await;
    let preview = harness
        .service
        .prepare_delete(droplet.id)
        .await
        .delete
        .preview
        .expect("delete preview expected");
    let view = harness.service.cancel_delete(Some(preview)).await;
    assert!(view.delete.preview.is_none());
    let entry = last_audit(&harness);
    assert_eq!(entry.action, AuditAction::DeleteDroplet);
    assert_eq!(entry.outcome, AuditOutcome::Cancelled);
    assert_clean_audit(&harness);
}

#[tokio::test]
async fn invalid_token_like_name_is_not_written_to_audit() {
    let mut harness = Harness::new();
    harness.set_token();
    configure_catalogs(&harness);

    let view = harness
        .service
        .prepare_create(draft("dop_v1_fake_token_for_tests"))
        .await;

    assert!(view.create.prepared.is_none());
    let entry = last_audit(&harness);
    assert_eq!(entry.droplet_name.as_deref(), Some("intento-invalido"));
    assert!(!format!("{entry:?}").contains("dop_v1_"));
    assert_clean_audit(&harness);
}
