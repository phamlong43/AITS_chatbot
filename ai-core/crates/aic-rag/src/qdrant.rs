//! Qdrant vector index (REST) — dense vectors for the knowledge store (timeline B1.2 / B8.1).
//!
//! Collection layout (created by [`QdrantIndex::ensure_collection`] or `ops/db/embed_qdrant.py`):
//! * vectors: 1024-d float32, cosine, **stored on disk**; int8 scalar quantisation kept in RAM;
//!   search re-scores candidates with the original float32 vectors (`rescore`, `oversampling`) ⇒ max accuracy.
//! * HNSW m = 32, ef_construct = 256; query `hnsw_ef` (default 512).
//! * payload: `chunk_id`, `media_id`, `tenant_id`, `acl_mode` (`open` | `acl`), `allow`, `deny` (Windows SIDs);
//!   keyword indexes on all of them ⇒ tenant + ACL filtering happens inside the vector search.
//! Point id = UUID from the first 16 bytes of sha256(chunk_id) (same in `embed_qdrant.py`).

use std::time::Duration;

use aic_core::{
    domain::{DocAcl, ReadScope},
    AicError, AicResult,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone)]
pub struct QdrantSettings {
    pub url: String,
    pub api_key: Option<String>,
    pub collection: String,
    pub hnsw_ef: usize,
    pub oversampling: f32,
    pub timeout_secs: u64,
}

impl QdrantSettings {
    /// From `QDRANT_*` settings; `None` when `QDRANT_URL` is not set.
    pub fn from_rag(r: &aic_core::config::RagSettings) -> Option<Self> {
        Some(Self {
            url: r.qdrant_url.clone()?,
            api_key: r.qdrant_api_key.clone(),
            collection: r.qdrant_collection.clone(),
            hnsw_ef: r.qdrant_hnsw_ef.max(16),
            oversampling: r.qdrant_oversampling.max(1.0),
            timeout_secs: 30,
        })
    }
}

#[derive(Clone)]
pub struct QdrantIndex {
    cfg: QdrantSettings,
    http: reqwest::Client,
}

/// A vector to store, with the payload used for filtering.
#[derive(Debug, Clone)]
pub struct VectorPoint {
    pub chunk_id: String,
    pub media_id: String,
    pub tenant_id: String,
    pub vector: Vec<f32>,
    pub acl: Option<DocAcl>,
}

