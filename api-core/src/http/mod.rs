//! HTTP layer: one module per resource, all under `/api/v1`.

mod access;
mod auth;
mod departments;
mod documents;
mod internal;
mod library_sync; // scaffold, B12.12 — not routed yet
mod swagger;
mod users;

use std::sync::Arc;

use axum::{
    extract::{DefaultBodyLimit, State},
    http::{HeaderValue, Method},
    routing::{delete, get, post},
    Json, Router,
};
use serde_json::json;
use tower_http::{cors::CorsLayer, trace::TraceLayer};

use crate::state::AppState;

async fn health(State(st): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let (users, depts, docs) = st.store.read(|db| (db.users.len(), db.departments.len(), db.documents.len()));
    Json(json!({"status": "ok", "service": "api-core", "users": users, "departments": depts, "documents": docs}))
}

pub fn router(state: Arc<AppState>) -> Router {
    let origins: Vec<HeaderValue> = state.settings.cors_origins.iter().filter_map(|o| o.parse().ok()).collect();
    let cors = CorsLayer::new()
        .allow_origin(origins)
        .allow_methods([Method::GET, Method::POST, Method::PATCH, Method::DELETE])
        .allow_headers([axum::http::header::AUTHORIZATION, axum::http::header::CONTENT_TYPE])
        .allow_credentials(true);
    let max_body = state.settings.max_upload_mb * 1024 * 1024;

    let api = Router::new()
        // auth
        .route("/auth/login", post(auth::login))
        .route("/auth/otp/request", post(auth::otp_request))
        .route("/auth/otp/verify", post(auth::otp_verify))
        .route("/auth/refresh", post(auth::refresh))
        .route("/auth/logout", post(auth::logout))
        // users
        .route("/users/me", get(users::me))
        // departments
        .route("/departments", get(departments::list).post(departments::create))
        .route("/departments/{id}", get(departments::get_one))
        .route("/departments/{id}/members", get(departments::members).post(departments::add_member))
        .route("/departments/{id}/members/{user_id}", delete(departments::remove_member))
        // documents
        .route("/departments/{id}/documents", get(documents::list).post(documents::upload))
        .route("/documents/{id}", delete(documents::remove))
        .route("/documents/{id}/publish", post(documents::publish))
        .route("/documents/{id}/reject", post(documents::reject))
        .route("/documents/{id}/reindex", post(documents::reindex))
        .route("/documents/{id}/content", get(documents::content));

    Router::new()
        .route("/health", get(health))
        .merge(swagger::routes())
        .nest("/api/v1", api)
        .nest("/internal/v1", internal::router(state.clone()))
        .layer(DefaultBodyLimit::max(max_body))
        .layer(cors)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
