//! Client for a remote knowledge service: another ai-core instance that owns the index
//! (e.g. on the DGX next to the documents) and serves `POST /v1/knowledge/*`.
//! Requests carry the caller's read scope (tenants + principals); the remote side applies the same fail-closed filter.

use std::time::Duration;

use aic_core::{
    domain::{Chunk, DocumentMeta, ReadScope},
    AicError, AicResult,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::json;

use crate::{
    retriever::Hit,
    store::{DocMatch, FolderInfo, GrepMatch},
};

#[derive(Clone)]
pub struct RemoteKnowledge {
    base_url: String,
    api_key: String,
    http: reqwest::Client,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ReadResult {
    pub meta: DocumentMeta,
    pub chunks: Vec<Chunk>,
    pub text: String,
}

impl RemoteKnowledge {
    pub fn new(base_url: &str, api_key: &str, timeout: Duration) -> AicResult<Self> {
        let http = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|e| AicError::Config(format!("knowledge client: {e}")))?;
        Ok(Self { base_url: base_url.trim_end_matches('/').to_string(), api_key: api_key.to_string(), http })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    async fn post<T: DeserializeOwned>(&self, path: &str, body: serde_json::Value) -> AicResult<T> {
        let url = format!("{}/v1/knowledge/{path}", self.base_url);
        let res = self
            .http
            .post(&url)
            .header("x-internal-key", &self.api_key)
            .json(&body)
            .send()
            .await
            .map_err(|e| AicError::Storage(format!("knowledge service unreachable ({url}): {e}")))?;
        let status = res.status();
        if status.is_success() {
            return res.json::<T>().await.map_err(|e| AicError::Storage(format!("knowledge service: bad response: {e}")));
        }
        let msg = res.text().await.unwrap_or_default();
        Err(match status.as_u16() {
            400 => AicError::InvalidArgument(msg),
            401 | 403 => AicError::PermissionDenied(format!("knowledge service: {msg}")),
            404 => AicError::NotFound(msg),
            _ => AicError::Storage(format!("knowledge service {status}: {msg}")),
        })
    }

    pub async fn retrieve(&self, query: &str, scope: &ReadScope, k: usize) -> AicResult<Vec<Hit>> {
        self.post("retrieve", json!({ "query": query, "tenants": scope.tenants, "principals": scope.principals, "k": k })).await
    }

    pub async fn find_documents(&self, name: &str, scope: &ReadScope, limit: usize) -> AicResult<Vec<DocMatch>> {
        self.post("find", json!({ "name": name, "tenants": scope.tenants, "principals": scope.principals, "limit": limit })).await
    }

    pub async fn grep(&self, pattern: &str, scope: &ReadScope, regex: bool, limit: usize) -> AicResult<Vec<(GrepMatch, Chunk)>> {
        self.post("grep", json!({ "pattern": pattern, "tenants": scope.tenants, "principals": scope.principals, "regex": regex, "limit": limit })).await
    }

    pub async fn browse(&self, scope: &ReadScope, folder: Option<&str>, file_limit: usize) -> AicResult<FolderInfo> {
        self.post("browse", json!({ "folder": folder, "file_limit": file_limit, "tenants": scope.tenants, "principals": scope.principals })).await
    }

    pub async fn read_document(
        &self,
        media_id: &str,
        scope: &ReadScope,
        section: Option<&str>,
        max_chars: usize,
    ) -> AicResult<ReadResult> {
        self.post("read", json!({ "media_id": media_id, "tenants": scope.tenants, "principals": scope.principals, "section": section, "max_chars": max_chars })).await
    }
}
