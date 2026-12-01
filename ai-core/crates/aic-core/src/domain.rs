//! Domain model shared by ingestion, retrieval, the agent and transports.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Version tag stored on every chunk so re-chunking never mixes vector spaces.
pub const CHUNKER_VERSION: &str = "v1-structure";

/// One indexed source document (a file from a department or the digital library).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentMeta {
    pub media_id: String,
    pub tenant_id: String,
    pub file_name: String,
    /// Breadcrumb path, e.g. `ISO › Mua hàng › QT-07.pdf` (digital library).
    #[serde(default)]
    pub path: Option<String>,
    pub sha256: String,
    pub size_bytes: u64,
    pub chunk_count: usize,
    pub chunker_version: String,
    pub indexed_at: DateTime<Utc>,
}

/// A retrievable unit of text.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chunk {
    pub chunk_id: String,
    pub media_id: String,
    pub tenant_id: String,
    pub file_name: String,
    /// Heading breadcrumb inside the document: `Chương II › Điều 5`.
    #[serde(default)]
    pub section: Option<String>,
    #[serde(default)]
    pub page: Option<u32>,
    pub ordinal: usize,
    pub text: String,
    pub chunker_version: String,
}

/// Lifecycle of an ingest job (mirrors table `file_embeddings`).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum IngestState {
    Pending,
    Processing,
    Done,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestStatus {
    pub media_id: String,
    pub tenant_id: String,
    pub file_name: String,
    pub state: IngestState,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub chunk_count: usize,
    pub attempts: u32,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
}

impl Role {
    pub fn as_str(&self) -> &'static str {
        match self {
            Role::System => "system",
            Role::User => "user",
            Role::Assistant => "assistant",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: Role,
    pub content: String,
}

impl ChatMessage {
    pub fn system(c: impl Into<String>) -> Self {
        Self { role: Role::System, content: c.into() }
    }
    pub fn user(c: impl Into<String>) -> Self {
        Self { role: Role::User, content: c.into() }
    }
    pub fn assistant(c: impl Into<String>) -> Self {
        Self { role: Role::Assistant, content: c.into() }
    }
}

/// A citation the answer may reference as `[D1]`, `[D2]` …
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SourceRef {
    /// `D1`, `D2`, …
    pub source_id: String,
    pub media_id: String,
    pub tenant_id: String,
    pub file_name: String,
    #[serde(default)]
    pub section: Option<String>,
    #[serde(default)]
    pub page: Option<u32>,
    pub snippet: String,
    pub score: f32,
}

impl SourceRef {
    /// Human label: `QT-07.pdf › Điều 5 › tr.3`
    pub fn label(&self) -> String {
        let mut s = self.file_name.clone();
        if let Some(sec) = &self.section {
            s.push_str(" › ");
            s.push_str(sec);
        }
        if let Some(p) = self.page {
            s.push_str(&format!(" › tr.{p}"));
        }
        s
    }
}

/// Token accounting for one turn.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct Usage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
}

impl Usage {
    pub fn add(&mut self, other: Usage) {
        self.prompt_tokens += other.prompt_tokens;
        self.completion_tokens += other.completion_tokens;
    }
    pub fn total(&self) -> u64 {
        self.prompt_tokens + self.completion_tokens
    }
}
