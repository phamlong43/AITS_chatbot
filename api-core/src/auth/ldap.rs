//! Company directory (LDAP/AD aits.vn) login adapter — timeline B10.2.
//!
//! The trait isolates the protocol so handlers stay unchanged when the real
//! bind is plugged in (e.g. `ldap3` crate: simple bind with `user@aits.vn`).
//! While `LDAP_URL` is unset the adapter reports `Unavailable` ⇒ HTTP 503,
//! which is the specified behaviour when the directory cannot be reached.

use crate::error::{ApiError, ApiResult};

pub struct DirectoryIdentity {
    pub username: String,
    pub email: String,
    pub display_name: String,
}

pub trait DirectoryAuth: Send + Sync {
    fn authenticate(&self, username: &str, password: &str) -> ApiResult<DirectoryIdentity>;
}

/// Placeholder used until the AD bind is wired in.
pub struct UnconfiguredDirectory {
    pub url: Option<String>,
    pub domain: String,
}

impl DirectoryAuth for UnconfiguredDirectory {
    fn authenticate(&self, _username: &str, _password: &str) -> ApiResult<DirectoryIdentity> {
        match &self.url {
            None => Err(ApiError::Unavailable("LDAP chưa được cấu hình (LDAP_URL)".into())),
            Some(url) => Err(ApiError::Unavailable(format!(
                "LDAP bind tới {url} (domain {}) chưa được triển khai trong bản này",
                self.domain
            ))),
        }
    }
}
