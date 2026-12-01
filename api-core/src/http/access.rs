//! Authorisation helpers shared by handlers.

use crate::{
    auth::AuthUser,
    domain::{MemberRole, SystemRole},
    error::{ApiError, ApiResult},
    infra::store::Db,
};

/// Role of `user_id` in `dept`, if a member.
pub fn member_role(db: &Db, dept: &str, user_id: &str) -> Option<MemberRole> {
    db.memberships.iter().find(|m| m.department_id == dept && m.user_id == user_id).map(|m| m.role)
}

/// Departments (= tenants) a user can read. Admins read everything.
pub fn readable_tenants(db: &Db, user_id: &str, public_tenant: &str) -> Vec<String> {
    let is_admin = db.users.iter().any(|u| u.id == user_id && u.role == SystemRole::Admin);
    let mut v: Vec<String> = if is_admin {
        db.departments.iter().map(|d| d.id.clone()).collect()
    } else {
        db.memberships.iter().filter(|m| m.user_id == user_id).map(|m| m.department_id.clone()).collect()
    };
    if !v.iter().any(|t| t == public_tenant) {
        v.push(public_tenant.to_string());
    }
    v.sort();
    v.dedup();
    v
}

/// Must be a member (or admin). Non-members get 404 — no existence leak.
pub fn require_member(db: &Db, dept: &str, user: &AuthUser) -> ApiResult<MemberRole> {
    if !db.departments.iter().any(|d| d.id == dept) {
        return Err(ApiError::NotFound);
    }
    if user.is_admin() {
        return Ok(MemberRole::Owner);
    }
    member_role(db, dept, &user.0.id).ok_or(ApiError::NotFound)
}

pub fn require_owner(db: &Db, dept: &str, user: &AuthUser) -> ApiResult<()> {
    match require_member(db, dept, user)? {
        MemberRole::Owner => Ok(()),
        MemberRole::Member => Err(ApiError::Forbidden("requires department owner".into())),
    }
}
