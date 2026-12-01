//! Tenant-filtered retrieval. BM25 always; dense (BGE-M3) when embeddings are
//! configured; results fused with Reciprocal Rank Fusion (timeline B8.1).
//! Dense failures degrade to BM25 (fail-open on *quality*), but a missing
//! tenant filter is a hard error (fail-closed on *permissions*).
//!
//! Two backends behind one API:
//! * **local**  — the store in `DATA_DIR` (+ embedding client),
//! * **remote** — another ai-core that owns the index (`KNOWLEDGE_URL`, e.g. on the DGX).
//!   The agent, the RAG pipeline and the tools do not care which one is used.

use std::{collections::HashMap, sync::Arc};

use aic_core::{
    config::RagSettings,
    domain::{Chunk, DocumentMeta, ReadScope},
    AicError, AicResult,
};
use aic_llm::EmbeddingClient;
use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::{
    remote::RemoteKnowledge,
    store::{DocMatch, FolderInfo, GrepMatch, KnowledgeStore},
};

const RRF_K: f32 = 60.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hit {
    pub chunk: Chunk,
    pub score: f32,
}

#[derive(Clone)]
enum Backend {
    Local { store: Arc<KnowledgeStore>, embedder: EmbeddingClient },
    Remote(RemoteKnowledge),
}

#[derive(Clone)]
pub struct Retriever {
    backend: Backend,
    cfg: RagSettings,
}

fn require_tenants(scope: &ReadScope) -> AicResult<()> {
    if !scope.has_tenants() {
        return Err(AicError::TenantRequired);
    }
    Ok(())
}

impl Retriever {
    pub fn new(store: Arc<KnowledgeStore>, embedder: EmbeddingClient, cfg: RagSettings) -> Self {
        Self { backend: Backend::Local { store, embedder }, cfg }
    }

    pub fn remote(client: RemoteKnowledge, cfg: RagSettings) -> Self {
        Self { backend: Backend::Remote(client), cfg }
    }

    /// `Some(url)` when queries go to a remote knowledge service.
    pub fn remote_url(&self) -> Option<&str> {
        match &self.backend {
            Backend::Remote(r) => Some(r.base_url()),
            Backend::Local { .. } => None,
        }
    }

    pub fn default_k(&self) -> usize {
        self.cfg.top_k
    }

    pub fn max_context_chars(&self) -> usize {
        self.cfg.max_context_chars
    }

    pub async fn retrieve(&self, query: &str, scope: &ReadScope, k: usize) -> AicResult<Vec<Hit>> {
        require_tenants(scope)?;
        let k = k.max(1);
        let (store, embedder) = match &self.backend {
            Backend::Remote(r) => return r.retrieve(query, scope, k).await,
            Backend::Local { store, embedder } => (store, embedder),
        };
        let pool = k * 3;
        let sparse = store.search_bm25(query, scope, pool)?;

        let use_dense = self.cfg.hybrid_enabled && embedder.is_enabled() && store.has_vectors();
        let dense = if use_dense {
            match embedder.embed(&[query.to_string()]).await {
                Ok(mut v) if !v.is_empty() => store.search_dense(&v.remove(0), scope, pool)?,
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

        Ok(ranked.into_iter().take(k).filter_map(|(i, score)| store.chunk(i).map(|chunk| Hit { chunk, score })).collect())
    }

    /// File-name / path search.
    pub async fn find_documents(&self, name: &str, scope: &ReadScope, limit: usize) -> AicResult<Vec<DocMatch>> {
        require_tenants(scope)?;
        match &self.backend {
            Backend::Remote(r) => r.find_documents(name, scope, limit).await,
            Backend::Local { store, .. } => store.find_documents(name, scope, limit),
        }
    }

    /// Exact / regex search; each match comes with its chunk (for citations).
    pub async fn grep(&self, pattern: &str, scope: &ReadScope, regex: bool, limit: usize) -> AicResult<Vec<(GrepMatch, Chunk)>> {
        require_tenants(scope)?;
        match &self.backend {
            Backend::Remote(r) => r.grep(pattern, scope, regex, limit).await,
            Backend::Local { store, .. } => {
                let matches = store.grep(pattern, scope, regex, limit)?;
                Ok(matches.into_iter().filter_map(|m| store.chunk(m.chunk_index).map(|c| (m, c))).collect())
            }
        }
    }

    /// Folder-tree counts / listing (ACL-filtered). See [`KnowledgeStore::browse`].
    pub async fn browse(&self, scope: &ReadScope, folder: Option<&str>, file_limit: usize) -> AicResult<FolderInfo> {
        require_tenants(scope)?;
        match &self.backend {
            Backend::Remote(r) => r.browse(scope, folder, file_limit).await,
            Backend::Local { store, .. } => store.browse(scope, folder, file_limit),
        }
    }

    /// Whole document (or matching sections) in reading order.
    pub async fn read_document(
        &self,
        media_id: &str,
        scope: &ReadScope,
        section: Option<&str>,
        max_chars: usize,
    ) -> AicResult<(DocumentMeta, Vec<Chunk>, String)> {
        require_tenants(scope)?;
        match &self.backend {
            Backend::Remote(r) => {
                let res = r.read_document(media_id, scope, section, max_chars).await?;
                Ok((res.meta, res.chunks, res.text))
            }
            Backend::Local { store, .. } => store.read_document(media_id, scope, section, max_chars),
        }
    }
}
