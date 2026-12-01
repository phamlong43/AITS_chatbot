//! Ingest pipeline: bytes → extract → chunk → embed → store (timeline B2.4–B2.6).
//! Idempotent: same content + same chunker version ⇒ skipped.

use std::sync::Arc;

use aic_core::{
    config::RagSettings,
    domain::{DocumentMeta, CHUNKER_VERSION},
    AicError, AicResult,
};
use aic_ingest::{chunk_document, extract, sha256_hex, ChunkerConfig};
use aic_llm::EmbeddingClient;
use chrono::Utc;
use tracing::{info, warn};

use crate::store::{index_text, KnowledgeStore};

#[derive(Debug, Clone)]
pub enum IndexOutcome {
    Indexed { chunks: usize, with_vectors: bool },
    Unchanged,
}

#[derive(Clone)]
pub struct Indexer {
    store: Arc<KnowledgeStore>,
    embedder: EmbeddingClient,
    chunker: ChunkerConfig,
    max_chunks_per_doc: usize,
}

impl Indexer {
    pub fn new(store: Arc<KnowledgeStore>, embedder: EmbeddingClient, rag: &RagSettings) -> Self {
        Self {
            store,
            embedder,
            chunker: ChunkerConfig { chunk_size: rag.chunk_size, overlap: rag.chunk_overlap },
            max_chunks_per_doc: rag.max_chunks_per_doc.max(1),
        }
    }

    pub async fn index_bytes(
        &self,
        media_id: &str,
        tenant_id: &str,
        file_name: &str,
        path: Option<String>,
        bytes: Vec<u8>,
    ) -> AicResult<IndexOutcome> {
        if tenant_id.trim().is_empty() {
            return Err(AicError::TenantRequired);
        }
        let sha = sha256_hex(&bytes);
        if let Some(existing) = self.store.get_document(media_id) {
            if existing.sha256 == sha && existing.chunker_version == CHUNKER_VERSION && existing.tenant_id == tenant_id {
                return Ok(IndexOutcome::Unchanged);
            }
        }
        let size = bytes.len() as u64;
        let name = file_name.to_string();
        let extracted = tokio::task::spawn_blocking(move || extract(&name, &bytes))
            .await
            .map_err(|e| AicError::Parse(format!("extract task: {e}")))??;

        let mut chunks = chunk_document(media_id, tenant_id, file_name, &extracted.text, extracted.paged, &self.chunker);
        if chunks.is_empty() {
            return Err(AicError::Parse(format!("{file_name}: produced no chunks")));
        }
        if chunks.len() > self.max_chunks_per_doc {
            warn!(file_name, chunks = chunks.len(), kept = self.max_chunks_per_doc, "document truncated (RAG_MAX_CHUNKS_PER_DOC)");
            chunks.truncate(self.max_chunks_per_doc);
        }

        let vectors = if self.embedder.is_enabled() {
            let texts: Vec<String> = chunks.iter().map(index_text).collect();
            match self.embedder.embed(&texts).await {
                Ok(v) if v.len() == chunks.len() => Some(v),
                Ok(_) => {
                    warn!(file_name, "embedding count mismatch — indexing BM25 only");
                    None
                }
                Err(e) => {
                    warn!(file_name, error = %e, "embedding failed — indexing BM25 only");
                    None
                }
            }
        } else {
            None
        };

        let n = chunks.len();
        let with_vectors = vectors.is_some();
        let meta = DocumentMeta {
            media_id: media_id.to_string(),
            tenant_id: tenant_id.to_string(),
            file_name: file_name.to_string(),
            path,
            sha256: sha,
            size_bytes: size,
            chunk_count: n,
            chunker_version: CHUNKER_VERSION.to_string(),
            indexed_at: Utc::now(),
            // keep source permissions across re-indexing; `aic sync` refreshes them separately
            acl: self.store.get_document(media_id).and_then(|d| d.acl),
        };
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || store.upsert(meta, chunks, vectors))
            .await
            .map_err(|e| AicError::Storage(format!("upsert task: {e}")))??;
        info!(media_id, file_name, chunks = n, with_vectors, "document indexed");
        Ok(IndexOutcome::Indexed { chunks: n, with_vectors })
    }
}
