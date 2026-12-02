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

use crate::{
    qdrant::{QdrantIndex, VectorPoint},
    store::{index_text, KnowledgeStore},
};

#[derive(Debug, Clone)]
pub enum IndexOutcome {
    Indexed { chunks: usize, with_vectors: bool },
    Unchanged,
}

/// Spreadsheets are the only documents subject to `RAG_MAX_CHUNKS_PER_DOC`.
pub fn is_spreadsheet(file_name: &str) -> bool {
    matches!(file_name.rsplit('.').next().map(|e| e.to_ascii_lowercase()).as_deref(), Some("xlsx" | "xls" | "xlsm" | "csv"))
}

#[derive(Clone)]
pub struct Indexer {
    store: Arc<KnowledgeStore>,
    embedder: EmbeddingClient,
    chunker: ChunkerConfig,
    /// Chunker for spreadsheets: larger row blocks so long sheets stay complete without exploding chunk counts.
    sheet_chunker: ChunkerConfig,
    max_chunks_per_doc: usize,
    /// Vectors go to Qdrant (with ACL payload) instead of the local store when set.
    vectors: Option<QdrantIndex>,
}

impl Indexer {
    pub fn new(store: Arc<KnowledgeStore>, embedder: EmbeddingClient, rag: &RagSettings) -> Self {
        Self {
            store,
            embedder,
            chunker: ChunkerConfig { chunk_size: rag.chunk_size, overlap: rag.chunk_overlap, table_chunk_size: rag.chunk_size * 2 },
            sheet_chunker: ChunkerConfig { chunk_size: rag.chunk_size, overlap: rag.chunk_overlap, table_chunk_size: rag.table_chunk_chars.max(rag.chunk_size) },
            max_chunks_per_doc: rag.max_chunks_per_doc,
            vectors: None,
        }
    }

    pub fn with_qdrant(mut self, q: QdrantIndex) -> Self {
        self.vectors = Some(q);
        self
    }

    /// The Qdrant index, if vectors live there (callers keep deletes / ACL changes in sync).
    pub fn qdrant(&self) -> Option<&QdrantIndex> {
        self.vectors.as_ref()
    }

    pub async fn index_bytes(
        &self,
        media_id: &str,
        tenant_id: &str,
        file_name: &str,
        path: Option<String>,
        bytes: Vec<u8>,
    ) -> AicResult<IndexOutcome> {
        self.index_bytes_as(media_id, tenant_id, file_name, file_name, path, bytes).await
    }

    /// Like [`index_bytes`](Self::index_bytes) but extracts `bytes` as the format of `extract_name` while the
    /// document keeps `file_name` — e.g. the OCR Markdown (`x.pdf.md`) of a scanned `x.pdf`.
    pub async fn index_bytes_as(
        &self,
        media_id: &str,
        tenant_id: &str,
        file_name: &str,
        extract_name: &str,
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
        let name = extract_name.to_string();
        let extracted = tokio::task::spawn_blocking(move || extract(&name, &bytes))
            .await
            .map_err(|e| AicError::Parse(format!("extract task: {e}")))??;

        let cfg = if is_spreadsheet(file_name) { &self.sheet_chunker } else { &self.chunker };
        let mut chunks = chunk_document(media_id, tenant_id, file_name, &extracted.text, extracted.paged, cfg);
        if chunks.is_empty() {
            return Err(AicError::Parse(format!("{file_name}: produced no chunks")));
        }
        // the cap only guards spreadsheets (long data dumps); text documents are always indexed in full
        if self.max_chunks_per_doc > 0 && is_spreadsheet(file_name) && chunks.len() > self.max_chunks_per_doc {
            warn!(file_name, chunks = chunks.len(), kept = self.max_chunks_per_doc, "spreadsheet truncated (RAG_MAX_CHUNKS_PER_DOC)");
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
        // Qdrant: replace this document's points (chunk count may have changed), payload carries the ACL;
        // the local store then keeps text only.
        let local_vectors = match (&self.vectors, vectors) {
            (Some(qd), Some(vs)) => {
                qd.delete_media(media_id).await?;
                let points = chunks
                    .iter()
                    .zip(vs)
                    .map(|(c, v)| VectorPoint {
                        chunk_id: c.chunk_id.clone(),
                        media_id: c.media_id.clone(),
                        tenant_id: c.tenant_id.clone(),
                        vector: v,
                        acl: meta.acl.clone(),
                    })
                    .collect::<Vec<_>>();
                for batch in points.chunks(256).map(|b| b.to_vec()) {
                    qd.upsert(batch).await?;
                }
                None
            }
            (_, v) => v,
        };
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || store.upsert(meta, chunks, local_vectors))
            .await
            .map_err(|e| AicError::Storage(format!("upsert task: {e}")))??;
        info!(media_id, file_name, chunks = n, with_vectors, "document indexed");
        Ok(IndexOutcome::Indexed { chunks: n, with_vectors })
    }
}
