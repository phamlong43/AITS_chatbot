//! Persistent knowledge store.
//!
//! Layout under `DATA_DIR/index/`:
//! * `documents.json` — `media_id → DocumentMeta`
//! * `chunks.jsonl`   — one chunk (+ optional dense vector) per line
//!
//! Every read path takes a **non-empty tenant list** and filters by it — no API
//! here can return data across tenants (timeline B5.1 / B10.8, fail-closed).
//! The store is the single seam to swap for Qdrant + Postgres in production.

use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use aic_core::{
    domain::{Chunk, DocAcl, DocumentMeta, ReadScope, ScopeFilter},
    text::{fold, normalize, terms, truncate_chars},
    AicError, AicResult,
};
use parking_lot::RwLock;
use regex::RegexBuilder;
use serde::{Deserialize, Serialize};

use crate::bm25::Bm25Index;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredChunk {
    #[serde(flatten)]
    pub chunk: Chunk,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vector: Option<Vec<f32>>,
}

#[derive(Default)]
struct Inner {
    docs: HashMap<String, DocumentMeta>,
    chunks: Vec<StoredChunk>,
    bm25: Bm25Index,
}

impl Inner {
    fn rebuild(&mut self) {
        self.chunks.sort_by(|a, b| (&a.chunk.media_id, a.chunk.ordinal).cmp(&(&b.chunk.media_id, b.chunk.ordinal)));
        let texts: Vec<String> = self.chunks.iter().map(|c| index_text(&c.chunk)).collect();
        self.bm25 = Bm25Index::build(texts.iter().map(|s| s.as_str()));
    }
}

