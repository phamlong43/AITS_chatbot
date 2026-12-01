//! Smoke tests against a running realtime service. Status: scaffold.
//! Run:  `cargo test --test smoke -- --ignored`  (REALTIME_TEST_URL, default http://127.0.0.1:8083)

fn base() -> String {
    std::env::var("REALTIME_TEST_URL").unwrap_or_else(|_| "http://127.0.0.1:8083".into())
}

#[tokio::test]
#[ignore = "needs a running realtime"]
async fn health_and_auth() {
    let health = reqwest::get(format!("{}/health", base())).await.expect("realtime reachable");
    assert!(health.status().is_success());
    let anon = reqwest::get(format!("{}/api/v1/chat-sessions", base())).await.expect("realtime reachable");
    assert_eq!(anon.status().as_u16(), 401);
}
