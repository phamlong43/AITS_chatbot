//! Departments + members (timeline B10.4).

use std::sync::Arc;

use axum::{
    extract::{Path, State},
    Json,
};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    auth::AuthUser,
    domain::{is_valid_email, normalize_email, slugify, AuthProvider, Department, MemberRole, Membership, SystemRole, User},
    error::{ApiError, ApiResult},
    http::access::{require_member, require_owner},
    state::AppState,
};

type S = State<Arc<AppState>>;

pub async fn list(State(st): S, user: AuthUser) -> ApiResult<Json<Value>> {
    let items = st.store.read(|db| {
        db.departments
            .iter()
            .filter_map(|d| {
                let role = if user.is_admin() {
                    Some(MemberRole::Owner)
                } else {
                    db.memberships.iter().find(|m| m.department_id == d.id && m.user_id == user.0.id).map(|m| m.role)
                }?;
                Some(json!({
                    "id": d.id, "name": d.name, "description": d.description, "my_role": role,
                    "member_count": db.memberships.iter().filter(|m| m.department_id == d.id).count(),
                    "document_count": db.documents.iter().filter(|x| x.department_id == d.id).count(),
                    "pending_count": db.documents.iter().filter(|x| x.department_id == d.id && x.status == crate::domain::DocumentStatus::PendingApproval).count(),
                }))
            })
            .collect::<Vec<_>>()
    });
    Ok(Json(json!({"items": items})))
}

#[derive(Deserialize)]
pub struct CreateBody {
    name: String,
    #[serde(default)]
    description: String,
}

pub async fn create(State(st): S, user: AuthUser, Json(b): Json<CreateBody>) -> ApiResult<Json<Department>> {
    let name = b.name.trim().to_string();
    if name.len() < 2 {
        return Err(ApiError::BadRequest("tên phòng ban quá ngắn".into()));
    }
    let base = slugify(&name);
    let base = if base.is_empty() { "phong-ban".to_string() } else { base };
    let dept = st.store.write(|db| {
        let mut id = base.clone();
        let mut n = 2;
        while db.departments.iter().any(|d| d.id == id) {
            id = format!("{base}-{n}");
            n += 1;
        }
        let d = Department { id, name, description: b.description, created_by: user.0.id.clone(), created_at: Utc::now() };
        db.departments.push(d.clone());
        db.memberships.push(Membership { department_id: d.id.clone(), user_id: user.0.id.clone(), role: MemberRole::Owner, joined_at: Utc::now() });
        d
    })?;
    Ok(Json(dept))
}

pub async fn get_one(State(st): S, user: AuthUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    st.store.read(|db| {
        let role = require_member(db, &id, &user)?;
        let d = db.departments.iter().find(|d| d.id == id).ok_or(ApiError::NotFound)?;
        Ok(Json(json!({"department": d, "my_role": role})))
    })
}

pub async fn members(State(st): S, user: AuthUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    st.store.read(|db| {
        require_member(db, &id, &user)?;
        let items: Vec<Value> = db
            .memberships
            .iter()
            .filter(|m| m.department_id == id)
            .filter_map(|m| {
                db.users.iter().find(|u| u.id == m.user_id).map(|u| {
                    json!({"user_id": u.id, "name": u.name, "email": u.email, "role": m.role, "joined_at": m.joined_at})
                })
            })
            .collect();
        Ok(Json(json!({"items": items})))
    })
}

#[derive(Deserialize)]
pub struct AddMemberBody {
    email: String,
    #[serde(default)]
    role: Option<MemberRole>,
}

/// Invite by email. Unknown emails get a placeholder account that activates on
/// first OTP login.
pub async fn add_member(State(st): S, user: AuthUser, Path(id): Path<String>, Json(b): Json<AddMemberBody>) -> ApiResult<Json<Value>> {
    let email = normalize_email(&b.email);
    if !is_valid_email(&email) {
        return Err(ApiError::BadRequest("email không hợp lệ".into()));
    }
    st.store.read(|db| require_owner(db, &id, &user))?;
    let role = b.role.unwrap_or(MemberRole::Member);
    let public = st.settings.public_tenant.clone();
    let res = st.store.write(|db| {
        let uid = match db.users.iter().find(|u| u.email == email) {
            Some(u) => u.id.clone(),
            None => {
                let u = User {
                    id: uuid::Uuid::new_v4().to_string(),
                    username: None,
                    email: email.clone(),
                    name: email.split('@').next().unwrap_or(&email).to_string(),
                    role: SystemRole::User,
                    provider: AuthProvider::Otp,
                    active: true,
                    created_at: Utc::now(),
                };
                db.memberships.push(Membership { department_id: public.clone(), user_id: u.id.clone(), role: MemberRole::Member, joined_at: Utc::now() });
                let id = u.id.clone();
                db.users.push(u);
                id
            }
        };
        if let Some(m) = db.memberships.iter_mut().find(|m| m.department_id == id && m.user_id == uid) {
            m.role = role;
        } else {
            db.memberships.push(Membership { department_id: id.clone(), user_id: uid.clone(), role, joined_at: Utc::now() });
        }
        json!({"user_id": uid, "email": email, "role": role})
    })?;
    Ok(Json(res))
}

pub async fn remove_member(State(st): S, user: AuthUser, Path((id, uid)): Path<(String, String)>) -> ApiResult<Json<Value>> {
    if id == st.settings.public_tenant {
        return Err(ApiError::BadRequest("không thể rời phòng ban toàn công ty".into()));
    }
    st.store.read(|db| require_owner(db, &id, &user))?;
    let removed = st.store.write(|db| {
        let owners = db.memberships.iter().filter(|m| m.department_id == id && m.role == MemberRole::Owner).count();
        let target_is_owner = db.memberships.iter().any(|m| m.department_id == id && m.user_id == uid && m.role == MemberRole::Owner);
        if target_is_owner && owners <= 1 {
            return Err(ApiError::BadRequest("phòng ban phải còn ít nhất 1 owner".into()));
        }
        let before = db.memberships.len();
        db.memberships.retain(|m| !(m.department_id == id && m.user_id == uid));
        Ok(before != db.memberships.len())
    })??;
    Ok(Json(json!({"removed": removed})))
}
