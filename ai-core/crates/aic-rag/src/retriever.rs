//! Tenant-filtered retrieval. BM25 always; dense (BGE-M3) when embeddings are
//! configured; results fused with Reciprocal Rank Fusion (timeline B8.1).
//! Dense failures degrade to BM25 (fail-open on *quality*), but a missing
//! tenant filter is a hard error (fail-closed on *permissions*).

use std::{collections::HashMap, sync::Arc};

use aic_core::{config::RagSettings, domain::Chunk, AicError, AicResult};
use aic_llm::EmbeddingClient;
use tracing::warn;

use crate::store::KnowledgeStore;

const RRF_K: f32 = 60.0;

#[derive(Debug, Clone)]
pub struct Hit {
    pub chunk: Chunk,
    pub score: f32,
}

#[derive(Clone)]
pub struct Retriever {
    store: Arc<KnowledgeStore>,
    embedder: EmbeddingClient,
    cfg: RagSettings,
}

impl Retriever {
    pub fn new(store: Arc<KnowledgeStore>, embedder: EmbeddingClient, cfg: RagSettings) -> Self {
        Self { store, embedder, cfg }
    }

    pub fn store(&self) -> &Arc<KnowledgeStore> {
        &self.store
    }

    pub fn default_k(&self) -> usize {
        self.cfg.top_k
    }

    pub fn max_context_chars(&self) -> usize {
        self.cfg.max_context_chars
    }

    pub async fn retrieve(&self, query: &str, tenants: &[String], k: usize) -> AicResult<Vec<Hit>> {
        if tenants.iter().all(|t| t.trim().is_empty()) {
            return Err(AicError::TenantRequired);
        }
        let k = k.max(1);
        let pool = k * 3;
        let sparse = self.store.search_bm25(query, tenants, pool)?;

        let use_dense = self.cfg.hybrid_enabled && self.embedder.is_enabled() && self.store.has_vectors();
        let dense = if use_dense {
            match self.embedder.embed(&[query.to_string()]).await {
                Ok(mut v) if !v.is_empty() => self.store.search_dense(&v.remove(0), tenants, pool)?,
                Ok(_) => vec![],
                Err(e) => {
                    warn!(error = %e, "dense retrieval failed — falling back to BM25");
                    vec![]
                }
            }
        } else {
            vec![]
        };

        let ranked: Vec<(usize, f32)> = if dense.is_empty() {
            sparse
        } else {
            let mut fused: HashMap<usize, f32> = HashMap::new();
            for (rank, (i, _)) in sparse.iter().enumerate() {
                *fused.entry(*i).or_default() += 1.0 / (RRF_K + rank as f32 + 1.0);
            }
            for (rank, (i, _)) in dense.iter().enumerate() {
                *fused.entry(*i).or_default() += 1.0 / (RRF_K + rank as f32 + 1.0);
            }
            let mut v: Vec<(usize, f32)> = fused.into_iter().collect();
            v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
            v
        };

        Ok(ranked
            .into_iter()
            .take(k)
            .filter_map(|(i, score)| self.store.chunk(i).map(|chunk| Hit { chunk, score }))
            .collect())
    }
}
