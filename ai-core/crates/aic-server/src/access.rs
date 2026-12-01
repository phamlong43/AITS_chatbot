//! Resolves which tenants (departments) a user may read — FAIL-CLOSED
//! (timeline principle #2, B10.6/B10.8): any error or timeout ⇒ deny.

use std::time::Duration;

use aic_core::{config::AccessSettings, domain::ReadScope, AicError, AicResult};
use serde::Deserialize;
use tracing::warn;

#[derive(Clone)]
pub struct AccessResolver {
    http: reqwest::Client,
    cfg: AccessSettings,
}

#[derive(Deserialize)]
struct TenantsResponse {
    tenants: Vec<String>,
    /// Reader's Windows SIDs (user + groups) for source ACLs. Missing ⇒ empty ⇒ only ACL-less documents.
    #[serde(default)]
    principals: Vec<String>,
    /// Break-glass admin: source ACLs not enforced. Missing ⇒ false (fail-closed).
    #[serde(default)]
    acl_bypass: bool,
}

impl AccessResolver {
    pub fn new(cfg: AccessSettings) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder().timeout(Duration::from_millis(cfg.timeout_ms)).build()?;
        Ok(Self { http, cfg })
    }

    /// Tenants to search for this turn. If `department_id` is given the chat is
    /// scoped to that department (+ the company-wide public tenant).
    /// Source ACLs are enforced unless api-core says `acl_bypass` (break-glass admin) or in dev mode
    /// without api-core.
    pub async fn scope_for(&self, user_id: &str, department_id: &str) -> AicResult<ReadScope> {
        if user_id.trim().is_empty() {
            return Err(AicError::PermissionDenied("missing user_id".into()));
        }
        let (allowed, principals): (Vec<String>, Option<Vec<String>>) = match &self.cfg.api_core_url {
            None => {
                // dev mode: trust the requested department + public tenant
                let mut v = vec![self.cfg.public_tenant.clone()];
                if !department_id.is_empty() {
                    v.push(department_id.to_string());
                }
                (v, None)
            }
            Some(base) => {
                let url = format!("{base}/internal/v1/users/{user_id}/tenants");
                let resp = self
                    .http
                    .get(&url)
                    .header("x-internal-key", &self.cfg.internal_api_key)
                    .send()
                    .await
                    .map_err(|e| {
                        warn!(error = %e, "access check unreachable — deny");
                        AicError::PermissionDenied("access check unavailable".into())
                    })?;
                if !resp.status().is_success() {
                    warn!(status = %resp.status(), "access check rejected — deny");
                    return Err(AicError::PermissionDenied(format!("access check status {}", resp.status())));
                }
                let r = resp
                    .json::<TenantsResponse>()
                    .await
                    .map_err(|_| AicError::PermissionDenied("access check malformed".into()))?;
                (r.tenants, if r.acl_bypass { None } else { Some(r.principals) })
            }
        };
        let scoped: Vec<String> = if department_id.is_empty() {
            allowed
        } else {
            allowed.into_iter().filter(|t| t == department_id || *t == self.cfg.public_tenant).collect()
        };
        if scoped.is_empty() {
            return Err(AicError::PermissionDenied("no readable tenants".into()));
        }
        Ok(ReadScope { tenants: scoped, principals })
    }
}
