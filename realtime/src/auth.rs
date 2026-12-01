//! Verifies api-core access tokens (HS256, shared `JWT_SECRET`).

use std::sync::Arc;

use axum::{extract::FromRequestParts, http::request::Parts};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use hmac::{Hmac, Mac};
use serde::Deserialize;
use sha2::Sha256;

use crate::{error::ApiError, state::AppState};

/// `email`/`name` are carried for audit logging and future use.
#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
pub struct Claims {
    pub sub: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub name: String,
    pub typ: String,
    pub exp: i64,
}

pub fn verify(token: &str, secret: &str) -> Result<Claims, &'static str> {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 {
        return Err("malformed token");
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).map_err(|_| "bad key")?;
    mac.update(format!("{}.{}", parts[0], parts[1]).as_bytes());
    let sig = URL_SAFE_NO_PAD.decode(parts[2]).map_err(|_| "malformed signature")?;
    mac.verify_slice(&sig).map_err(|_| "bad signature")?;
    let claims: Claims =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).map_err(|_| "malformed payload")?).map_err(|_| "malformed claims")?;
    if claims.exp < chrono::Utc::now().timestamp() {
        return Err("token expired");
    }
    if claims.typ != "access" {
        return Err("not an access token");
    }
    Ok(claims)
}

#[derive(Debug, Clone)]
pub struct AuthUser(pub Claims);

impl FromRequestParts<Arc<AppState>> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &Arc<AppState>) -> Result<Self, Self::Rejection> {
        let token = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .ok_or_else(|| ApiError::Unauthorized("missing bearer token".into()))?;
        verify(token, &state.settings.jwt_secret).map(AuthUser).map_err(|e| ApiError::Unauthorized(e.into()))
    }
}
