//! realtime — owns chat sessions/messages and relays the agent stream:
//!
//! ```text
//! FE ──POST /api/v1/chat (JWT)──▶ realtime ──gRPC InferChat──▶ ai-core
//! FE ◀── SSE (AI SDK UI Message Stream v1) ── realtime ◀── InferChunk stream
//! ```
//! (timeline Bước 11)

mod ai_core;
mod auth;
mod config;
mod error;
mod http;
mod state;
mod store;
mod ui_stream;

pub mod pb {
    tonic::include_proto!("aits.inference.v1");
}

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
    info!("starting realtime: http={} ai_core={}", settings.http_addr, settings.ai_core_grpc_url);
    let state = Arc::new(state::AppState::build(settings.clone())?);
    let listener = tokio::net::TcpListener::bind(&settings.http_addr).await?;
    info!(addr = %settings.http_addr, "realtime listening");
    axum::serve(listener, http::router(state))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
