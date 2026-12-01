use std::{sync::Arc, time::Duration};

use aic_core::config::EmbeddingSettings;
use serde_json::{json, Value};
use tokio::sync::Semaphore;

use crate::error::LlmError;

/// OpenAI-compatible `/embeddings` client (BGE-M3 on DGX).
/// When `EMBEDDING_BASE_URL` is empty the client reports `is_enabled() == false`
/// and retrieval falls back to BM25 only.
#[derive(Clone)]
pub struct EmbeddingClient {
    http: reqwest::Client,
    settings: Arc<EmbeddingSettings>,
    sem: Arc<Semaphore>,
}

impl EmbeddingClient {
    pub fn new(settings: EmbeddingSettings) -> Result<Self, LlmError> {
        let http = reqwest::Client::builder().timeout(Duration::from_secs(120)).build()?;
        Ok(Self { http, sem: Arc::new(Semaphore::new(settings.max_concurrency.max(1))), settings: Arc::new(settings) })
    }

    pub fn is_enabled(&self) -> bool {
        self.settings.base_url.is_some()
    }

    pub fn model(&self) -> &str {
        &self.settings.model
    }

    /// Embed many texts, batching by `EMBEDDING_BATCH_SIZE`. Vectors are L2-normalised.
    pub async fn embed(&self, inputs: &[String]) -> Result<Vec<Vec<f32>>, LlmError> {
        let Some(base) = &self.settings.base_url else { return Err(LlmError::NotConfigured) };
        let url = format!("{base}/embeddings");
        let mut out = Vec::with_capacity(inputs.len());
        for batch in inputs.chunks(self.settings.batch_size.max(1)) {
            let _permit = self.sem.acquire().await.map_err(|_| LlmError::Cancelled)?;
            let mut attempt = 0;
            let v: Value = loop {
                let mut req = self.http.post(&url).json(&json!({"model": self.settings.model, "input": batch}));
                if let Some(k) = &self.settings.api_key {
                    req = req.bearer_auth(k);
                }
                let res = match req.send().await {
                    Ok(r) if r.status().is_success() => r.json::<Value>().await.map_err(|e| LlmError::Decode(e.to_string())),
                    Ok(r) => Err(LlmError::Http { status: r.status().as_u16(), body: r.text().await.unwrap_or_default() }),
                    Err(e) => Err(e.into()),
                };
                match res {
                    Ok(v) => break v,
                    Err(e) if e.is_retryable() && attempt < 3 => {
                        attempt += 1;
                        tokio::time::sleep(Duration::from_millis(400 * attempt)).await;
                    }
                    Err(e) => return Err(e),
                }
            };
            let data = v["data"].as_array().ok_or_else(|| LlmError::Decode("missing data[]".into()))?;
            for item in data {
                let vec: Vec<f32> = item["embedding"]
                    .as_array()
                    .ok_or_else(|| LlmError::Decode("missing embedding".into()))?
                    .iter()
                    .map(|x| x.as_f64().unwrap_or(0.0) as f32)
                    .collect();
                out.push(l2_normalize(vec));
            }
        }
        Ok(out)
    }
}

fn l2_normalize(mut v: Vec<f32>) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 {
        v.iter_mut().for_each(|x| *x /= n);
    }
    v
}
