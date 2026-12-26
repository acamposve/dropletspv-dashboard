mod support;

use dropletspv_domain::{
    ActionStatus, BackupStatus, CreationReconciliation, DeletionReconciliation, DigitalOceanApi,
    DropletId, DropletName, DropletStatus,
};
use rust_decimal::Decimal;
use support::*;
use wiremock::matchers::{header, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn list_droplets_paginates_merges_gpu_and_deduplicates() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v2/droplets"))
        .and(query_param("page", "1"))
        .and(query_param("per_page", "200"))
        .and(query_param_is_missing("type"))
        .and(query_param_is_missing("name"))
        .and(header("authorization", authorization_header()))
        .respond_with(json_response(DROPLETS_PAGE1))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v2/droplets"))
        .and(query_param("page", "2"))
        .and(query_param_is_missing("type"))
        .respond_with(json_response(DROPLETS_PAGE2))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v2/droplets"))
        .and(query_param("page", "1"))
        .and(query_param("type", "gpus"))
        .respond_with(json_response(DROPLETS_GPU))
        .expect(1)
        .mount(&server)
        .await;

    let droplets = client(&server, fast_retry(4))
        .list_droplets()
        .await
        .unwrap();

    assert_eq!(
        droplets
            .iter()
            .map(|droplet| droplet.id)
            .collect::<Vec<_>>(),
        vec![DropletId(1), DropletId(2), DropletId(3), DropletId(4)]
    );

    let first = &droplets[0];
    assert_eq!(first.name, "web-01");
    assert_eq!(first.status, DropletStatus::Active);
    assert_eq!(first.region, "nyc3");
    assert_eq!(first.size_slug, "s-1vcpu-1gb");
    assert_eq!(first.ip_v4, Some("203.0.113.10".parse().unwrap()));
    assert_eq!(first.tags, vec!["web".to_owned(), "env:prod".to_owned()]);
    assert_eq!(first.monthly_cost_usd, Decimal::new(600, 2));
    assert_eq!(first.backup_status, BackupStatus::Unknown);
    assert_eq!(first.last_backup_at, None);

    let second = &droplets[1];
    assert_eq!(second.name, "db-01");
    assert_eq!(second.status, DropletStatus::New);
    assert_eq!(second.monthly_cost_usd, Decimal::new(1200, 2));

    let third = &droplets[2];
    assert_eq!(third.name, "worker-01");
    assert_eq!(third.status, DropletStatus::Off);
    assert_eq!(third.ip_v4, None);

    let fourth = &droplets[3];
    assert_eq!(fourth.name, "gpu-01");
    assert_eq!(fourth.region, "tor1");

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 3);
    assert!(
        requests
            .iter()
            .all(|request| request.url.path() == "/v2/droplets")
    );
    server.verify().await;
}

#[tokio::test]
async fn catalog_endpoints_map_typed_models() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v2/sizes"))
        .and(query_param("page", "1"))
        .and(query_param("per_page", "200"))
        .respond_with(json_response(SIZES))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v2/regions"))
        .and(query_param("page", "1"))
        .and(query_param("per_page", "200"))
        .respond_with(json_response(REGIONS))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v2/images"))
        .and(query_param("type", "distribution"))
        .and(query_param("page", "1"))
        .and(query_param("per_page", "200"))
        .respond_with(json_response(IMAGES))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v2/account/keys"))
        .and(query_param("page", "1"))
        .and(query_param("per_page", "200"))
        .respond_with(json_response(SSH_KEYS))
        .expect(1)
        .mount(&server)
        .await;

    let client = client(&server, fast_retry(4));

    let sizes = client.list_sizes().await.unwrap();
    assert_eq!(sizes.len(), 2);
    assert_eq!(sizes[0].slug, "s-1vcpu-1gb");
    assert_eq!(sizes[0].vcpus, 1);
    assert_eq!(sizes[0].memory_mb, 1024);
    assert_eq!(sizes[0].disk_gb, 25);
    assert_eq!(sizes[0].price_monthly_usd, Decimal::new(600, 2));
    assert_eq!(sizes[0].regions, vec!["nyc3", "sfo3"]);
    assert!(sizes[0].available);

    let regions = client.list_regions().await.unwrap();
    assert_eq!(regions.len(), 2);
    assert_eq!(regions[0].slug, "nyc3");
    assert_eq!(regions[0].name, "New York 3");
    assert_eq!(regions[0].sizes.len(), 2);

    let images = client.list_images().await.unwrap();
    assert_eq!(images.len(), 2);
    assert_eq!(images[0].id, 100);
    assert_eq!(images[0].slug.as_deref(), Some("ubuntu-24-04-x64"));
    assert_eq!(images[0].distribution.as_deref(), Some("Ubuntu"));
    assert!(images[0].available);

    let keys = client.list_ssh_keys().await.unwrap();
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0].id, 10);
    assert_eq!(keys[0].name, "laptop");
    assert_eq!(keys[0].fingerprint, "SHA256:abcDEF0123+/=");

    server.verify().await;
}

