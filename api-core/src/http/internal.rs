//! Service-to-service API for ai-core (timeline B10.6). Protected by
//! `x-internal-key`. ai-core treats any error here as DENY (fail-closed).

use std::sync::Arc;

use axum::{
    extract::{Path, Request, State},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde_json::{json, Value};

use crate::{
    error::{ApiError, ApiResult},
    http::access::{read_principals, readable_tenants},
    state::AppState,
};

async fn require_key(State(st): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    let ok = req.headers().get("x-internal-key").and_then(|v| v.to_str().ok()) == Some(st.settings.internal_api_key.as_str());
    if !ok {
        return ApiError::Unauthorized("invalid internal key".into()).into_response();
    }
    next.run(req).await
}

async fn user_tenants(State(st): State<Arc<AppState>>, Path(user_id): Path<String>) -> ApiResult<Json<Value>> {
    st.store.read(|db| {
        let user = db.users.iter().find(|u| u.id == user_id && u.active).ok_or(ApiError::NotFound)?;
        // principals: AD SIDs for source-ACL filtering; acl_bypass only for app admins (fail-closed default)
        let principals = read_principals(db, &user.id);
        Ok(Json(json!({
            "user_id": user.id,
            "tenants": readable_tenants(db, &user.id, &st.settings.public_tenant),
            "principals": principals.clone().unwrap_or_default(),
            "acl_bypass": principals.is_none(),
        })))
    })
}

pub fn router(state: Arc<AppState>) -> Router<Arc<AppState>> {
    Router::new()
        .route("/users/{user_id}/tenants", get(user_tenants))
        .layer(middleware::from_fn_with_state(state, require_key))
}
