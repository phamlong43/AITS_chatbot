//! ai-core service entrypoint.
//!
//! * gRPC  `InferenceService` (InferChat streaming, GenerateTitle, CancelInfer) — for realtime
//! * HTTP  admin / ingest / debug API — for api-core and operators
//! * background ingest worker

mod access;
mod grpc;
mod http;
mod ingest;
mod state;
mod swagger;

pub mod pb {
    tonic::include_proto!("aits.inference.v1");
}

use std::sync::Arc;

use aic_core::Settings;
use anyhow::Context;
use tokio_util::sync::CancellationToken;
use tracing::info;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let settings = Settings::load().context("load settings")?;
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,aic=debug")))
        .with_target(false)
        .init();
    info!("starting ai-core: {}", settings.redacted_summary());

    // warm-up: build state, load index, start worker
    let state = Arc::new(state::AppState::build(settings.clone()).await?);
    let shutdown = CancellationToken::new();
    let worker = tokio::spawn(ingest::run_worker(state.clone(), shutdown.clone()));

    let grpc_addr = settings.grpc_addr.parse().context("GRPC_ADDR")?;
    let grpc_srv = grpc::serve(state.clone(), grpc_addr, shutdown.clone());
    let http_srv = http::serve(state.clone(), settings.http_addr.clone(), shutdown.clone());

    let sd = shutdown.clone();
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        info!("shutdown signal received — cooling down");
        sd.cancel();
    });

    let (g, h) = tokio::join!(grpc_srv, http_srv);
    g?;
    h?;
    // cool-down: stop in-flight turns, let worker finish current job
    state.cancel_all();
    let _ = tokio::time::timeout(std::time::Duration::from_secs(10), worker).await;
    info!("ai-core stopped");
    Ok(())
}
