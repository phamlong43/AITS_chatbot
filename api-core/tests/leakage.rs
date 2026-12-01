//! Permission-leakage tests against a running api-core (timeline B10.9). Status: scaffold.
//!
//! Run with the stack up:  `cargo test --test leakage -- --ignored`
//! (base URL from `API_CORE_TEST_URL`, default http://127.0.0.1:8082).
//!
//! TODO — full matrix to automate (today checked by hand, see fe-agent/ops/docs/getting-started.md):
//! * user outside department X cannot list / read content of X's documents (404, never 403 with details)
//! * user outside X gets no X passages through chat (realtime → ai-core tenant filter)
//! * member cannot publish / reject / delete others' documents (403)
//! * removed member loses access immediately (no cached tenants)

fn base() -> String {
    std::env::var("API_CORE_TEST_URL").unwrap_or_else(|_| "http://127.0.0.1:8082".into())
}

#[tokio::test]
#[ignore = "needs a running api-core"]
async fn anonymous_requests_are_rejected() {
    let client = reqwest::Client::new();
    for path in ["/api/v1/users/me", "/api/v1/departments", "/api/v1/documents/any/content"] {
        let status = client.get(format!("{}{path}", base())).send().await.expect("api-core reachable").status();
        assert_eq!(status.as_u16(), 401, "{path} must require a bearer token");
    }
}

#[tokio::test]
#[ignore = "needs a running api-core"]
async fn internal_api_requires_the_internal_key() {
    let status = reqwest::get(format!("{}/internal/v1/users/any/tenants", base())).await.expect("api-core reachable").status();
    assert_eq!(status.as_u16(), 401);
}
