mod support;

use std::time::Duration;

use dropletspv_api_client::{ClientConfig, DigitalOceanClient};
use dropletspv_domain::{ApiErrorKind, DigitalOceanApi, DropletId};
use support::*;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn json_error(status: u16) -> ResponseTemplate {
    ResponseTemplate::new(status)
        .set_body_string(r#"{"id":"error","message":"A normalized DigitalOcean error response."}"#)
}

#[tokio::test]
async fn unauthorized_is_not_retried_and_never_leaks_the_token() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/sizes"))
        .and(header("authorization", authorization_header()))
        .respond_with(json_error(401).insert_header("x-request-id", "req-401"))
        .expect(1)
        .mount(&server)
        .await;

    let error = client(&server, fast_retry(4))
        .list_sizes()
        .await
        .unwrap_err();

    assert_eq!(error.kind, ApiErrorKind::Unauthorized);
    assert_eq!(error.operation, "list_sizes");
    assert_eq!(error.request_id.as_deref(), Some("req-401"));
    assert!(error.to_string().contains("req-401"));
    assert!(!error.to_string().contains(TOKEN));
    assert!(
        !error
            .to_string()
            .to_ascii_lowercase()
            .contains("authorization")
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    server.verify().await;
}

#[tokio::test]
async fn forbidden_is_not_retried() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/sizes"))
        .respond_with(json_error(403))
        .expect(1)
        .mount(&server)
        .await;

    let error = client(&server, fast_retry(4))
        .list_sizes()
        .await
        .unwrap_err();

    assert_eq!(error.kind, ApiErrorKind::Forbidden);
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    server.verify().await;
}

#[tokio::test]
async fn not_found_reads_the_body_request_id_when_the_header_is_absent() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/droplets/2"))
        .respond_with(ResponseTemplate::new(404).set_body_string(
            r#"{"id":"not_found","message":"missing","request_id":"req-body-404"}"#,
        ))
        .expect(1)
        .mount(&server)
        .await;

    let error = client(&server, fast_retry(4))
        .get_droplet(DropletId(2))
        .await
        .unwrap_err();

    assert_eq!(error.kind, ApiErrorKind::NotFound);
    assert_eq!(error.request_id.as_deref(), Some("req-body-404"));
    server.verify().await;
}

#[tokio::test]
async fn retry_after_is_respected_and_the_read_is_retried() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/sizes"))
        .respond_with(
            json_error(429)
                .insert_header("retry-after", "0")
                .insert_header("x-request-id", "req-429"),
        )
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v2/sizes"))
        .respond_with(json_response(SIZES))
        .expect(1)
        .mount(&server)
        .await;

    let sizes = client(&server, fast_retry(4)).list_sizes().await.unwrap();

    assert_eq!(sizes.len(), 2);
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
    server.verify().await;
}

#[tokio::test]
async fn retry_after_above_the_cap_returns_without_sleeping() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/sizes"))
        .respond_with(json_error(429).insert_header("retry-after", "999"))
        .expect(1)
        .mount(&server)
        .await;

    let error = client(&server, fast_retry(4))
        .list_sizes()
        .await
        .unwrap_err();

    assert_eq!(
        error.kind,
        ApiErrorKind::RateLimited {
            retry_after: Some(Duration::from_secs(999)),
        }
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    server.verify().await;
}

#[tokio::test]
async fn ratelimit_reset_is_used_when_retry_after_is_absent() {
    let server = MockServer::start().await;
    let reset = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 999;
    Mock::given(method("GET"))
        .and(path("/v2/sizes"))
        .respond_with(json_error(429).insert_header("ratelimit-reset", reset.to_string()))
        .expect(1)
        .mount(&server)
        .await;

    let error = client(&server, fast_retry(4))
        .list_sizes()
        .await
        .unwrap_err();

    assert!(matches!(
        error.kind,
        ApiErrorKind::RateLimited {
            retry_after: Some(_)
        }
    ));
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    server.verify().await;
}

