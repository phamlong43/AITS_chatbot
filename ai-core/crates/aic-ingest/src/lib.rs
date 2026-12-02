//! `aic-ingest` — turn raw file bytes into structured text and chunks.
//!
//! * [`loaders`] — per-format extraction (timeline B2.1)
//! * [`chunker`] — heading/article-aware chunking, tables kept whole (B2.2 / B3.16)

pub mod chunker;
pub mod loaders;

pub use chunker::{chunk_document, ChunkerConfig};
pub use loaders::{extract, ExtractedDoc, SheetData};

use sha2::{Digest, Sha256};

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// File extensions accepted by the ingest pipeline.
pub const SUPPORTED_EXTENSIONS: &[&str] =
    &["pdf", "docx", "xlsx", "pptx", "csv", "html", "htm", "md", "markdown", "txt", "json"];

pub fn is_supported(file_name: &str) -> bool {
    let ext = file_name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    // skip Office temp files (~$foo.docx)
    !file_name.starts_with("~$") && SUPPORTED_EXTENSIONS.contains(&ext.as_str())
}
