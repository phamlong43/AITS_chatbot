use std::sync::Arc;

use axum::{extract::FromRequestParts, http::request::Parts};

use crate::{
    auth::jwt::{self, TokenKind},
    domain::{SystemRole, User},
    error::ApiError,
    state::AppState,
};

/// The authenticated caller, resolved from `Authorization: Bearer <access JWT>`
/// and re-checked against the user table (deactivated users are rejected).
#[derive(Debug, Clone)]
pub struct AuthUser(pub User);

impl AuthUser {
    pub fn is_admin(&self) -> bool {
        self.0.role == SystemRole::Admin
    }
}

impl FromRequestParts<Arc<AppState>> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &Arc<AppState>) -> Result<Self, Self::Rejection> {
        let token = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .ok_or_else(|| ApiError::Unauthorized("missing bearer token".into()))?;
        let claims = jwt::verify(token, &state.settings.jwt_secret, TokenKind::Access)
            .map_err(|e| ApiError::Unauthorized(e.to_string()))?;
        let user = state
            .store
            .read(|db| db.users.iter().find(|u| u.id == claims.sub).cloned())
            .filter(|u| u.active)
            .ok_or_else(|| ApiError::Unauthorized("user not found or disabled".into()))?;
        Ok(AuthUser(user))
    }
}
