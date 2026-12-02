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

/// Dense vector quantised to int8 with one scale (L2-normalised input ⇒ cosine ≈ int dot × scales).
/// 1024-d BGE-M3 vector: 1 KiB instead of 4 KiB — keeps ~1M chunks within ~1 GiB of RAM.
#[derive(Debug, Clone, PartialEq)]
pub struct QVector {
    pub scale: f32,
    pub data: Box<[i8]>,
}

impl QVector {
    pub fn quantize(v: &[f32]) -> Self {
        let max = v.iter().fold(0f32, |m, x| m.max(x.abs()));
        let scale = if max > 0.0 { max / 127.0 } else { 1.0 };
        Self { scale, data: v.iter().map(|x| (x / scale).round().clamp(-127.0, 127.0) as i8).collect() }
    }

    pub fn dim(&self) -> usize {
        self.data.len()
    }

    /// Approximate dot product (≈ cosine for normalised vectors).
    pub fn dot(&self, other: &QVector) -> f32 {
        let s: i32 = self.data.iter().zip(other.data.iter()).map(|(a, b)| *a as i32 * *b as i32).sum();
        s as f32 * self.scale * other.scale
    }
}

/// JSONL form: `"<scale>:<base64 of the i8 bytes>"`.
mod qv_serde {
    use base64::Engine;
    use serde::{Deserialize, Deserializer, Serializer};

    use super::QVector;

