//! Cross-encoder client (BGE-reranker-v2-m3 behind a TEI-style `POST /rerank`). Not implemented yet.

use aic_core::{AicError, AicResult};
use async_trait::async_trait;

use crate::{Candidate, Ranked, Reranker};

pub struct HttpReranker {
    pub base_url: String,
    pub model: String,
}

#[async_trait]
impl Reranker for HttpReranker {
    async fn rerank(&self, _query: &str, _candidates: &[Candidate], _top_n: usize) -> AicResult<Vec<Ranked>> {
        Err(AicError::Config(format!(
            "rerank client for {} ({}) is not implemented yet (timeline B8.2)",
            self.base_url, self.model
        )))
    }
}
