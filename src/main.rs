//! fe-agent — Backend-for-Frontend + static web UI.
//!
//! The browser never sees a JWT: tokens live in HttpOnly cookies set by this
//! BFF, which injects `Authorization` when proxying to api-core / realtime and
//! transparently refreshes an expired access token (single-flight).
//!
//! ```text
//! browser ── /bff/auth/*  ──▶ api-core /api/v1/auth/*   (sets cookies)
//!         ── /bff/api/*   ──▶ api-core /api/v1/*        (+ Bearer)
//!         ── /bff/rt/*    ──▶ realtime /api/v1/*        (+ Bearer, SSE streamed through)
//!         ── /*           ──▶ web/ (SPA)
//! ```

mod bff;
mod config;
mod cookies;

use std::sync::Arc;

use axum::{
    extract::DefaultBodyLimit,
    http::{header, HeaderValue},
    routing::{any, get, post},
    Router,
};
use tower_http::{
    services::{ServeDir, ServeFile},
    set_header::SetResponseHeaderLayer,
    trace::TraceLayer,
};
use tracing::info;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // env: real environment > $AITS_ENV_FILE > nearest .env walking up from cwd (platform root .env)
    if let Ok(p) = std::env::var("AITS_ENV_FILE") { let _ = dotenvy::from_path(p); } else { let _ = dotenvy::dotenv(); }
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .with_target(false)
        .init();
    let settings = config::Settings::from_env();
    info!(api_core = %settings.api_core_url, realtime = %settings.realtime_url, web = %settings.web_dir.display(), "starting fe-agent");
    let state = Arc::new(bff::Bff::new(settings.clone())?);

    let spa = ServeDir::new(&settings.web_dir).fallback(ServeFile::new(settings.web_dir.join("index.html")));
    let app = Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/bff/auth/login", post(bff::login))
        .route("/bff/auth/otp/request", post(bff::otp_request))
        .route("/bff/auth/otp/verify", post(bff::otp_verify))
        .route("/bff/auth/logout", post(bff::logout))
        .route("/bff/session", get(bff::session))
        .route("/bff/api/{*path}", any(bff::proxy_api))
        .route("/bff/rt/{*path}", any(bff::proxy_realtime))
        .layer(DefaultBodyLimit::max(settings.max_body_mb * 1024 * 1024))
        .with_state(state)
        .fallback_service(spa)
        .layer(SetResponseHeaderLayer::overriding(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")))
        .layer(SetResponseHeaderLayer::overriding(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY")))
        .layer(SetResponseHeaderLayer::overriding(header::REFERRER_POLICY, HeaderValue::from_static("same-origin")))
        .layer(TraceLayer::new_for_http());

    let listener = tokio::net::TcpListener::bind(&settings.http_addr).await?;
    info!(addr = %settings.http_addr, "fe-agent listening — open http://localhost:{}", settings.http_addr.rsplit(':').next().unwrap_or("3000"));
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
