//! Sidebar APIs: list / create / rename / archive / soft-delete / history (B11.4).

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    Json,
};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    auth::AuthUser,
    error::{ApiError, ApiResult},
    state::AppState,
};

type S = State<Arc<AppState>>;

#[derive(Deserialize)]
pub struct ListQuery {
    page: Option<usize>,
    limit: Option<usize>,
    archived: Option<bool>,
}

pub async fn list(State(st): S, user: AuthUser, Query(q): Query<ListQuery>) -> Json<Value> {
    let all = st.store.list_sessions(&user.0.sub, q.archived.unwrap_or(false));
    let limit = q.limit.unwrap_or(30).clamp(1, 100);
    let page = q.page.unwrap_or(1).max(1);
    let items: Vec<_> = all.iter().skip((page - 1) * limit).take(limit).cloned().collect();
    Json(json!({"items": items, "page": page, "limit": limit, "total": all.len()}))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateBody {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    department_id: Option<String>,
}

pub async fn create(State(st): S, user: AuthUser, Json(b): Json<CreateBody>) -> ApiResult<Json<Value>> {
    let s = st.store.create_session(&user.0.sub, b.title.as_deref().unwrap_or(""), b.department_id, None)?;
    Ok(Json(json!(s)))
}

pub async fn get_one(State(st): S, user: AuthUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    st.store.session(&id, &user.0.sub).map(|s| Json(json!(s))).ok_or(ApiError::NotFound)
}

#[derive(Deserialize)]
pub struct UpdateBody {
    title: Option<String>,
    archived: Option<bool>,
}

pub async fn update(State(st): S, user: AuthUser, Path(id): Path<String>, Json(b): Json<UpdateBody>) -> ApiResult<Json<Value>> {
    let s = st
        .store
        .update_session(&id, &user.0.sub, |s| {
            if let Some(t) = b.title {
                s.title = t.trim().chars().take(120).collect();
            }
            if let Some(a) = b.archived {
                s.archived = a;
            }
        })?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(json!(s)))
}

pub async fn remove(State(st): S, user: AuthUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    st.store.update_session(&id, &user.0.sub, |s| s.deleted_at = Some(Utc::now()))?.ok_or(ApiError::NotFound)?;
    Ok(Json(json!({"deleted": true})))
}

pub async fn messages(State(st): S, user: AuthUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    st.store.session(&id, &user.0.sub).ok_or(ApiError::NotFound)?;
    let msgs: Vec<Value> = st
        .store
        .messages(&id)
        .into_iter()
        .map(|m| json!({"id": m.id, "role": m.role, "parts": m.parts, "metadata": m.metadata, "createdAt": m.created_at}))
        .collect();
    Ok(Json(json!({"items": msgs})))
}