#[tokio::test]
async fn backup_snapshot_policy_and_action_endpoints_map_correctly() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v2/droplets/1/backups"))
        .and(query_param("page", "1"))
        .and(query_param("per_page", "200"))
        .respond_with(json_response(BACKUPS))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v2/droplets/1/snapshots"))
        .and(query_param("page", "1"))
        .and(query_param("per_page", "200"))
        .respond_with(json_response(SNAPSHOTS))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v2/droplets/1/backups/policy"))
        .respond_with(json_response(BACKUP_POLICY))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v2/actions/9001"))
        .respond_with(json_response(ACTION))
        .expect(1)
        .mount(&server)
        .await;

    let client = client(&server, fast_retry(4));

    let backups = client.list_backups(DropletId(1)).await.unwrap();
    assert_eq!(backups.len(), 2);
    assert_eq!(backups[0].id, 1000);
    assert_eq!(backups[1].id, 1001);
    assert_eq!(backups[0].created_at, at("2026-01-03T01:00:00Z"));

    let snapshots = client.list_snapshots(DropletId(1)).await.unwrap();
    assert_eq!(snapshots.len(), 2);
    assert_eq!(snapshots[0].id, 2000);
    assert_eq!(snapshots[1].id, 2001);
    assert_eq!(snapshots[0].name, "web-01-snap-1");

    let policy = client.get_backup_policy(DropletId(1)).await.unwrap();
    assert!(policy.backup_enabled);
    assert_eq!(policy.plan.as_deref(), Some("weekly"));
    let window = policy.next_backup_window.expect("backup window");
    assert_eq!(window.start, at("2026-01-04T20:00:00Z"));
    assert_eq!(window.end, at("2026-01-05T00:00:00Z"));

    let action = client.get_action(9001).await.unwrap();
    assert_eq!(action.id, 9001);
    assert_eq!(action.status, ActionStatus::Completed);
    assert_eq!(action.resource_id, Some(1));
    assert_eq!(action.action_type.as_deref(), Some("create"));

    server.verify().await;
}

#[tokio::test]
async fn get_droplet_and_name_search_map_domain_summaries() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v2/droplets/1"))
        .respond_with(json_response(DROPLET))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v2/droplets"))
        .and(query_param("name", "reconcile-me"))
        .and(query_param_is_missing("type"))
        .respond_with(json_response(DROPLETS_BY_NAME))
        .expect(1)
        .mount(&server)
        .await;

    let client = client(&server, fast_retry(4));

    let droplet = client.get_droplet(DropletId(1)).await.unwrap();
    assert_eq!(droplet.id, DropletId(1));
    assert_eq!(droplet.name, "web-01");
    assert_eq!(droplet.monthly_cost_usd, Decimal::new(600, 2));

    let name = DropletName::new("reconcile-me").unwrap();
    let matches = client.find_droplets_by_name(&name).await.unwrap();
    assert_eq!(
        matches.iter().map(|droplet| droplet.id).collect::<Vec<_>>(),
        vec![DropletId(6), DropletId(7)]
    );

    server.verify().await;
}

