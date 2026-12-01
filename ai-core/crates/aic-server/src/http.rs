//! Internal HTTP API (consumed by api-core and operators). Every route except
//! `/health` requires header `x-internal-key: $INTERNAL_API_KEY`.

use std::sync::Arc;

use aic_core::{domain::ReadScope, AicError};
use axum::{
    extract::{DefaultBodyLimit, Path, Query, Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use base64::Engine;
use serde::Deserialize;
use serde_json::json;
use tokio_util::sync::CancellationToken;
use tower_http::trace::TraceLayer;
use tracing::info;

use crate::{ingest::IngestJob, state::AppState};

type S = State<Arc<AppState>>;

pub struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

impl From<AicError> for ApiError {
    fn from(e: AicError) -> Self {
        let code = match &e {
            AicError::InvalidArgument(_) | AicError::UnsupportedFormat(_) | AicError::Parse(_) => StatusCode::BAD_REQUEST,
            AicError::TenantRequired | AicError::PermissionDenied(_) => StatusCode::FORBIDDEN,
            AicError::NotFound(_) => StatusCode::NOT_FOUND,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        ApiError(code, e.to_string())
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
    }
}

type ApiResult<T> = Result<T, ApiError>;

async fn require_internal_key(State(state): S, req: Request, next: Next) -> Response {
    let ok = req
        .headers()
        .get("x-internal-key")
        .and_then(|v| v.to_str().ok())
        .map(|v| v == state.settings.access.internal_api_key)
        .unwrap_or(false);
    if !ok {
        return ApiError(StatusCode::UNAUTHORIZED, "missing or invalid x-internal-key".into()).into_response();
    }
    next.run(req).await
}

fn parse_tenants(s: &Option<String>) -> Vec<String> {
    s.as_deref().unwrap_or("").split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect()
}

async fn health(State(st): S) -> impl IntoResponse {
    let stats = st.store.stats();
    Json(json!({
        "status": "ok",
        "service": st.settings.service_name,
        "llm_model": st.settings.llm.model,
        "embeddings": st.settings.embedding.base_url.is_some(),
        "documents": stats.documents,
        "chunks": stats.chunks,
        "knowledge": st.retriever.remote_url().map(|u| format!("remote {u}")).unwrap_or_else(|| "local".into()),
    }))
}

// ---- knowledge service: queries from a remote ai-core (agent host) against this host's index ----

#[derive(Deserialize)]
struct RetrieveBody {
    query: String,
    #[serde(flatten)]
    scope: ReadScope,
    k: Option<usize>,
}

async fn knowledge_retrieve(State(st): S, Json(b): Json<RetrieveBody>) -> ApiResult<impl IntoResponse> {
    let k = b.k.unwrap_or(st.retriever.default_k()).clamp(1, 50);
    Ok(Json(st.retriever.retrieve(&b.query, &b.scope, k).await?))
}

#[derive(Deserialize)]
struct FindBody {
    name: String,
    #[serde(flatten)]
    scope: ReadScope,
    limit: Option<usize>,
}

async fn knowledge_find(State(st): S, Json(b): Json<FindBody>) -> ApiResult<impl IntoResponse> {
    Ok(Json(st.retriever.find_documents(&b.name, &b.scope, b.limit.unwrap_or(15).clamp(1, 100)).await?))
}

#[derive(Deserialize)]
struct GrepBody {
    pattern: String,
    #[serde(flatten)]
    scope: ReadScope,
    #[serde(default)]
    regex: bool,
    limit: Option<usize>,
}

async fn knowledge_grep(State(st): S, Json(b): Json<GrepBody>) -> ApiResult<impl IntoResponse> {
    Ok(Json(st.retriever.grep(&b.pattern, &b.scope, b.regex, b.limit.unwrap_or(12).clamp(1, 100)).await?))
}

#[derive(Deserialize)]
struct ReadBody {
    media_id: String,
    #[serde(flatten)]
    scope: ReadScope,
    section: Option<String>,
    max_chars: Option<usize>,
}

async fn knowledge_read(State(st): S, Json(b): Json<ReadBody>) -> ApiResult<impl IntoResponse> {
    let max = b.max_chars.unwrap_or(6000).clamp(500, 200_000);
    let (meta, chunks, text) = st.retriever.read_document(&b.media_id, &b.scope, b.section.as_deref(), max).await?;
    Ok(Json(aic_rag::ReadResult { meta, chunks, text }))
}

#[derive(Deserialize)]
struct BrowseBody {
    folder: Option<String>,
    #[serde(flatten)]
    scope: ReadScope,
    file_limit: Option<usize>,
}

async fn knowledge_browse(State(st): S, Json(b): Json<BrowseBody>) -> ApiResult<impl IntoResponse> {
    Ok(Json(st.retriever.browse(&b.scope, b.folder.as_deref(), b.file_limit.unwrap_or(30).clamp(1, 200)).await?))
}

async fn stats(State(st): S) -> impl IntoResponse {
    Json(st.store.stats())
}

#[derive(Deserialize)]
struct IngestBody {
    media_id: Option<String>,
    tenant_id: String,
    file_name: String,
    path: Option<String>,
    content_base64: String,
}

async fn ingest(State(st): S, Json(b): Json<IngestBody>) -> ApiResult<impl IntoResponse> {
    if b.tenant_id.trim().is_empty() {
        return Err(AicError::TenantRequired.into());
    }
    if !aic_ingest::is_supported(&b.file_name) {
        return Err(AicError::UnsupportedFormat(b.file_name).into());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b.content_base64.as_bytes())
        .map_err(|e| ApiError(StatusCode::BAD_REQUEST, format!("content_base64: {e}")))?;
    let media_id = b.media_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let status = st
        .ingest
        .enqueue(IngestJob { media_id, tenant_id: b.tenant_id, file_name: b.file_name, path: b.path, bytes })
        .await?;
    Ok((StatusCode::ACCEPTED, Json(status)))
}

async fn ingest_status(State(st): S, Path(media_id): Path<String>) -> ApiResult<impl IntoResponse> {
    st.ingest.status(&media_id).map(Json).ok_or(ApiError(StatusCode::NOT_FOUND, "unknown media_id".into()))
}

#[derive(Deserialize)]
struct BatchStatus {
    media_ids: Vec<String>,
}

async fn ingest_status_batch(State(st): S, Json(b): Json<BatchStatus>) -> impl IntoResponse {
    let map: serde_json::Map<String, serde_json::Value> = b
        .media_ids
        .iter()
        .filter_map(|id| st.ingest.status(id).map(|s| (id.clone(), serde_json::to_value(s).unwrap_or_default())))
        .collect();
    Json(map)
}

#[derive(Deserialize)]
struct TenantQuery {
    tenants: Option<String>,
    /// Reader SIDs, comma-separated. Absent ⇒ none ⇒ only ACL-less documents (fail-closed).
    principals: Option<String>,
    /// `off` = do not enforce source ACLs (break-glass admin, decided by api-core).
    acl: Option<String>,
    section: Option<String>,
}

fn query_scope(q: &TenantQuery) -> ReadScope {
    let principals = if q.acl.as_deref() == Some("off") { None } else { Some(parse_tenants(&q.principals)) };
    ReadScope { tenants: parse_tenants(&q.tenants), principals }
}

async fn list_documents(State(st): S, Query(q): Query<TenantQuery>) -> ApiResult<impl IntoResponse> {
    Ok(Json(st.store.list_documents(&query_scope(&q))?))
}

async fn delete_document(State(st): S, Path(media_id): Path<String>) -> ApiResult<impl IntoResponse> {
    let store = st.store.clone();
    let id = media_id.clone();
    let existed = tokio::task::spawn_blocking(move || store.delete(&id)).await.map_err(|e| anyhow::anyhow!(e))??;
    st.ingest.remove(&media_id);
    Ok(Json(json!({"deleted": existed})))
}

async fn document_content(
    State(st): S,
    Path(media_id): Path<String>,
    Query(q): Query<TenantQuery>,
) -> ApiResult<impl IntoResponse> {
    let (meta, chunks, text) = st.store.read_document(&media_id, &query_scope(&q), q.section.as_deref(), 200_000)?;
    Ok(Json(json!({"document": meta, "chunk_count": chunks.len(), "text": text})))
}

#[derive(Deserialize)]
struct AskBody {
    question: String,
    #[serde(flatten)]
    scope: ReadScope,
    k: Option<usize>,
}

/// Debug endpoint: fixed RAG pipeline, non-streaming.
async fn ask(State(st): S, Json(b): Json<AskBody>) -> ApiResult<impl IntoResponse> {
    let a = st.pipeline.answer(&b.question, &b.scope, b.k).await?;
    Ok(Json(json!({"answer": a.answer, "cited": a.cited, "retrieved": a.retrieved, "usage": a.usage})))
}

async fn reload(State(st): S) -> ApiResult<impl IntoResponse> {
    let store = st.store.clone();
    tokio::task::spawn_blocking(move || store.reload()).await.map_err(|e| anyhow::anyhow!(e))??;
    Ok(Json(st.store.stats()))
}

pub fn router(state: Arc<AppState>) -> Router {
    let internal = Router::new()
        .route("/v1/stats", get(stats))
        .route("/v1/ingest", post(ingest))
        .route("/v1/ingest/status", post(ingest_status_batch))
        .route("/v1/ingest/{media_id}", get(ingest_status))
        .route("/v1/documents", get(list_documents))
        .route("/v1/documents/{media_id}", delete(delete_document))
        .route("/v1/documents/{media_id}/content", get(document_content))
        .route("/v1/ask", post(ask))
        .route("/v1/admin/reload", post(reload))
        .route("/v1/knowledge/retrieve", post(knowledge_retrieve))
        .route("/v1/knowledge/find", post(knowledge_find))
        .route("/v1/knowledge/grep", post(knowledge_grep))
        .route("/v1/knowledge/read", post(knowledge_read))
        .route("/v1/knowledge/browse", post(knowledge_browse))
        .layer(middleware::from_fn_with_state(state.clone(), require_internal_key));
    Router::new()
        .route("/health", get(health))
        .merge(crate::swagger::routes())
        .merge(internal)
        .layer(DefaultBodyLimit::max(100 * 1024 * 1024))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

pub async fn serve(state: Arc<AppState>, addr: String, shutdown: CancellationToken) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    info!(%addr, "HTTP admin API listening");
    axum::serve(listener, router(state)).with_graceful_shutdown(shutdown.cancelled_owned()).await?;
    Ok(())
}
