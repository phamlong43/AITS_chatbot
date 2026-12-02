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
    qdrant::QdrantIndex,
    remote::RemoteKnowledge,
    store::{DocMatch, FolderInfo, GrepMatch, KnowledgeStore},
};

const RRF_K: f32 = 60.0;
/// Fusion weights per signal (Weighted Reciprocal Rank Fusion). Exact matches of codes are the most
/// precise signal; file-name matches are document-level evidence, weighted a bit lower.
const W_BM25: f32 = 1.0;
const W_DENSE: f32 = 1.0;
const W_EXACT: f32 = 1.5;
const W_NAME: f32 = 0.8;
/// Minimum `find_documents` score to treat a file-name match as evidence (glob or full phrase match).
const NAME_MIN_SCORE: f32 = 3.0;

/// Weighted RRF over ranked lists of chunk positions.
fn weighted_rrf(lists: &[(&Vec<(usize, f32)>, f32)]) -> Vec<(usize, f32)> {
    let mut fused: HashMap<usize, f32> = HashMap::new();
    for (list, w) in lists {
        for (rank, (i, _)) in list.iter().enumerate() {
            *fused.entry(*i).or_default() += w / (RRF_K + rank as f32 + 1.0);
        }
    }
    let mut v: Vec<(usize, f32)> = fused.into_iter().collect();
    v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then(a.0.cmp(&b.0)));
    v
}