#[tokio::test]
async fn create_droplet_validates_payload_and_returns_action_ids() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v2/droplets"))
        .and(header("authorization", authorization_header()))
        .respond_with(ResponseTemplate::new(202).set_body_raw(CREATE_DROPLET, "application/json"))
        .expect(1)
        .mount(&server)
        .await;

    let request = create_request();
    let outcome = client(&server, fast_retry(4))
        .create_droplet(&request)
        .await
        .unwrap();

    assert_eq!(outcome.droplet.id, DropletId(5));
    assert_eq!(outcome.droplet.status, DropletStatus::New);
    assert_eq!(outcome.action_ids, vec![9002]);

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(body["name"], "web-01");
    assert_eq!(body["image"], "ubuntu-24-04-x64");
    assert!(body.get("user_data").is_none());

    server.verify().await;
}

#[tokio::test]
async fn invalid_create_request_is_rejected_before_network() {
    let server = MockServer::start().await;
    let mut request = create_request();
    request.ssh_keys.clear();

    let error = client(&server, fast_retry(4))
        .create_droplet(&request)
        .await
        .unwrap_err();

    assert_eq!(error.kind, dropletspv_domain::ApiErrorKind::Validation);
    assert_eq!(error.operation, "create_droplet");
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn delete_droplet_uses_the_id_and_accepts_204() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path("/v2/droplets/1"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    client(&server, fast_retry(4))
        .delete_droplet(&delete_confirmation())
        .await
        .unwrap();

    server.verify().await;
}

#[tokio::test]
async fn invalid_delete_confirmation_is_rejected_before_network() {
    let server = MockServer::start().await;
    let mut confirmation = delete_confirmation();
    confirmation.typed_name = "not-web-01".to_owned();

    let error = client(&server, fast_retry(4))
        .delete_droplet(&confirmation)
        .await
        .unwrap_err();

    assert_eq!(error.kind, dropletspv_domain::ApiErrorKind::Validation);
    assert_eq!(error.operation, "delete_droplet");
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn reconcile_creation_filters_by_created_at() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/droplets"))
        .and(query_param("name", "reconcile-me"))
        .and(query_param("page", "1"))
        .and(query_param("per_page", "200"))
        .respond_with(json_response(DROPLETS_BY_NAME))
        .expect(3)
        .mount(&server)
        .await;

    let client = client(&server, fast_retry(4));
    let name = DropletName::new("reconcile-me").unwrap();

    let created = client
        .reconcile_creation(&name, at("2026-01-02T00:00:00Z"))
        .await
        .unwrap();
    match created {
        CreationReconciliation::Created(droplet) => assert_eq!(droplet.id, DropletId(7)),
        other => panic!("expected one created droplet, got {other:?}"),
    }

    let not_created = client
        .reconcile_creation(&name, at("2026-01-03T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(not_created, CreationReconciliation::NotCreated);

    let ambiguous = client
        .reconcile_creation(&name, at("2026-01-01T00:00:00Z"))
        .await
        .unwrap();
    match ambiguous {
        CreationReconciliation::Ambiguous(droplets) => {
            assert_eq!(droplets.len(), 2);
        }
        other => panic!("expected ambiguous reconciliation, got {other:?}"),
    }

    server.verify().await;
}

#[tokio::test]
async fn reconcile_deletion_distinguishes_absent_and_existing() {
    let absent_server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/droplets/99"))
        .respond_with(ResponseTemplate::new(404).set_body_string(
            r#"{"id":"not_found","message":"The resource you were accessing could not be found."}"#,
        ))
        .expect(1)
        .mount(&absent_server)
        .await;

    let absent = client(&absent_server, fast_retry(4))
        .reconcile_deletion(DropletId(99))
        .await
        .unwrap();
    assert_eq!(absent, DeletionReconciliation::Deleted);
    absent_server.verify().await;

    let present_server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/droplets/1"))
        .respond_with(json_response(DROPLET))
        .expect(1)
        .mount(&present_server)
        .await;

    let present = client(&present_server, fast_retry(4))
        .reconcile_deletion(DropletId(1))
        .await
        .unwrap();
    match present {
        DeletionReconciliation::StillExists(droplet) => assert_eq!(droplet.id, DropletId(1)),
        other => panic!("expected existing droplet, got {other:?}"),
    }
    present_server.verify().await;
}
