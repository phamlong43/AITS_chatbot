//! Google OAuth 2.0 / OpenID Connect login (timeline B10.1). Status: scaffold.
//!
//! Flow to implement: `/auth/google/start` → redirect to Google with state + PKCE →
//! `/auth/google/callback` exchanges the code, verifies the ID token (issuer, audience, `hd` = company
//! domain) → find-or-create the user (provider `google`) → issue our own token pair.
#![allow(dead_code)]

use crate::error::{ApiError, ApiResult};

pub struct GoogleIdentity {
    pub email: String,
    pub name: String,
    /// Hosted domain claim; must equal the company domain.
    pub hosted_domain: Option<String>,
}

pub struct GoogleOAuth {
    pub client_id: Option<String>,
    pub allowed_domain: String,
}

impl GoogleOAuth {
    pub fn authorize_url(&self, _state: &str, _code_challenge: &str) -> ApiResult<String> {
        Err(self.unavailable())
    }

    pub fn exchange(&self, _code: &str, _code_verifier: &str) -> ApiResult<GoogleIdentity> {
        Err(self.unavailable())
    }

    fn unavailable(&self) -> ApiError {
        match &self.client_id {
            None => ApiError::Unavailable("Google OAuth chưa được cấu hình (GOOGLE_CLIENT_ID)".into()),
            Some(_) => ApiError::Unavailable("Google OAuth chưa được triển khai trong bản này".into()),
        }
    }
}