/// Strings worth an exact search: quoted phrases and code-like tokens containing a digit
/// (`QT-07`, `15/QĐ-AITS`, `BM-07-01`, `ISO 9001`, `NĐ 13/2023`). At most 4.
pub fn exact_signals(query: &str) -> Vec<String> {
    use std::sync::OnceLock;
    static QUOTED: OnceLock<regex::Regex> = OnceLock::new();
    static CODE: OnceLock<regex::Regex> = OnceLock::new();
    let quoted = QUOTED.get_or_init(|| regex::Regex::new(r#"["“”']([^"“”']{3,80})["“”']"#).unwrap());
    // joined segments (≥ 2, any containing a digit is checked below) or a standard prefix + number
    let code = CODE.get_or_init(|| {
        regex::Regex::new(r"\b(?:ISO|TCVN|IEC|NĐ|QĐ|TT)[ ]\p{N}[\p{N}:./-]*|[\p{L}\p{N}]+(?:[-/.][\p{L}\p{N}]+)+").unwrap()
    });
    let mut out: Vec<String> = Vec::new();
    let mut push = |s: &str| {
        let s = s.trim().trim_matches(|c: char| c == '.' || c == ',');
        if s.chars().count() >= 3 && s.chars().any(|c| c.is_numeric() || c == ' ') && !out.iter().any(|o| o.eq_ignore_ascii_case(s)) && out.len() < 4 {
            out.push(s.to_string());
        }
    };
    for c in quoted.captures_iter(query) {
        push(&c[1]);
    }
    for m in code.find_iter(query) {
        if m.as_str().chars().any(|c| c.is_numeric()) {
            push(m.as_str());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_codes_and_quotes() {
        let s = exact_signals("Điều 5 của 15/QĐ-AITS và quy trình QT-07, biểu mẫu BM-07-01 theo ISO 9001 là gì?");
        assert!(s.contains(&"15/QĐ-AITS".to_string()), "{s:?}");
        assert!(s.contains(&"QT-07".to_string()), "{s:?}");
        assert!(s.contains(&"BM-07-01".to_string()), "{s:?}");
        assert!(s.iter().any(|x| x.starts_with("ISO 9001")), "{s:?}");
        assert_eq!(exact_signals("tìm \"kế hoạch ngân sách\" năm nay"), vec!["kế hoạch ngân sách".to_string()]);
        assert!(exact_signals("quy trình mua hàng gồm những bước nào").is_empty());
    }

    #[test]
    fn weighted_rrf_rewards_agreement_and_exact() {
        let bm25 = vec![(1, 9.0), (2, 8.0), (3, 7.0)];
        let dense = vec![(2, 0.9), (1, 0.8)];
        let exact = vec![(3, 1.0)];
        let r = weighted_rrf(&[(&bm25, W_BM25), (&dense, W_DENSE), (&exact, W_EXACT), (&vec![], W_NAME)]);
        // chunk 3 is only 3rd in BM25, but the exact code match (weight 1.5) puts it first;
        // chunks 1 and 2 (BM25 + dense agreement) follow, ahead of any single-signal chunk
        assert_eq!(r.len(), 3);
        assert_eq!(r[0].0, 3, "{r:?}");
        assert!(r[1].1 > 1.0 / (RRF_K + 1.0), "agreement beats a single top-1 signal: {r:?}");
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hit {
    pub chunk: Chunk,
    pub score: f32,
}

#[derive(Clone)]
enum Backend {
    /// `vectors`: Qdrant index for dense search; `None` = vectors kept in the local store.
    Local { store: Arc<KnowledgeStore>, embedder: EmbeddingClient, vectors: Option<QdrantIndex> },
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
        Self { backend: Backend::Local { store, embedder, vectors: None }, cfg }
    }

    /// Use a Qdrant collection for dense search (local backend only).
    pub fn with_qdrant(mut self, q: QdrantIndex) -> Self {
        if let Backend::Local { vectors, .. } = &mut self.backend {
            *vectors = Some(q);
        }
        self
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
        let (store, embedder, vectors) = match &self.backend {
            Backend::Remote(r) => return r.retrieve(query, scope, k).await,
            Backend::Local { store, embedder, vectors } => (store, embedder, vectors),
        };
        let pool = (k * 4).max(20);
        // 1. lexical (BM25) — always
        let sparse = store.search_bm25(query, scope, pool)?;

        // 2. semantic (dense BGE-M3; Qdrant with float32 re-scoring, or the local store)
        let use_dense = self.cfg.hybrid_enabled && embedder.is_enabled() && (vectors.is_some() || store.has_vectors());
        let dense = if use_dense {
            let res = match embedder.embed(&[query.to_string()]).await {
                Ok(mut v) if !v.is_empty() => {
                    let q = v.remove(0);
                    match vectors {
                        Some(qd) => match qd.search(&q, scope, pool).await {
                            Ok(hits) => store.hits_to_positions(hits, scope),
                            Err(e) => Err(e),
                        },
                        None => store.search_dense(&q, scope, pool),
                    }
                }
                Ok(_) => Ok(vec![]),
                Err(e) => Err(e.into()),
            };
            res.unwrap_or_else(|e| {
                warn!(error = %e, "dense retrieval failed — continuing with lexical signals");
                vec![]
            })
        } else {
            vec![]
        };

        // 3. exact (grep) for codes / identifiers / quoted phrases in the question: "QT-07", "15/QĐ-AITS"…
        let mut exact: Vec<(usize, f32)> = Vec::new();
        for sig in exact_signals(query) {
            for m in store.grep(&sig, scope, false, pool)? {
                if !exact.iter().any(|(i, _)| *i == m.chunk_index) {
                    exact.push((m.chunk_index, 1.0));
                }
            }
        }

        // 4. file name / path (glob-like) — the best passage of each document whose name matches
        let mut names: Vec<(usize, f32)> = Vec::new();
        for d in store.find_documents(query, scope, 8)?.into_iter().filter(|d| d.score >= NAME_MIN_SCORE) {
            if let Some(i) = store.best_chunk_in_doc(query, &d.media_id, scope)? {
                names.push((i, d.score));
            }
        }

        let ranked = weighted_rrf(&[(&sparse, W_BM25), (&dense, W_DENSE), (&exact, W_EXACT), (&names, W_NAME)]);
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
