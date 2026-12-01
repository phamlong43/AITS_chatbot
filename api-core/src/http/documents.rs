//! Department documents: upload → approval → publish ⇒ ai-core ingest
//! (timeline B10.5), plus the permission-checked content endpoint used by
//! the citation panel (B3.20).

use std::sync::Arc;

use axum::{
    extract::{Multipart, Path, State},
    Json,
};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use tracing::warn;

use crate::{
    auth::AuthUser,
    domain::{Document, DocumentStatus, MemberRole},
    error::{ApiError, ApiResult},
    http::access::{read_principals, readable_tenants, require_member, require_owner},
    state::AppState,
};

type S = State<Arc<AppState>>;

const ALLOWED_EXT: &[&str] = &["pdf", "docx", "xlsx", "pptx", "csv", "html", "htm", "md", "markdown", "txt", "json"];

fn file_path(st: &AppState, id: &str) -> std::path::PathBuf {
    st.settings.data_dir.join("files").join(id)
}

pub async fn list(State(st): S, user: AuthUser, Path(dept): Path<String>) -> ApiResult<Json<Value>> {
    let docs: Vec<Document> = st.store.read(|db| {
        require_member(db, &dept, &user)?;
        Ok::<_, ApiError>(db.documents.iter().filter(|d| d.department_id == dept).cloned().collect())
    })?;
    // index status comes from ai-core; degrade gracefully if it is down
    let ids: Vec<String> = docs.iter().filter(|d| d.status == DocumentStatus::Published).map(|d| d.id.clone()).collect();
    let statuses = st.ai_core.statuses(&ids).await.unwrap_or_else(|e| {
        warn!(error = %e, "ai-core status unavailable");
        json!({})
    });
    let mut items: Vec<Value> = docs
        .iter()
        .map(|d| {
            let s = &statuses[&d.id];
            json!({
                "id": d.id, "file_name": d.file_name, "size_bytes": d.size_bytes, "uploaded_by": d.uploaded_by,
                "status": d.status, "reject_reason": d.reject_reason, "created_at": d.created_at,
                "index_state": s["state"].as_str().unwrap_or(if d.status == DocumentStatus::Published { "UNKNOWN" } else { "NOT_INDEXED" }),
                "index_error": s["error"], "chunk_count": s["chunk_count"],
            })
        })
        .collect();
    // documents ingested out-of-band (CLI / digital-library sync) into this tenant, filtered by the
    // viewer's source-ACL principals (digital library NTFS permissions)
    let principals = st.store.read(|db| read_principals(db, &user.0.id));
    if let Ok(Value::Array(indexed)) = st.ai_core.list_documents(&[dept.clone()], principals.as_deref()).await {
        for d in indexed {
            let mid = d["media_id"].as_str().unwrap_or_default();
            if !docs.iter().any(|x| x.id == mid) {
                items.push(json!({
                    "id": mid, "file_name": d["file_name"], "size_bytes": d["size_bytes"], "uploaded_by": "sync",
                    "status": "PUBLISHED", "created_at": d["indexed_at"], "index_state": "DONE",
                    "chunk_count": d["chunk_count"], "path": d["path"], "external": true,
                }));
            }
        }
    }
    Ok(Json(json!({"items": items})))
}

pub async fn upload(State(st): S, user: AuthUser, Path(dept): Path<String>, mut mp: Multipart) -> ApiResult<Json<Value>> {
    let role = st.store.read(|db| require_member(db, &dept, &user))?;
    let mut created = Vec::new();
    while let Some(field) = mp.next_field().await.map_err(|e| ApiError::BadRequest(e.to_string()))? {
        let Some(name) = field.file_name().map(|s| s.to_string()) else { continue };
        let name = name.rsplit(['/', '\\']).next().unwrap_or(&name).to_string();
        let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
        if !ALLOWED_EXT.contains(&ext.as_str()) {
            return Err(ApiError::BadRequest(format!("định dạng .{ext} chưa được hỗ trợ")));
        }
        let bytes = field.bytes().await.map_err(|e| ApiError::BadRequest(e.to_string()))?;
        if bytes.is_empty() {
            return Err(ApiError::BadRequest(format!("{name}: file rỗng")));
        }
        let id = uuid::Uuid::new_v4().to_string();
        tokio::fs::write(file_path(&st, &id), &bytes).await.map_err(|e| anyhow::anyhow!(e))?;
        // owners publish directly; members go through approval
        let status = if role == MemberRole::Owner { DocumentStatus::Published } else { DocumentStatus::PendingApproval };
        let doc = Document {
            id: id.clone(),
            department_id: dept.clone(),
            file_name: name.clone(),
            size_bytes: bytes.len() as u64,
            uploaded_by: user.0.id.clone(),
            status,
            reject_reason: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        };
        st.store.write(|db| db.documents.push(doc.clone()))?;
        if status == DocumentStatus::Published {
            st.ai_core.ingest(&id, &dept, &name, &bytes).await?;
        }
        created.push(doc);
    }
    if created.is_empty() {
        return Err(ApiError::BadRequest("không có file nào trong request (field 'file')".into()));
    }
    Ok(Json(json!({"items": created})))
}

