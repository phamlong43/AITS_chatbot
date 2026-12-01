//! `aic-rerank` — second-stage reranking and grade/refine (timeline B8.2–B8.3).
//!
//! Status: scaffold. [`PassThrough`] is the safe default until a rerank endpoint exists.

pub mod grade;
pub mod http;

use aic_core::AicResult;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// A first-stage retrieval candidate.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candidate {
    pub id: String,
    pub text: String,
    /// First-stage score (RRF / BM25).
    pub score: f32,
}

/// A reranked result, highest score first.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ranked {
    pub id: String,
    pub score: f32,
}

#[async_trait]
pub trait Reranker: Send + Sync {
    async fn rerank(&self, query: &str, candidates: &[Candidate], top_n: usize) -> AicResult<Vec<Ranked>>;
}

/// Keeps the first-stage order. Used while no rerank endpoint is configured.
pub struct PassThrough;

#[async_trait]
impl Reranker for PassThrough {
    async fn rerank(&self, _query: &str, candidates: &[Candidate], top_n: usize) -> AicResult<Vec<Ranked>> {
        Ok(candidates.iter().take(top_n).map(|c| Ranked { id: c.id.clone(), score: c.score }).collect())
    }
}
