use std::sync::Arc;

use axum::{extract::State, Json};
use serde_json::{json, Value};

use crate::{auth::AuthUser, error::ApiResult, http::access::readable_tenants, state::AppState};

/// `/users/me` — profile + department memberships (timeline B10.3).
pub async fn me(State(st): State<Arc<AppState>>, user: AuthUser) -> ApiResult<Json<Value>> {
    let (departments, tenants) = st.store.read(|db| {
        let deps: Vec<Value> = db
            .memberships
            .iter()
            .filter(|m| m.user_id == user.0.id)
            .filter_map(|m| {
                db.departments
                    .iter()
                    .find(|d| d.id == m.department_id)
                    .map(|d| json!({"id": d.id, "name": d.name, "role": m.role}))
            })
            .collect();
        (deps, readable_tenants(db, &user.0.id, &st.settings.public_tenant))
    });
    Ok(Json(json!({"user": user.0, "departments": departments, "readable_tenants": tenants})))
}