    pub fn serialize<S: Serializer>(v: &Option<QVector>, s: S) -> Result<S::Ok, S::Error> {
        match v {
            None => s.serialize_none(),
            Some(q) => {
                let bytes: Vec<u8> = q.data.iter().map(|b| *b as u8).collect();
                s.serialize_str(&format!("{}:{}", q.scale, base64::engine::general_purpose::STANDARD.encode(bytes)))
            }
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<QVector>, D::Error> {
        let Some(raw) = Option::<String>::deserialize(d)? else { return Ok(None) };
        let (scale, b64) = raw.split_once(':').ok_or_else(|| serde::de::Error::custom("qv: missing ':'"))?;
        let scale: f32 = scale.parse().map_err(serde::de::Error::custom)?;
        let bytes = base64::engine::general_purpose::STANDARD.decode(b64).map_err(serde::de::Error::custom)?;
        Ok(Some(QVector { scale, data: bytes.into_iter().map(|b| b as i8).collect() }))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredChunk {
    #[serde(flatten)]
    pub chunk: Chunk,
    /// int8 copy kept in RAM for the candidate pass.
    #[serde(default, rename = "qv", skip_serializing_if = "Option::is_none", with = "qv_serde")]
    pub qvector: Option<QVector>,
    /// Row of the exact float32 vector in the on-disk vector file (`vectors-*.f32`).
    #[serde(default, rename = "fr", skip_serializing_if = "Option::is_none")]
    f32_row: Option<u32>,
    /// Exact vector not yet written to disk (until the next persist).
    #[serde(skip)]
    pending_f32: Option<Box<[f32]>>,
    /// Legacy float vectors (older index files) — moved to the vector file on load, never written inline.
    #[serde(default, rename = "vector", skip_serializing)]
    legacy_vector: Option<Vec<f32>>,
}

impl StoredChunk {
    fn new(chunk: Chunk, vector: Option<Vec<f32>>) -> Self {
        let mut sc = Self { chunk, qvector: None, f32_row: None, pending_f32: None, legacy_vector: None };
        if let Some(v) = vector {
            sc.set_vector(v);
        }
        sc
    }

    fn set_vector(&mut self, v: Vec<f32>) {
        self.qvector = Some(QVector::quantize(&v));
        self.pending_f32 = Some(v.into_boxed_slice());
        self.f32_row = None;
    }
}

/// On-disk exact vectors: `[b"AICF32\0\0"][dim: u32 LE][rows: u32 LE][rows × dim × f32 LE]`.
/// A new numbered file is written at each persist (a memory-mapped file cannot be replaced on Windows while
/// another process — the server — maps it); `vectors.current` names the live one.
struct VectorFile {
    name: String,
    dim: usize,
    rows: usize,
    map: memmap2::Mmap,
}

const VEC_MAGIC: &[u8; 8] = b"AICF32\0\0";
const VEC_HEADER: usize = 16;

impl VectorFile {
    fn open(dir: &Path) -> Option<Self> {
        let name = fs::read_to_string(dir.join("vectors.current")).ok()?.trim().to_string();
        let file = fs::File::open(dir.join(&name)).ok()?;
        // SAFETY: the file is never modified after it is written (new files get new names).
        let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
        if map.len() < VEC_HEADER || &map[..8] != VEC_MAGIC {
            return None;
        }
        let dim = u32::from_le_bytes(map[8..12].try_into().ok()?) as usize;
        let rows = u32::from_le_bytes(map[12..16].try_into().ok()?) as usize;
        if map.len() < VEC_HEADER + rows * dim * 4 {
            return None;
        }
        Some(Self { name, dim, rows, map })
    }

    fn row(&self, r: u32) -> Option<&[u8]> {
        let r = r as usize;
        (r < self.rows).then(|| &self.map[VEC_HEADER + r * self.dim * 4..VEC_HEADER + (r + 1) * self.dim * 4])
    }

    /// Exact dot product of `q` with row `r`.
    fn dot(&self, r: u32, q: &[f32]) -> Option<f32> {
        if q.len() != self.dim {
            return None;
        }
        let bytes = self.row(r)?;
        Some(bytes.chunks_exact(4).zip(q).map(|(b, x)| f32::from_le_bytes([b[0], b[1], b[2], b[3]]) * x).sum())
    }
}

fn exact_dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[derive(Default)]
struct Inner {
    docs: HashMap<String, DocumentMeta>,
    chunks: Vec<StoredChunk>,
    bm25: Bm25Index,
    /// chunk_id → position (maps vector-index hits back to chunks; valid after `rebuild`).
    pos_by_id: HashMap<String, usize>,
}

impl Inner {
    fn rebuild(&mut self) {
        self.chunks.sort_by(|a, b| (&a.chunk.media_id, a.chunk.ordinal).cmp(&(&b.chunk.media_id, b.chunk.ordinal)));
        let texts: Vec<String> = self.chunks.iter().map(|c| index_text(&c.chunk)).collect();
        self.bm25 = Bm25Index::build(texts.iter().map(|s| s.as_str()));
        self.pos_by_id = self.chunks.iter().enumerate().map(|(i, c)| (c.chunk.chunk_id.clone(), i)).collect();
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

/// One named bucket with a document count (sub-folder or file type).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NamedCount {
    pub name: String,
    pub documents: usize,
}

/// Sync progress of a tenant fed by `aic sync` (from `DATA_DIR/sync/<tenant>.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncStatus {
    pub tenant: String,
    /// Files of supported types the sync has processed so far.
    pub processed: usize,
    pub indexed: usize,
    /// Could not be indexed (mostly scanned PDFs without a text layer ⇒ need OCR).
    pub failed: usize,
    pub last_run: Option<String>,
}

/// Folder-tree view over document paths (`label › folder › … › file`), filtered by the reader's scope.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderInfo {
    /// Resolved folder (`A › B › C`); `None` = everything the reader can see.
    pub folder: Option<String>,
    /// Other folders matching the request equally well (ambiguous name).
    pub candidates: Vec<String>,
    /// Readable documents under the folder, all levels.
    pub documents: usize,
    /// Immediate sub-folders, most documents first.
    pub subfolders: Vec<NamedCount>,
    pub by_type: Vec<NamedCount>,
    /// Documents directly in the folder (first `file_limit`), and how many there are in total.
    pub files: Vec<DocMatch>,
    pub files_direct: usize,
    pub sync: Vec<SyncStatus>,
}

const PATH_SEP: &str = " › ";

/// Folder segments of a document (its path without the file name).
fn folder_of(d: &DocumentMeta) -> Vec<&str> {
    match d.path.as_deref() {
        Some(p) => {
            let mut v: Vec<&str> = p.split(PATH_SEP).collect();
            v.pop();
            v
        }
        None => Vec::new(),
    }
}

/// Folding used for folder-name matching: accent-insensitive, `-`/`_` treated as spaces, spaces collapsed.
fn fold_name(s: &str) -> String {
    fold(&normalize(s)).replace(['-', '_'], " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Split a user folder request (`a/b/c`, `a › b`, `a\b`) into folded parts.
fn query_parts(q: &str) -> Vec<String> {
    q.replace(['\\', '>', '›'], "/").split('/').map(fold_name).filter(|s| !s.is_empty()).collect()
}

/// Score how well the *last* segments of `folder` match `parts` (each part contained in its segment);
/// exact segment equality scores higher. `None` = no match.
fn folder_match_score(folder: &[&str], parts: &[String]) -> Option<usize> {
    if parts.is_empty() || folder.len() < parts.len() {
        return None;
    }
    let tail = &folder[folder.len() - parts.len()..];
    let mut score = 0;
    for (seg, part) in tail.iter().zip(parts) {
        let s = fold_name(seg);
        if s == *part {
            score += 3;
        } else if s.contains(part.as_str()) {
            score += 1;
        } else {
            return None;
        }
    }
    Some(score)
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
    /// Exact float32 vectors on disk (memory-mapped), used to re-score dense candidates.
    vectors: RwLock<Option<VectorFile>>,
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
                let mut sc: StoredChunk = serde_json::from_str(&line)?;
                if let Some(v) = sc.legacy_vector.take() {
                    sc.set_vector(v); // moved to the vector file at the next persist
                }
                inner.chunks.push(sc);
            }
        }
        inner.rebuild();
        let vectors = VectorFile::open(&dir);
        tracing::info!(
            documents = inner.docs.len(),
            chunks = inner.chunks.len(),
            exact_vectors = vectors.as_ref().map(|v| v.rows).unwrap_or(0),
            "knowledge store loaded"
        );
        Ok(Self { dir, inner: RwLock::new(inner), batch: AtomicBool::new(false), vectors: RwLock::new(vectors) })
    }

    /// Re-read from disk (e.g. after the CLI ingested files while the server runs).
    pub fn reload(&self) -> AicResult<()> {
        let fresh = Self::open(self.dir.parent().unwrap_or(&self.dir))?;
        let mut inner = self.inner.write();
        *inner = fresh.inner.into_inner();
        *self.vectors.write() = fresh.vectors.into_inner();
        Ok(())
    }

    /// Write a new exact-vector file holding every vector (pending ones from memory, the rest copied from
    /// the current file) and re-number rows. Returns `(new, old)` file names to switch to *after* the chunk
    /// file referencing the new rows is on disk. `None` when nothing is pending.
    fn write_vectors(&self, inner: &mut Inner) -> AicResult<Option<(String, Option<String>)>> {
        if !inner.chunks.iter().any(|c| c.pending_f32.is_some()) {
            return Ok(None);
        }
        let old = self.vectors.read();
        let dim = inner
            .chunks
            .iter()
            .find_map(|c| c.pending_f32.as_ref().map(|v| v.len()))
            .or(old.as_ref().map(|v| v.dim))
            .unwrap_or(0);
        let name = format!("vectors-{}.f32", chrono::Utc::now().timestamp_millis());
        let tmp = self.dir.join(format!("{name}.tmp"));
        let mut rows: Vec<Option<u32>> = Vec::with_capacity(inner.chunks.len());
        let mut n: u32 = 0;
        {
            let mut f = std::io::BufWriter::with_capacity(1 << 20, fs::File::create(&tmp)?);
            f.write_all(VEC_MAGIC)?;
            f.write_all(&(dim as u32).to_le_bytes())?;
            f.write_all(&0u32.to_le_bytes())?; // row count patched below
            for c in &inner.chunks {
                let written = if let Some(v) = c.pending_f32.as_ref().filter(|v| v.len() == dim) {
                    for x in v.iter() {
                        f.write_all(&x.to_le_bytes())?;
                    }
                    true
                } else if let (Some(r), Some(vf)) = (c.f32_row, old.as_ref().filter(|vf| vf.dim == dim)) {
                    match vf.row(r) {
                        Some(bytes) => {
                            f.write_all(bytes)?;
                            true
                        }
                        None => false,
                    }
                } else {
                    false
                };
                rows.push(written.then(|| {
                    n += 1;
                    n - 1
                }));
            }
            f.flush()?;
            let mut file = f.into_inner().map_err(|e| AicError::Storage(e.to_string()))?;
            use std::io::{Seek, SeekFrom};
            file.seek(SeekFrom::Start(12))?;
            file.write_all(&n.to_le_bytes())?;
            file.sync_all()?;
        }
        let old_name = old.as_ref().map(|v| v.name.clone());
        drop(old);
        fs::rename(&tmp, self.dir.join(&name))?;
        for (c, r) in inner.chunks.iter_mut().zip(rows) {
            c.f32_row = r;
            c.pending_f32 = None;
        }
        Ok(Some((name, old_name)))
    }

    /// Point `vectors.current` at the new file, map it, and remove old files (best effort).
    fn switch_vectors(&self, name: &str, old_name: Option<String>) -> AicResult<()> {
        let cur_tmp = self.dir.join("vectors.current.tmp");
        fs::write(&cur_tmp, name)?;
        fs::rename(cur_tmp, self.dir.join("vectors.current"))?;
        *self.vectors.write() = VectorFile::open(&self.dir);
        // older files: best effort (another process may still map one — it is removed on a later persist)
        if let Ok(entries) = fs::read_dir(&self.dir) {
            for e in entries.flatten() {
                let fname = e.file_name().to_string_lossy().to_string();
                if fname.starts_with("vectors-") && fname.ends_with(".f32") && fname != name && Some(&fname) != old_name.as_ref() {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
        if let Some(o) = old_name {
            let _ = fs::remove_file(self.dir.join(o));
        }
        Ok(())
    }

    fn persist(&self, inner: &mut Inner) -> AicResult<()> {
        let switch = self.write_vectors(inner)?;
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
        if let Some((name, old)) = switch {
            self.switch_vectors(&name, old)?;
        }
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
            inner.chunks.push(StoredChunk::new(chunk, vector));
        }
        inner.docs.insert(media_id, meta);
        if self.batch.load(Ordering::Relaxed) {
            return Ok(());
        }
        inner.rebuild();
        self.persist(&mut inner)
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
            self.persist(&mut inner)?;
        }
        Ok(true)
    }

    /// Enter bulk mode: writes stay in memory (search index is not refreshed) until `flush`/`end_batch`.
    pub fn begin_batch(&self) {
        self.batch.store(true, Ordering::Relaxed);
    }

    /// Persist the current state to disk without rebuilding the search index (checkpoint in bulk mode).
    pub fn flush(&self) -> AicResult<()> {
        let mut inner = self.inner.write();
        self.persist(&mut inner)
    }

    /// Leave bulk mode: rebuild the search index once and persist.
    pub fn end_batch(&self) -> AicResult<()> {
        self.batch.store(false, Ordering::Relaxed);
        let mut inner = self.inner.write();
        inner.rebuild();
        self.persist(&mut inner)
    }

    pub fn delete(&self, media_id: &str) -> AicResult<bool> {
        let mut inner = self.inner.write();
        let existed = inner.docs.remove(media_id).is_some();
        inner.chunks.retain(|c| c.chunk.media_id != media_id);
        if !self.batch.load(Ordering::Relaxed) {
            inner.rebuild();
            self.persist(&mut inner)?;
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
        self.inner.read().chunks.iter().any(|c| c.qvector.is_some())
    }

    /// Positions of chunks without a vector (optionally one tenant). Positions are stable while nothing
    /// else writes the store (bulk mode, single writer — see `aic embed`).
    pub fn missing_vector_positions(&self, tenant: Option<&str>) -> Vec<usize> {
        let inner = self.inner.read();
        inner
            .chunks
            .iter()
            .enumerate()
            .filter(|(_, c)| c.qvector.is_none() && tenant.is_none_or(|t| c.chunk.tenant_id == t))
            .map(|(i, _)| i)
            .collect()
    }

    /// `(chunk_id, text to embed)` for the given positions.
    pub fn embed_inputs(&self, positions: &[usize]) -> Vec<(String, String)> {
        let inner = self.inner.read();
        positions
            .iter()
            .filter_map(|&i| inner.chunks.get(i).map(|c| (c.chunk.chunk_id.clone(), index_text(&c.chunk))))
            .collect()
    }

    /// Attach vectors at positions, checking the chunk id still matches (re-embedding without re-chunking).
    /// Returns how many were set. Respects bulk mode (no persist until `flush`/`end_batch`).
    pub fn set_vectors_at(&self, items: Vec<(usize, String, Vec<f32>)>) -> AicResult<usize> {
        let mut inner = self.inner.write();
        let mut n = 0;
        for (i, chunk_id, v) in items {
            if let Some(c) = inner.chunks.get_mut(i) {
                if c.chunk.chunk_id == chunk_id {
                    c.set_vector(v);
                    n += 1;
                }
            }
        }
        if n > 0 && !self.batch.load(Ordering::Relaxed) {
            self.persist(&mut inner)?;
        }
        Ok(n)
    }

    pub fn search_bm25(&self, query: &str, scope: &ReadScope, k: usize) -> AicResult<Vec<(usize, f32)>> {
        let f = compile(scope)?;
        let inner = self.inner.read();
        Ok(inner.bm25.search(query, k, |i| inner.chunk_visible(i, &f)))
    }

    /// Dense search, two passes:
    /// 1. int8 candidates over every visible chunk (scope = tenant + ACL applied before ranking),
    /// 2. exact float32 cosine re-scoring of the candidates (vector file / pending vectors) ⇒ final ranking
    ///    uses full-precision scores. Pool = 25 × k (≥ 200) so quantisation does not drop true neighbours.
    pub fn search_dense(&self, qvec: &[f32], scope: &ReadScope, k: usize) -> AicResult<Vec<(usize, f32)>> {
        let f = compile(scope)?;
        let q = QVector::quantize(qvec);
        let inner = self.inner.read();
        let mut cand: Vec<(usize, f32)> = inner
            .chunks
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                let d = c.qvector.as_ref()?;
                if d.dim() != q.dim() || !inner.chunk_visible(i, &f) {
                    return None;
                }
                Some((i, d.dot(&q)))
            })
            .collect();
        let by_score = |a: &(usize, f32), b: &(usize, f32)| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal);
        let pool = (k * 25).max(200);
        if cand.len() > pool {
            cand.select_nth_unstable_by(pool - 1, by_score);
            cand.truncate(pool);
        }
        let vf = self.vectors.read();
        for (i, score) in cand.iter_mut() {
            let c = &inner.chunks[*i];
            let exact = match (&c.pending_f32, c.f32_row, vf.as_ref()) {
                (Some(p), _, _) if p.len() == qvec.len() => Some(exact_dot(p, qvec)),
                (_, Some(r), Some(file)) => file.dot(r, qvec),
                _ => None,
            };
            if let Some(e) = exact {
                *score = e;
            }
        }
        cand.sort_by(by_score);
        cand.truncate(k);
        Ok(cand)
    }

    /// Map external hits `(chunk_id, score)` (e.g. from Qdrant) to positions, re-checking the scope locally
    /// (defence in depth — the vector index already filtered tenant + ACL).
    pub fn hits_to_positions(&self, hits: Vec<(String, f32)>, scope: &ReadScope) -> AicResult<Vec<(usize, f32)>> {
        let f = compile(scope)?;
        let inner = self.inner.read();
        Ok(hits
            .into_iter()
            .filter_map(|(id, s)| inner.pos_by_id.get(&id).copied().filter(|i| inner.chunk_visible(*i, &f)).map(|i| (i, s)))
            .collect())
    }

    /// `(chunk_id, media_id, tenant_id, text to embed, acl)` for every chunk of a tenant — export for the
    /// DGX-side embedding job (`aic export-chunks`).
    pub fn export_chunks(&self, tenant: Option<&str>, mut each: impl FnMut(&Chunk, String, Option<&DocAcl>) -> std::io::Result<()>) -> AicResult<usize> {
        let inner = self.inner.read();
        let mut n = 0;
        for c in inner.chunks.iter().filter(|c| tenant.is_none_or(|t| c.chunk.tenant_id == t)) {
            let acl = inner.docs.get(&c.chunk.media_id).and_then(|d| d.acl.as_ref());
            each(&c.chunk, index_text(&c.chunk), acl)?;
            n += 1;
        }
        Ok(n)
    }

    /// Best chunk of one document for `query` (BM25 inside the document), or its first readable chunk when
    /// no query term occurs in it. Used to turn a file-name match into a passage.
    pub fn best_chunk_in_doc(&self, query: &str, media_id: &str, scope: &ReadScope) -> AicResult<Option<usize>> {
        let f = compile(scope)?;
        let inner = self.inner.read();
        let hit = inner.bm25.search(query, 1, |i| inner.chunks[i].chunk.media_id == media_id && inner.chunk_visible(i, &f));
        if let Some((i, _)) = hit.first() {
            return Ok(Some(*i));
        }
        Ok(inner.chunks.iter().position(|c| c.chunk.media_id == media_id).filter(|i| inner.chunk_visible(*i, &f)))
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

    /// Folder-tree statistics and listing (counts are ACL-filtered — readers only count what they may open).
    /// `folder` is matched loosely against the tail of folder paths (accent-insensitive, partial names).
    pub fn browse(&self, scope: &ReadScope, folder: Option<&str>, file_limit: usize) -> AicResult<FolderInfo> {
        let f = compile(scope)?;
        let inner = self.inner.read();
        let readable: Vec<&DocumentMeta> = inner.docs.values().filter(|d| f.can_read(d)).collect();

        // resolve the requested folder
        let parts = folder.map(query_parts).unwrap_or_default();
        let (target, candidates): (Vec<String>, Vec<String>) = if parts.is_empty() {
            (Vec::new(), Vec::new())
        } else {
            // match the whole request; if nothing matches, drop leading parts one by one
            // (users often prefix a knowledge-base name or a level that is not a real folder)
            let mut scored: HashMap<Vec<&str>, usize> = HashMap::new();
            for skip in 0..parts.len() {
                let tail_parts = &parts[skip..];
                for d in &readable {
                    let segs = folder_of(d);
                    for depth in 1..=segs.len() {
                        let prefix = &segs[..depth];
                        if scored.contains_key(prefix) {
                            continue;
                        }
                        if let Some(s) = folder_match_score(prefix, tail_parts) {
                            scored.insert(prefix.to_vec(), s);
                        }
                    }
                }
                if !scored.is_empty() {
                    break;
                }
            }
            let best = scored.values().copied().max();
            let mut top: Vec<Vec<&str>> = scored.into_iter().filter(|(_, s)| Some(*s) == best).map(|(k, _)| k).collect();
            // shallowest first, then alphabetical
            top.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
            match top.first() {
                None => {
                    // not found: `folder: None` + zero counts (never echo the request as if it existed)
                    return Ok(FolderInfo {
                        folder: None,
                        candidates: vec![],
                        documents: 0,
                        subfolders: vec![],
                        by_type: vec![],
                        files: vec![],
                        files_direct: 0,
                        sync: vec![],
                    })
                }
                Some(t) => (
                    t.iter().map(|s| s.to_string()).collect(),
                    top.iter().skip(1).take(10).map(|p| p.join(PATH_SEP)).collect(),
                ),
            }
        };

        let mut documents = 0usize;
        let mut sub: HashMap<String, usize> = HashMap::new();
        let mut types: HashMap<String, usize> = HashMap::new();
        let mut direct: Vec<&DocumentMeta> = Vec::new();
        for d in &readable {
            let segs = folder_of(d);
            if segs.len() < target.len() || segs[..target.len()].iter().zip(&target).any(|(a, b)| a != b) {
                continue;
            }
            documents += 1;
            let ext = d.file_name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_else(|| "(không đuôi)".into());
            *types.entry(ext).or_default() += 1;
            match segs.get(target.len()) {
                Some(child) => *sub.entry(child.to_string()).or_default() += 1,
                None => direct.push(d),
            }
        }
        let sorted = |m: HashMap<String, usize>| {
            let mut v: Vec<NamedCount> = m.into_iter().map(|(name, documents)| NamedCount { name, documents }).collect();
            v.sort_by(|a, b| b.documents.cmp(&a.documents).then_with(|| a.name.cmp(&b.name)));
            v
        };
        direct.sort_by(|a, b| a.file_name.cmp(&b.file_name));
        let files_direct = direct.len();
        let files = direct
            .into_iter()
            .take(file_limit)
            .map(|d| DocMatch {
                media_id: d.media_id.clone(),
                tenant_id: d.tenant_id.clone(),
                file_name: d.file_name.clone(),
                path: d.path.clone(),
                chunk_count: d.chunk_count,
                score: 1.0,
            })
            .collect();
        drop(inner);
        Ok(FolderInfo {
            folder: (!target.is_empty()).then(|| target.join(PATH_SEP)),
            candidates,
            documents,
            subfolders: sorted(sub),
            by_type: sorted(types),
            files,
            files_direct,
            sync: self.sync_status(&scope.tenants),
        })
    }

    /// Progress of `aic sync` for the given tenants (manifest next to the index: `DATA_DIR/sync/<tenant>.json`).
    pub fn sync_status(&self, tenants: &[String]) -> Vec<SyncStatus> {
        let Some(sync_dir) = self.dir.parent().map(|p| p.join("sync")) else { return vec![] };
        let mut out = Vec::new();
        for t in tenants {
            let Ok(bytes) = fs::read(sync_dir.join(format!("{t}.json"))) else { continue };
            let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) else { continue };
            let files = v.get("files").and_then(|f| f.as_object());
            let (mut indexed, mut failed) = (0, 0);
            for e in files.into_iter().flat_map(|m| m.values()) {
                match e.get("state").and_then(|s| s.as_str()) {
                    Some("indexed") => indexed += 1,
                    Some("failed") => failed += 1,
                    _ => {}
                }
            }
            out.push(SyncStatus {
                tenant: t.clone(),
                processed: indexed + failed,
                indexed,
                failed,
                last_run: v.get("last_run").and_then(|s| s.as_str()).map(String::from),
            });
        }
        out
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
            chunks_with_vectors: inner.chunks.iter().filter(|c| c.qvector.is_some()).count(),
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

    fn lib_doc(id: &str, path: &str, acl: Option<DocAcl>) -> (DocumentMeta, Vec<Chunk>) {
        let (mut m, c) = doc(id, acl);
        m.file_name = path.rsplit(" › ").next().unwrap().to_string();
        m.path = Some(path.to_string());
        (m, c)
    }

    #[test]
    fn browse_counts_folders_with_loose_names_and_acl() {
        let dir = std::env::temp_dir().join(format!("aic-store-browse-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = KnowledgeStore::open(&dir).unwrap();
        let secret = Some(DocAcl { allow: vec!["S-board".into()], deny: vec![] });
        for (id, path, acl) in [
            ("a", "TVS › 3. HE THONG ISO › Quy trình › QT-01.pdf", None),
            ("b", "TVS › 3. HE THONG ISO › Quy trình › QT-02.docx", None),
            ("c", "TVS › 3. HE THONG ISO › Biểu mẫu › BM-01.xlsx", None),
            ("d", "TVS › 3. HE THONG ISO › Sổ tay.pdf", None),
            ("e", "TVS › 2. VAN BAN › Quy trình › QD-01.pdf", secret.clone()),
        ] {
            let (m, c) = lib_doc(id, path, acl);
            store.upsert(m, c, None).unwrap();
        }
        let staff = ReadScope { tenants: vec!["lib".into()], principals: Some(vec!["S-staff".into()]) };

        let all = store.browse(&staff, None, 10).unwrap();
        assert_eq!(all.documents, 4, "the restricted document is not counted");
        assert_eq!(all.subfolders[0].name, "TVS");

        let iso = store.browse(&staff, Some("he thong iso"), 10).unwrap();
        assert_eq!(iso.folder.as_deref(), Some("TVS › 3. HE THONG ISO"));
        assert_eq!(iso.documents, 4);
        assert_eq!(iso.subfolders.iter().map(|c| (c.name.as_str(), c.documents)).collect::<Vec<_>>(), vec![("Quy trình", 2), ("Biểu mẫu", 1)]);
        assert_eq!(iso.files_direct, 1);
        assert!(iso.by_type.iter().any(|t| t.name == "pdf" && t.documents == 2));

        let qt = store.browse(&staff, Some("ISO/quy trinh"), 10).unwrap();
        assert_eq!(qt.folder.as_deref(), Some("TVS › 3. HE THONG ISO › Quy trình"));
        assert_eq!(qt.documents, 2);

        // "quy trinh" alone is ambiguous: the other match is reported as a candidate (only if readable)
        let amb = store.browse(&ReadScope::tenants(vec!["lib".into()]), Some("quy trình"), 10).unwrap();
        assert_eq!(amb.candidates.len(), 1);
        assert_eq!(store.browse(&staff, Some("quy trình"), 10).unwrap().candidates.len(), 0);

        // leading part that is not a folder (e.g. a tenant id) is dropped; hyphens behave like spaces
        let pre = store.browse(&staff, Some("thu-vien-so/he-thong-iso/quy trinh"), 10).unwrap();
        assert_eq!(pre.folder.as_deref(), Some("TVS › 3. HE THONG ISO › Quy trình"));
        // a miss reports no folder at all (never the requested name)
        let miss = store.browse(&staff, Some("khong ton tai"), 10).unwrap();
        assert!(miss.folder.is_none() && miss.documents == 0);
        let _ = fs::remove_dir_all(&dir);
    }

    fn unit(seed: u32) -> Vec<f32> {
        // deterministic pseudo-random unit vector (1024-d like BGE-M3)
        let mut x = seed.wrapping_mul(2654435761).max(1);
        let v: Vec<f32> = (0..1024)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x as f32 / u32::MAX as f32) - 0.5
            })
            .collect();
        let n = v.iter().map(|a| a * a).sum::<f32>().sqrt();
        v.into_iter().map(|a| a / n).collect()
    }

    #[test]
    fn int8_vectors_keep_cosine_and_roundtrip_jsonl() {
        let (a, b) = (unit(1), unit(2));
        let exact: f32 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
        let approx = QVector::quantize(&a).dot(&QVector::quantize(&b));
        assert!((exact - approx).abs() < 0.01, "cosine {exact} vs int8 {approx}");
        assert!((QVector::quantize(&a).dot(&QVector::quantize(&a)) - 1.0).abs() < 0.01);

        let (meta, chunks) = doc("v", None);
        let sc = StoredChunk::new(chunks[0].clone(), Some(a.clone()));
        let line = serde_json::to_string(&sc).unwrap();
        assert!(line.contains("\"qv\":") && !line.contains("\"vector\""), "stored as compact int8 only");
        let back: StoredChunk = serde_json::from_str(&line).unwrap();
        assert_eq!(back.qvector, sc.qvector);
        // legacy float vectors are still readable
        let legacy = format!("{{\"chunk_id\":\"x\",\"media_id\":\"v\",\"tenant_id\":\"lib\",\"file_name\":\"f\",\"ordinal\":0,\"text\":\"t\",\"chunker_version\":\"{}\",\"vector\":[0.6,0.8]}}", meta.chunker_version);
        let old: StoredChunk = serde_json::from_str(&legacy).unwrap();
        assert_eq!(old.legacy_vector.as_deref(), Some(&[0.6, 0.8][..]));
    }

    #[test]
    fn dense_search_ranks_and_respects_acl() {
        let dir = std::env::temp_dir().join(format!("aic-store-dense-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = KnowledgeStore::open(&dir).unwrap();
        for (id, seed, acl) in [("near", 7u32, None), ("far", 99, None), ("secret", 7, Some(DocAcl { allow: vec!["S-board".into()], deny: vec![] }))] {
            let (m, c) = doc(id, acl);
            store.upsert(m, c, Some(vec![unit(seed)])).unwrap();
        }
        let staff = ReadScope { tenants: vec!["lib".into()], principals: Some(vec!["S-staff".into()]) };
        let hits = store.search_dense(&unit(7), &staff, 2).unwrap();
        let ids: Vec<String> = hits.iter().filter_map(|(i, _)| store.chunk(*i).map(|c| c.media_id)).collect();
        assert_eq!(ids[0], "near");
        assert!(!ids.contains(&"secret".to_string()));
        // missing → embed → none missing
        let (m, c) = doc("novec", None);
        store.upsert(m, c, None).unwrap();
        let pos = store.missing_vector_positions(Some("lib"));
        assert_eq!(pos.len(), 1);
        let inputs = store.embed_inputs(&pos);
        assert_eq!(store.set_vectors_at(vec![(pos[0], inputs[0].0.clone(), unit(3))]).unwrap(), 1);
        assert!(store.missing_vector_positions(None).is_empty());

        // exact float32 re-scoring survives a reopen (vectors live in the memory-mapped vector file)
        drop(store);
        let store = KnowledgeStore::open(&dir).unwrap();
        let q = unit(7);
        let hits = store.search_dense(&q, &ReadScope::tenants(vec!["lib".into()]), 3).unwrap();
        let near = hits.iter().find(|(i, _)| store.chunk(*i).unwrap().media_id == "near").unwrap();
        let far = hits.iter().find(|(i, _)| store.chunk(*i).unwrap().media_id == "far").unwrap();
        assert!((near.1 - 1.0).abs() < 1e-5, "exact cosine with itself, got {}", near.1);
        let exact_far: f32 = unit(99).iter().zip(&q).map(|(a, b)| a * b).sum();
        assert!((far.1 - exact_far).abs() < 1e-5, "exact {exact_far} vs {}", far.1);
        let current = fs::read_to_string(dir.join("index").join("vectors.current")).unwrap();
        assert!(dir.join("index").join(current.trim()).exists());
        let _ = fs::remove_dir_all(&dir);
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
