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

/// Well-known SIDs every authenticated domain user carries in a Windows token.
pub const EVERYONE_SID: &str = "S-1-1-0";
pub const AUTHENTICATED_USERS_SID: &str = "S-1-5-11";

/// SIDs used to evaluate source-document ACLs (digital library) for `user_id`.
/// * `None`  — ACLs not enforced: app admins (break-glass account included).
/// * `Some`  — directory users: their AD SIDs + Everyone + Authenticated Users;
///   local/OTP users: empty ⇒ they only see documents without a source ACL (fail-closed).
pub fn read_principals(db: &Db, user_id: &str) -> Option<Vec<String>> {
    // unknown user ⇒ no SIDs (never "not enforced")
    let Some(user) = db.users.iter().find(|u| u.id == user_id) else { return Some(Vec::new()) };
    if user.role == SystemRole::Admin {
        return None;
    }
    match db.principals.get(user_id) {
        Some(sids) if !sids.is_empty() => {
            let mut v = sids.clone();
            for s in [EVERYONE_SID, AUTHENTICATED_USERS_SID] {
                if !v.iter().any(|x| x == s) {
                    v.push(s.to_string());
                }
            }
            Some(v)
        }
        _ => Some(Vec::new()),
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{AuthProvider, User};

    fn user(id: &str, role: SystemRole, provider: AuthProvider) -> User {
        User {
            id: id.into(),
            username: Some(id.into()),
            email: format!("{id}@aits.vn"),
            name: id.into(),
            role,
            provider,
            active: true,
            created_at: chrono::Utc::now(),
        }
    }

    #[test]
    fn read_principals_rules() {
        let mut db = Db::default();
        db.users.push(user("admin", SystemRole::Admin, AuthProvider::Local));
        db.users.push(user("alice", SystemRole::User, AuthProvider::Ldap));
        db.users.push(user("otp", SystemRole::User, AuthProvider::Otp));
        db.principals.insert("alice".into(), vec!["S-1-5-21-1-1001".into(), "S-1-5-21-1-513".into()]);

        assert_eq!(read_principals(&db, "admin"), None, "app admin bypasses source ACLs");
        let alice = read_principals(&db, "alice").unwrap();
        assert!(alice.contains(&"S-1-5-21-1-1001".to_string()) && alice.contains(&EVERYONE_SID.to_string()));
        assert!(alice.contains(&AUTHENTICATED_USERS_SID.to_string()));
        assert_eq!(read_principals(&db, "otp"), Some(vec![]), "non-directory users get no SIDs (fail-closed)");
        assert_eq!(read_principals(&db, "ghost"), Some(vec![]), "unknown user must not bypass ACLs");
    }
}