#[tokio::test]
async fn server_errors_are_retried_then_succeed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/sizes"))
        .respond_with(json_error(500))
        .up_to_n_times(2)
        .expect(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v2/sizes"))
        .respond_with(json_response(SIZES))
        .expect(1)
        .mount(&server)
        .await;

    let sizes = client(&server, fast_retry(4)).list_sizes().await.unwrap();

    assert_eq!(sizes.len(), 2);
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
    server.verify().await;
}

#[tokio::test]
async fn server_errors_return_upstream_after_four_attempts() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/sizes"))
        .respond_with(json_error(503))
        .expect(4)
        .mount(&server)
        .await;

    let error = client(&server, fast_retry(4))
        .list_sizes()
        .await
        .unwrap_err();

    assert_eq!(error.kind, ApiErrorKind::Upstream { status: 503 });
    assert_eq!(server.received_requests().await.unwrap().len(), 4);
    server.verify().await;
}

#[tokio::test]
async fn timeouts_are_normalized_and_retried_only_for_reads() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v2/sizes"))
        .respond_with(json_response(SIZES).set_delay(Duration::from_millis(150)))
        .expect(1)
        .mount(&server)
        .await;

    let error = client_with_timeout(&server, fast_retry(1), Duration::from_millis(20))
        .list_sizes()
        .await
        .unwrap_err();

    assert_eq!(error.kind, ApiErrorKind::Timeout);
    assert_eq!(error.operation, "list_sizes");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    server.verify().await;
}

#[tokio::test]
async fn writes_are_not_retried_after_server_errors() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v2/droplets"))
        .respond_with(json_error(500))
        .expect(1)
        .mount(&server)
        .await;

    let error = client(&server, fast_retry(4))
        .create_droplet(&create_request())
        .await
        .unwrap_err();

    assert_eq!(error.kind, ApiErrorKind::Upstream { status: 500 });
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    server.verify().await;
}

#[tokio::test]
async fn writes_are_not_retried_after_rate_limits() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v2/droplets"))
        .respond_with(json_error(429).insert_header("retry-after", "0"))
        .expect(1)
        .mount(&server)
        .await;

    let error = client(&server, fast_retry(4))
        .create_droplet(&create_request())
        .await
        .unwrap_err();

    assert_eq!(
        error.kind,
        ApiErrorKind::RateLimited {
            retry_after: Some(Duration::from_secs(0)),
        }
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    server.verify().await;
}

#[tokio::test]
async fn pagination_safety_limit_stops_before_following_more_pages() {
    let server = MockServer::start().await;
    let mut body: serde_json::Value = serde_json::from_str(SIZES).unwrap();
    body["links"] = serde_json::json!({
        "pages": {"next": "https://api.digitalocean.com/v2/sizes?page=2"}
    });
    Mock::given(method("GET"))
        .and(path("/v2/sizes"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .expect(1)
        .mount(&server)
        .await;

    let mut config = test_config(&server, fast_retry(4));
    config.max_pages = 1;
    let client = DigitalOceanClient::with_config(fake_token(), config).unwrap();
    let error = client.list_sizes().await.unwrap_err();

    assert_eq!(error.kind, ApiErrorKind::InvalidResponse);
    assert_eq!(error.operation, "list_sizes");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    server.verify().await;
}

#[test]
fn refuses_insecure_base_urls_unless_explicitly_allowed() {
    let config = ClientConfig {
        base_url: reqwest::Url::parse("http://api.example.test").unwrap(),
        ..ClientConfig::default()
    };

    let error = match DigitalOceanClient::with_config(fake_token(), config) {
        Ok(_) => panic!("an insecure base URL must be rejected"),
        Err(error) => error,
    };

    assert_eq!(error.kind, ApiErrorKind::Validation);
    assert_eq!(error.operation, "client_config");
}