fn load_doc(st: &AppState, id: &str, user: &AuthUser) -> ApiResult<(Document, MemberRole)> {
    st.store.read(|db| {
        let d = db.documents.iter().find(|d| d.id == id).cloned().ok_or(ApiError::NotFound)?;
        let role = require_member(db, &d.department_id, user)?;
        Ok((d, role))
    })
}

pub async fn publish(State(st): S, user: AuthUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let (doc, _) = load_doc(&st, &id, &user)?;
    st.store.read(|db| require_owner(db, &doc.department_id, &user))?;
    let bytes = tokio::fs::read(file_path(&st, &id)).await.map_err(|e| anyhow::anyhow!(e))?;
    st.ai_core.ingest(&id, &doc.department_id, &doc.file_name, &bytes).await?;
    st.store.write(|db| {
        if let Some(d) = db.documents.iter_mut().find(|d| d.id == id) {
            d.status = DocumentStatus::Published;
            d.reject_reason = None;
            d.updated_at = Utc::now();
        }
    })?;
    Ok(Json(json!({"id": id, "status": "PUBLISHED"})))
}

#[derive(Deserialize)]
pub struct RejectBody {
    reason: String,
}

pub async fn reject(State(st): S, user: AuthUser, Path(id): Path<String>, Json(b): Json<RejectBody>) -> ApiResult<Json<Value>> {
    let (doc, _) = load_doc(&st, &id, &user)?;
    st.store.read(|db| require_owner(db, &doc.department_id, &user))?;
    st.store.write(|db| {
        if let Some(d) = db.documents.iter_mut().find(|d| d.id == id) {
            d.status = DocumentStatus::Rejected;
            d.reject_reason = Some(b.reason.clone());
            d.updated_at = Utc::now();
        }
    })?;
    Ok(Json(json!({"id": id, "status": "REJECTED"})))
}

pub async fn reindex(State(st): S, user: AuthUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let (doc, _) = load_doc(&st, &id, &user)?;
    st.store.read(|db| require_owner(db, &doc.department_id, &user))?;
    if doc.status != DocumentStatus::Published {
        return Err(ApiError::BadRequest("chỉ tài liệu đã publish mới được index".into()));
    }
    let bytes = tokio::fs::read(file_path(&st, &id)).await.map_err(|e| anyhow::anyhow!(e))?;
    let status = st.ai_core.ingest(&id, &doc.department_id, &doc.file_name, &bytes).await?;
    Ok(Json(status))
}

pub async fn remove(State(st): S, user: AuthUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let (doc, role) = load_doc(&st, &id, &user)?;
    if role != MemberRole::Owner && doc.uploaded_by != user.0.id {
        return Err(ApiError::Forbidden("chỉ owner hoặc người tải lên được xoá".into()));
    }
    if doc.status == DocumentStatus::Published {
        // ignore "not found" in the index (never indexed / already gone)
        match st.ai_core.delete(&id).await {
            Ok(_) | Err(ApiError::NotFound) => {}
            Err(e) => return Err(e),
        }
    }
    st.store.write(|db| db.documents.retain(|d| d.id != id))?;
    let _ = tokio::fs::remove_file(file_path(&st, &id)).await;
    Ok(Json(json!({"deleted": true})))
}

/// Full text of an indexed document for the citation panel. ai-core enforces
/// the tenant filter with the caller's readable tenants ⇒ no access ⇒ 404.
pub async fn content(State(st): S, user: AuthUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let (tenants, principals) =
        st.store.read(|db| (readable_tenants(db, &user.0.id, &st.settings.public_tenant), read_principals(db, &user.0.id)));
    Ok(Json(st.ai_core.content(&id, &tenants, principals.as_deref()).await?))
}
