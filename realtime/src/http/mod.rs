mod chat;
mod sessions;
mod swagger;

use std::sync::Arc;

use axum::{
    http::{HeaderValue, Method},
    routing::{get, post},
    Json, Router,
};
use serde_json::json;
use tower_http::{cors::CorsLayer, trace::TraceLayer};

use crate::state::AppState;

pub fn router(state: Arc<AppState>) -> Router {
    let origins: Vec<HeaderValue> = state.settings.cors_origins.iter().filter_map(|o| o.parse().ok()).collect();
    let cors = CorsLayer::new()
        .allow_origin(origins)
        .allow_methods([Method::GET, Method::POST, Method::PATCH, Method::DELETE])
        .allow_headers([axum::http::header::AUTHORIZATION, axum::http::header::CONTENT_TYPE])
        .allow_credentials(true);

    let api = Router::new()
        .route("/chat", post(chat::chat))
        .route("/chat/{session_id}/stop", post(chat::stop))
        .route("/chat-sessions", get(sessions::list).post(sessions::create))
        .route("/chat-sessions/{id}", get(sessions::get_one).patch(sessions::update).delete(sessions::remove))
        .route("/chat-sessions/{id}/messages", get(sessions::messages));

    Router::new()
        .route("/health", get(|| async { Json(json!({"status": "ok", "service": "realtime"})) }))
        .merge(swagger::routes())
        .nest("/api/v1", api)
        .layer(cors)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