pub fn point_id(chunk_id: &str) -> String {
    let d = Sha256::digest(chunk_id.as_bytes());
    let h = hex::encode(&d[..16]);
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

fn acl_payload(acl: Option<&DocAcl>) -> Value {
    match acl {
        None => json!({"acl_mode": "open", "allow": [], "deny": []}),
        Some(a) => json!({"acl_mode": "acl", "allow": a.allow, "deny": a.deny}),
    }
}

/// Qdrant filter for a read scope: tenant ∈ tenants, and (ACL enforced) open-or-allowed and not denied.
pub fn scope_filter(scope: &ReadScope) -> Value {
    let tenants: Vec<&str> = scope.tenants.iter().map(|t| t.trim()).filter(|t| !t.is_empty()).collect();
    let mut must = vec![json!({"key": "tenant_id", "match": {"any": tenants}})];
    let mut must_not = vec![];
    if let Some(p) = &scope.principals {
        let mut should = vec![json!({"key": "acl_mode", "match": {"value": "open"}})];
        if !p.is_empty() {
            should.push(json!({"key": "allow", "match": {"any": p}}));
            must_not.push(json!({"key": "deny", "match": {"any": p}}));
        }
        must.push(json!({"should": should}));
    }
    let mut f = json!({"must": must});
    if !must_not.is_empty() {
        f["must_not"] = json!(must_not);
    }
    f
}

impl QdrantIndex {
    pub fn new(cfg: QdrantSettings) -> AicResult<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(cfg.timeout_secs.max(1)))
            .build()
            .map_err(|e| AicError::Config(format!("qdrant client: {e}")))?;
        Ok(Self { cfg, http })
    }

    pub fn collection(&self) -> &str {
        &self.cfg.collection
    }

    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> AicResult<Value> {
        let url = format!("{}/collections/{}{}", self.cfg.url.trim_end_matches('/'), self.cfg.collection, path);
        let mut req = self.http.request(method, &url);
        if let Some(k) = &self.cfg.api_key {
            req = req.header("api-key", k);
        }
        if let Some(b) = body {
            req = req.json(&b);
        }
        let res = req.send().await.map_err(|e| AicError::Storage(format!("qdrant unreachable ({url}): {e}")))?;
        let status = res.status();
        let v: Value = res.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(AicError::Storage(format!("qdrant {status}: {}", v["status"]["error"].as_str().unwrap_or(&v.to_string()))));
        }
        Ok(v)
    }

    /// Create the collection + payload indexes if missing (idempotent).
    pub async fn ensure_collection(&self, dim: usize) -> AicResult<()> {
        if self.call(reqwest::Method::GET, "", None).await.is_ok() {
            return Ok(());
        }
        self.call(
            reqwest::Method::PUT,
            "",
            Some(json!({
                "vectors": {"size": dim, "distance": "Cosine", "on_disk": true},
                "hnsw_config": {"m": 32, "ef_construct": 256},
                "quantization_config": {"scalar": {"type": "int8", "always_ram": true}},
                "on_disk_payload": true
            })),
        )
        .await?;
        for field in ["tenant_id", "media_id", "acl_mode", "allow", "deny"] {
            self.call(reqwest::Method::PUT, "/index?wait=true", Some(json!({"field_name": field, "field_schema": "keyword"}))).await?;
        }
        Ok(())
    }

    pub async fn upsert(&self, points: Vec<VectorPoint>) -> AicResult<()> {
        if points.is_empty() {
            return Ok(());
        }
        let pts: Vec<Value> = points
            .into_iter()
            .map(|p| {
                let mut payload = json!({"chunk_id": p.chunk_id, "media_id": p.media_id, "tenant_id": p.tenant_id});
                for (k, v) in acl_payload(p.acl.as_ref()).as_object().unwrap() {
                    payload[k] = v.clone();
                }
                json!({"id": point_id(&p.chunk_id), "vector": p.vector, "payload": payload})
            })
            .collect();
        self.call(reqwest::Method::PUT, "/points?wait=true", Some(json!({"points": pts}))).await?;
        Ok(())
    }

    pub async fn delete_media(&self, media_id: &str) -> AicResult<()> {
        self.call(
            reqwest::Method::POST,
            "/points/delete?wait=true",
            Some(json!({"filter": {"must": [{"key": "media_id", "match": {"value": media_id}}]}})),
        )
        .await?;
        Ok(())
    }

    /// Replace the ACL payload of every point of a document (no re-embedding).
    pub async fn set_acl(&self, media_id: &str, acl: Option<&DocAcl>) -> AicResult<()> {
        self.call(
            reqwest::Method::POST,
            "/points/payload?wait=true",
            Some(json!({"payload": acl_payload(acl), "filter": {"must": [{"key": "media_id", "match": {"value": media_id}}]}})),
        )
        .await?;
        Ok(())
    }

    /// `(chunk_id, cosine)` best first; filtering by tenant + ACL inside Qdrant; candidates re-scored with the
    /// original float32 vectors.
    pub async fn search(&self, vector: &[f32], scope: &ReadScope, k: usize) -> AicResult<Vec<(String, f32)>> {
        let v = self
            .call(
                reqwest::Method::POST,
                "/points/search",
                Some(json!({
                    "vector": vector,
                    "limit": k,
                    "filter": scope_filter(scope),
                    "with_payload": ["chunk_id"],
                    "params": {
                        "hnsw_ef": self.cfg.hnsw_ef,
                        "exact": false,
                        "quantization": {"ignore": false, "rescore": true, "oversampling": self.cfg.oversampling}
                    }
                })),
            )
            .await?;
        Ok(v["result"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|p| Some((p["payload"]["chunk_id"].as_str()?.to_string(), p["score"].as_f64()? as f32)))
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Points stored (approximate, for status).
    pub async fn count(&self) -> AicResult<u64> {
        let v = self.call(reqwest::Method::POST, "/points/count", Some(json!({"exact": false}))).await?;
        Ok(v["result"]["count"].as_u64().unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn point_id_is_stable_uuid() {
        let id = point_id("thu-vien-so-00015cf1820daa1c:0");
        assert_eq!(id.len(), 36);
        assert_eq!(id, point_id("thu-vien-so-00015cf1820daa1c:0"));
        assert_ne!(id, point_id("thu-vien-so-00015cf1820daa1c:1"));
    }

    #[test]
    fn filter_enforces_tenant_and_acl() {
        let f = scope_filter(&ReadScope { tenants: vec!["lib".into()], principals: Some(vec!["S-1".into()]) });
        assert_eq!(f["must"][0]["match"]["any"][0], "lib");
        assert_eq!(f["must"][1]["should"][1]["match"]["any"][0], "S-1");
        assert_eq!(f["must_not"][0]["key"], "deny");
        // no SIDs ⇒ only open documents, no empty `any`
        let g = scope_filter(&ReadScope { tenants: vec!["lib".into()], principals: Some(vec![]) });
        assert_eq!(g["must"][1]["should"].as_array().unwrap().len(), 1);
        assert!(g.get("must_not").is_none());
        // ACL not enforced (admin) ⇒ tenant only
        let h = scope_filter(&ReadScope::tenants(vec!["lib".into()]));
        assert_eq!(h["must"].as_array().unwrap().len(), 1);
    }
}
