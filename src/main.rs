//! api-core — authentication, users, departments, documents and the internal
//! permission API consumed by ai-core (timeline Bước 10).
//!
//! Layering:
//! * `config`  — typed settings from env
//! * `domain`  — entities + business rules (no I/O)
//! * `infra`   — persistence (JSON store), ai-core HTTP client
//! * `auth`    — JWT, password hashing, OTP, LDAP adapter, request extractor
//! * `http`    — axum handlers grouped by resource

mod auth;
mod config;
mod domain;
mod error;
mod http;
mod infra;
mod state;

use std::sync::Arc;

use anyhow::Context;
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
    let settings = config::Settings::from_env().context("load settings")?;
    info!("starting api-core: {}", settings.redacted_summary());

    let state = Arc::new(state::AppState::build(settings.clone()).await?);
    let app = http::router(state);
    let listener = tokio::net::TcpListener::bind(&settings.http_addr).await?;
    info!(addr = %settings.http_addr, "api-core listening");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            info!("shutdown signal received");
        })
        .await?;
    Ok(())
}