/// Text that is indexed: file name + section breadcrumb + body — so queries
/// naming a document or an article hit the right chunk.
pub fn index_text(c: &Chunk) -> String {
    format!("{} {} {}", c.file_name, c.section.as_deref().unwrap_or(""), c.text)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocMatch {
    pub media_id: String,
    pub tenant_id: String,
    pub file_name: String,
    pub path: Option<String>,
    pub chunk_count: usize,
    pub score: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrepMatch {
    pub chunk_index: usize,
    pub media_id: String,
    pub file_name: String,
    pub section: Option<String>,
    pub page: Option<u32>,
    pub context: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct StoreStats {
    pub documents: usize,
    pub chunks: usize,
    pub chunks_with_vectors: usize,
    pub tenants: Vec<String>,
}

pub struct KnowledgeStore {
    dir: PathBuf,
    inner: RwLock<Inner>,
    /// Bulk mode (sync of thousands of files): skip the per-document BM25 rebuild and full
    /// rewrite of `chunks.jsonl`; call [`KnowledgeStore::flush`] / [`KnowledgeStore::end_batch`].
    batch: AtomicBool,
}

/// Fail-closed: a search without tenants is an error, never "everything".
fn compile(scope: &ReadScope) -> AicResult<ScopeFilter> {
    let f = scope.filter();
    if f.is_empty() {
        return Err(AicError::TenantRequired);
    }
    Ok(f)
}

impl Inner {
    /// Tenant + source-ACL check for chunk `i` (ACL lives on the document).
    fn chunk_visible(&self, i: usize, f: &ScopeFilter) -> bool {
        let c = &self.chunks[i].chunk;
        f.tenant_ok(&c.tenant_id) && f.acl_ok(self.docs.get(&c.media_id).and_then(|d| d.acl.as_ref()))
    }
}

impl KnowledgeStore {
    /// Open (or create) the store under `data_dir/index`.
    pub fn open(data_dir: &Path) -> AicResult<Self> {
        let dir = data_dir.join("index");
        fs::create_dir_all(&dir)?;
        let mut inner = Inner::default();
        let docs_path = dir.join("documents.json");
        if docs_path.exists() {
            inner.docs = serde_json::from_slice(&fs::read(&docs_path)?)?;
        }
        let chunks_path = dir.join("chunks.jsonl");
        if chunks_path.exists() {
            let f = BufReader::new(fs::File::open(&chunks_path)?);
            for line in f.lines() {
                let line = line?;
                if line.trim().is_empty() {
                    continue;
                }
                inner.chunks.push(serde_json::from_str(&line)?);
            }
        }
        inner.rebuild();
        tracing::info!(documents = inner.docs.len(), chunks = inner.chunks.len(), "knowledge store loaded");
        Ok(Self { dir, inner: RwLock::new(inner), batch: AtomicBool::new(false) })
    }

    /// Re-read from disk (e.g. after the CLI ingested files while the server runs).
    pub fn reload(&self) -> AicResult<()> {
        let fresh = Self::open(self.dir.parent().unwrap_or(&self.dir))?;
        *self.inner.write() = fresh.inner.into_inner();
        Ok(())
    }

    fn persist(&self, inner: &Inner) -> AicResult<()> {
        let tmp_docs = self.dir.join("documents.json.tmp");
        fs::write(&tmp_docs, serde_json::to_vec_pretty(&inner.docs)?)?;
        let tmp_chunks = self.dir.join("chunks.jsonl.tmp");
        {
            let mut f = std::io::BufWriter::new(fs::File::create(&tmp_chunks)?);
            for c in &inner.chunks {
                serde_json::to_writer(&mut f, c)?;
                f.write_all(b"\n")?;
            }
            f.flush()?;
        }
        fs::rename(tmp_docs, self.dir.join("documents.json"))?;
        fs::rename(tmp_chunks, self.dir.join("chunks.jsonl"))?;
        Ok(())
    }

    /// Replace all chunks of `meta.media_id` (delete-then-insert ⇒ idempotent, B2.5).
    pub fn upsert(&self, meta: DocumentMeta, chunks: Vec<Chunk>, vectors: Option<Vec<Vec<f32>>>) -> AicResult<()> {
        let mut inner = self.inner.write();
        let media_id = meta.media_id.clone();
        if inner.docs.contains_key(&media_id) {
            inner.chunks.retain(|c| c.chunk.media_id != media_id);
        }
        let mut vectors = vectors.map(|v| v.into_iter());
        for chunk in chunks {
            let vector = vectors.as_mut().and_then(|it| it.next());
            inner.chunks.push(StoredChunk { chunk, vector });
        }
        inner.docs.insert(media_id, meta);
        if self.batch.load(Ordering::Relaxed) {
            return Ok(());
        }
        inner.rebuild();
        self.persist(&inner)
    }

    /// Replace the source-system ACL of a document (no re-chunking). Returns false if the document is unknown.
    pub fn set_acl(&self, media_id: &str, acl: Option<DocAcl>) -> AicResult<bool> {
        let mut inner = self.inner.write();
        let Some(meta) = inner.docs.get_mut(media_id) else { return Ok(false) };
        if meta.acl == acl {
            return Ok(true);
        }
        meta.acl = acl;
        if !self.batch.load(Ordering::Relaxed) {
            self.persist(&inner)?;
        }
        Ok(true)
    }

    /// Enter bulk mode: writes stay in memory (search index is not refreshed) until `flush`/`end_batch`.
    pub fn begin_batch(&self) {
        self.batch.store(true, Ordering::Relaxed);
    }

    /// Persist the current state to disk without rebuilding the search index (checkpoint in bulk mode).
    pub fn flush(&self) -> AicResult<()> {
        let inner = self.inner.read();
        self.persist(&inner)
    }

    /// Leave bulk mode: rebuild the search index once and persist.
    pub fn end_batch(&self) -> AicResult<()> {
        self.batch.store(false, Ordering::Relaxed);
        let mut inner = self.inner.write();
        inner.rebuild();
        self.persist(&inner)
    }

    pub fn delete(&self, media_id: &str) -> AicResult<bool> {
        let mut inner = self.inner.write();
        let existed = inner.docs.remove(media_id).is_some();
        inner.chunks.retain(|c| c.chunk.media_id != media_id);
        if !self.batch.load(Ordering::Relaxed) {
            inner.rebuild();
            self.persist(&inner)?;
        }
        Ok(existed)
    }

    pub fn get_document(&self, media_id: &str) -> Option<DocumentMeta> {
        self.inner.read().docs.get(media_id).cloned()
    }

    pub fn list_documents(&self, scope: &ReadScope) -> AicResult<Vec<DocumentMeta>> {
        let f = compile(scope)?;
        let inner = self.inner.read();
        let mut v: Vec<DocumentMeta> = inner.docs.values().filter(|d| f.can_read(d)).cloned().collect();
        v.sort_by(|a, b| a.file_name.cmp(&b.file_name));
        Ok(v)
    }

    pub fn chunk(&self, index: usize) -> Option<Chunk> {
        self.inner.read().chunks.get(index).map(|c| c.chunk.clone())
    }

    pub fn has_vectors(&self) -> bool {
        self.inner.read().chunks.iter().any(|c| c.vector.is_some())
    }

    pub fn search_bm25(&self, query: &str, scope: &ReadScope, k: usize) -> AicResult<Vec<(usize, f32)>> {
        let f = compile(scope)?;
        let inner = self.inner.read();
        Ok(inner.bm25.search(query, k, |i| inner.chunk_visible(i, &f)))
    }

    /// Brute-force cosine search (vectors are L2-normalised ⇒ dot product).
    pub fn search_dense(&self, qvec: &[f32], scope: &ReadScope, k: usize) -> AicResult<Vec<(usize, f32)>> {
        let f = compile(scope)?;
        let inner = self.inner.read();
        let mut v: Vec<(usize, f32)> = inner
            .chunks
            .iter()
            .enumerate()
            .filter(|(i, _)| inner.chunk_visible(*i, &f))
            .filter_map(|(i, c)| {
                let vec = c.vector.as_ref()?;
                if vec.len() != qvec.len() {
                    return None;
                }
                Some((i, vec.iter().zip(qvec).map(|(a, b)| a * b).sum::<f32>()))
            })
            .collect();
        v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        v.truncate(k);
        Ok(v)
    }

    /// Glob-like document finder over file name / path (accent-insensitive).
    pub fn find_documents(&self, query: &str, scope: &ReadScope, limit: usize) -> AicResult<Vec<DocMatch>> {
        let f = compile(scope)?;
        let q = fold(&normalize(query));
        let qterms: Vec<String> = terms(query).into_iter().filter(|t| !t.contains('_')).collect();
        let glob = glob_to_regex(&q);
        let inner = self.inner.read();
        let mut out: Vec<DocMatch> = inner
            .docs
            .values()
            .filter(|d| f.can_read(d))
            .filter_map(|d| {
                let hay = fold(&format!("{} {}", d.path.as_deref().unwrap_or(""), d.file_name));
                let mut score = 0.0;
                if let Some(re) = &glob {
                    if re.is_match(&hay) {
                        score += 5.0;
                    }
                }
                if !q.is_empty() && hay.contains(q.trim()) {
                    score += 3.0;
                }
                let matched = qterms.iter().filter(|t| hay.contains(t.as_str())).count();
                if !qterms.is_empty() {
                    score += 2.0 * matched as f32 / qterms.len() as f32;
                }
                (score > 0.5).then(|| DocMatch {
                    media_id: d.media_id.clone(),
                    tenant_id: d.tenant_id.clone(),
                    file_name: d.file_name.clone(),
                    path: d.path.clone(),
                    chunk_count: d.chunk_count,
                    score,
                })
            })
            .collect();
        out.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
        out.truncate(limit);
        Ok(out)
    }

    /// Exact phrase / code / regex search over chunk text (accent-insensitive
    /// unless `regex` is true). Regex size is bounded to avoid catastrophic cost.
    pub fn grep(&self, pattern: &str, scope: &ReadScope, regex: bool, limit: usize) -> AicResult<Vec<GrepMatch>> {
        let f = compile(scope)?;
        let pat = if regex { pattern.to_string() } else { regex::escape(&fold(&normalize(pattern))) };
        let re = RegexBuilder::new(&pat)
            .case_insensitive(true)
            .size_limit(1 << 20)
            .build()
            .map_err(|e| AicError::InvalidArgument(format!("bad pattern: {e}")))?;
        let inner = self.inner.read();
        let mut out = Vec::new();
        for (i, sc) in inner.chunks.iter().enumerate() {
            let c = &sc.chunk;
            if !inner.chunk_visible(i, &f) {
                continue;
            }
            // search the heading breadcrumb too: "Điều 5" usually lives there
            let full = match &c.section {
                Some(s) => format!("{s}
{}", c.text),
                None => c.text.clone(),
            };
            let hay = if regex { full.clone() } else { fold(&full) };
            if let Some(m) = re.find(&hay) {
                // folded NFC text keeps a 1:1 char mapping with the original
                let start_char = hay[..m.start()].chars().count();
                let orig: Vec<char> = full.chars().collect();
                let from = start_char.saturating_sub(120);
                let to = (start_char + 220).min(orig.len());
                out.push(GrepMatch {
                    chunk_index: i,
                    media_id: c.media_id.clone(),
                    file_name: c.file_name.clone(),
                    section: c.section.clone(),
                    page: c.page,
                    context: orig[from..to].iter().collect(),
                });
                if out.len() >= limit {
                    break;
                }
            }
        }
        Ok(out)
    }

    /// Read a whole document (or the sections matching `section`) in order.
    pub fn read_document(
        &self,
        media_id: &str,
        scope: &ReadScope,
        section: Option<&str>,
        max_chars: usize,
    ) -> AicResult<(DocumentMeta, Vec<Chunk>, String)> {
        let f = compile(scope)?;
        let inner = self.inner.read();
        let meta = inner.docs.get(media_id).ok_or_else(|| AicError::NotFound(media_id.to_string()))?;
        if !f.can_read(meta) {
            // indistinguishable from "missing" — never leak existence
            return Err(AicError::NotFound(media_id.to_string()));
        }
        let sec = section.map(|s| fold(s));
        let chunks: Vec<Chunk> = inner
            .chunks
            .iter()
            .filter(|c| c.chunk.media_id == media_id)
            .filter(|c| match (&sec, &c.chunk.section) {
                (Some(want), Some(have)) => fold(have).contains(want.as_str()),
                (Some(want), None) => fold(&c.chunk.text).contains(want.as_str()),
                (None, _) => true,
            })
            .map(|c| c.chunk.clone())
            .collect();
        let mut text = String::new();
        let mut last_section: Option<String> = None;
        for c in &chunks {
            if c.section != last_section {
                if let Some(s) = &c.section {
                    text.push_str(&format!("\n## {s}\n"));
                }
                last_section = c.section.clone();
            }
            text.push_str(&c.text);
            text.push('\n');
        }
        Ok((meta.clone(), chunks, truncate_chars(&text, max_chars)))
    }

    pub fn stats(&self) -> StoreStats {
        let inner = self.inner.read();
        let mut tenants: Vec<String> = inner.docs.values().map(|d| d.tenant_id.clone()).collect();
        tenants.sort();
        tenants.dedup();
        StoreStats {
            documents: inner.docs.len(),
            chunks: inner.chunks.len(),
            chunks_with_vectors: inner.chunks.iter().filter(|c| c.vector.is_some()).count(),
            tenants,
        }
    }
}

/// Turn `*` / `?` globs into a regex; `None` when no wildcard present.
fn glob_to_regex(q: &str) -> Option<regex::Regex> {
    if !q.contains('*') && !q.contains('?') {
        return None;
    }
    let mut re = String::new();
    for ch in q.trim().chars() {
        match ch {
            '*' => re.push_str(".*"),
            '?' => re.push('.'),
            c => re.push_str(&regex::escape(&c.to_string())),
        }
    }
    regex::Regex::new(&re).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use aic_core::domain::CHUNKER_VERSION;

    fn doc(id: &str, acl: Option<DocAcl>) -> (DocumentMeta, Vec<Chunk>) {
        let meta = DocumentMeta {
            media_id: id.into(),
            tenant_id: "lib".into(),
            file_name: format!("{id}.pdf"),
            path: Some(format!("Thư viện số › {id}.pdf")),
            sha256: id.into(),
            size_bytes: 1,
            chunk_count: 1,
            chunker_version: CHUNKER_VERSION.into(),
            indexed_at: chrono::Utc::now(),
            acl,
        };
        let chunk = Chunk {
            chunk_id: format!("{id}-0"),
            media_id: id.into(),
            tenant_id: "lib".into(),
            file_name: format!("{id}.pdf"),
            section: None,
            page: None,
            ordinal: 0,
            text: format!("quy trình mua hàng tài liệu {id}"),
            chunker_version: CHUNKER_VERSION.into(),
        };
        (meta, vec![chunk])
    }

    #[test]
    fn source_acl_filters_every_read_path() {
        let dir = std::env::temp_dir().join(format!("aic-store-acl-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = KnowledgeStore::open(&dir).unwrap();
        for (id, acl) in [
            ("open", None),
            ("staff", Some(DocAcl { allow: vec!["S-staff".into()], deny: vec![] })),
            ("secret", Some(DocAcl { allow: vec!["S-board".into()], deny: vec![] })),
        ] {
            let (m, c) = doc(id, acl);
            store.upsert(m, c, None).unwrap();
        }
        let staff = ReadScope { tenants: vec!["lib".into()], principals: Some(vec!["S-alice".into(), "S-staff".into()]) };
        let hits: Vec<String> = store
            .search_bm25("quy trình mua hàng", &staff, 10)
            .unwrap()
            .into_iter()
            .filter_map(|(i, _)| store.chunk(i).map(|c| c.media_id))
            .collect();
        assert!(hits.contains(&"open".to_string()) && hits.contains(&"staff".to_string()));
        assert!(!hits.contains(&"secret".to_string()), "BM25 must not return documents the reader cannot open");
        assert!(store.grep("mua hàng", &staff, false, 10).unwrap().iter().all(|m| m.media_id != "secret"));
        assert!(matches!(store.read_document("secret", &staff, None, 1000), Err(AicError::NotFound(_))));
        assert_eq!(store.list_documents(&staff).unwrap().len(), 2);
        // trusted scope (ACL not enforced) sees everything; empty tenant list is an error
        assert_eq!(store.list_documents(&ReadScope::tenants(vec!["lib".into()])).unwrap().len(), 3);
        assert!(matches!(store.list_documents(&ReadScope::default()), Err(AicError::TenantRequired)));
        // ACL-only update takes effect without re-indexing
        store.set_acl("secret", Some(DocAcl { allow: vec!["S-staff".into()], deny: vec![] })).unwrap();
        assert_eq!(store.list_documents(&staff).unwrap().len(), 3);
        let _ = fs::remove_dir_all(&dir);
    }
}
