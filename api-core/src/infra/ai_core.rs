//! HTTP client for ai-core's internal API (ingest, status, delete, content).

use std::time::Duration;

use base64::Engine;
use serde_json::{json, Value};

use crate::error::{ApiError, ApiResult};

#[derive(Clone)]
pub struct AiCoreClient {
    http: reqwest::Client,
    base: String,
    key: String,
}

impl AiCoreClient {
    pub fn new(base: String, key: String) -> anyhow::Result<Self> {
        Ok(Self { http: reqwest::Client::builder().timeout(Duration::from_secs(60)).build()?, base, key })
    }

    async fn send(&self, req: reqwest::RequestBuilder) -> ApiResult<Value> {
        let resp = req
            .header("x-internal-key", &self.key)
            .send()
            .await
            .map_err(|e| ApiError::Upstream(format!("ai-core unreachable: {e}")))?;
        let status = resp.status();
        let body: Value = resp.json().await.unwrap_or(Value::Null);
        if status.as_u16() == 404 || status.as_u16() == 403 {
            return Err(ApiError::NotFound);
        }
        if !status.is_success() {
            return Err(ApiError::Upstream(format!("ai-core {status}: {}", body["error"].as_str().unwrap_or(""))));
        }
        Ok(body)
    }

    pub async fn ingest(&self, media_id: &str, tenant_id: &str, file_name: &str, bytes: &[u8]) -> ApiResult<Value> {
        let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
        self.send(self.http.post(format!("{}/v1/ingest", self.base)).json(&json!({
            "media_id": media_id, "tenant_id": tenant_id, "file_name": file_name, "content_base64": b64,
        })))
        .await
    }

    pub async fn statuses(&self, media_ids: &[String]) -> ApiResult<Value> {
        if media_ids.is_empty() {
            return Ok(json!({}));
        }
        self.send(self.http.post(format!("{}/v1/ingest/status", self.base)).json(&json!({"media_ids": media_ids}))).await
    }

    pub async fn delete(&self, media_id: &str) -> ApiResult<Value> {
        self.send(self.http.delete(format!("{}/v1/documents/{media_id}", self.base))).await
    }

    /// `principals = None` ⇒ source ACLs not enforced (admins); `Some(sids)` ⇒ filter by them.
    fn scope_query(tenants: &[String], principals: Option<&[String]>) -> Vec<(&'static str, String)> {
        let mut q = vec![("tenants", tenants.join(","))];
        match principals {
            None => q.push(("acl", "off".to_string())),
            Some(p) => q.push(("principals", p.join(","))),
        }
        q
    }

    pub async fn list_documents(&self, tenants: &[String], principals: Option<&[String]>) -> ApiResult<Value> {
        self.send(self.http.get(format!("{}/v1/documents", self.base)).query(&Self::scope_query(tenants, principals))).await
    }

    pub async fn content(&self, media_id: &str, tenants: &[String], principals: Option<&[String]>) -> ApiResult<Value> {
        self.send(
            self.http
                .get(format!("{}/v1/documents/{media_id}/content", self.base))
                .query(&Self::scope_query(tenants, principals)),
        )
        .await
    }
}
