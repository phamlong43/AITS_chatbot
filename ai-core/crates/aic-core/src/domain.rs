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
    /// Source-system read permissions (digital library NTFS ACL), `None` = governed by tenant only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acl: Option<DocAcl>,
}

/// Read permissions copied from the source file: Windows SIDs of users/groups allowed / denied read.
/// A reader may see the document iff one of their SIDs is in `allow` and none is in `deny`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocAcl {
    pub allow: Vec<String>,
    #[serde(default)]
    pub deny: Vec<String>,
}

/// What a reader may see — resolved per request, fail-closed:
/// * `tenants`    — departments/knowledge bases (never empty for a real search),
/// * `principals` — the reader's Windows SIDs (user + groups) for source ACLs;
///   `None` = source ACLs not enforced (trusted contexts only: CLI, break-glass admin, dev mode).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadScope {
    pub tenants: Vec<String>,
    #[serde(default)]
    pub principals: Option<Vec<String>>,
}

impl ReadScope {
    /// Tenant-only scope (source ACLs not enforced).
    pub fn tenants(tenants: Vec<String>) -> Self {
        Self { tenants, principals: None }
    }

    pub fn has_tenants(&self) -> bool {
        self.tenants.iter().any(|t| !t.trim().is_empty())
    }

    /// Pre-computed sets for hot loops (one per search).
    pub fn filter(&self) -> ScopeFilter {
        ScopeFilter {
            tenants: self.tenants.iter().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect(),
            principals: self.principals.as_ref().map(|p| p.iter().cloned().collect()),
        }
    }
}

pub struct ScopeFilter {
    tenants: std::collections::HashSet<String>,
    principals: Option<std::collections::HashSet<String>>,
}

impl ScopeFilter {
    pub fn is_empty(&self) -> bool {
        self.tenants.is_empty()
    }

    pub fn tenant_ok(&self, tenant: &str) -> bool {
        self.tenants.contains(tenant)
    }

    /// Readable iff the document has no source ACL, ACLs are not enforced for this reader, or one of the
    /// reader's SIDs is allowed and none is denied.
    pub fn acl_ok(&self, acl: Option<&DocAcl>) -> bool {
        match (acl, &self.principals) {
            (None, _) | (Some(_), None) => true,
            (Some(a), Some(p)) => a.allow.iter().any(|s| p.contains(s)) && !a.deny.iter().any(|s| p.contains(s)),
        }
    }

    pub fn can_read(&self, doc: &DocumentMeta) -> bool {
        self.tenant_ok(&doc.tenant_id) && self.acl_ok(doc.acl.as_ref())
    }
}

#[cfg(test)]
mod scope_tests {
    use super::*;

    fn doc(tenant: &str, acl: Option<DocAcl>) -> DocumentMeta {
        DocumentMeta {
            media_id: "m".into(),
            tenant_id: tenant.into(),
            file_name: "f".into(),
            path: None,
            sha256: String::new(),
            size_bytes: 0,
            chunk_count: 0,
            chunker_version: CHUNKER_VERSION.into(),
            indexed_at: chrono::Utc::now(),
            acl,
        }
    }

    #[test]
    fn acl_allow_deny_and_tenant() {
        let acl = Some(DocAcl { allow: vec!["S-G-staff".into()], deny: vec!["S-U-bob".into()] });
        let alice = ReadScope { tenants: vec!["lib".into()], principals: Some(vec!["S-U-alice".into(), "S-G-staff".into()]) }.filter();
        let bob = ReadScope { tenants: vec!["lib".into()], principals: Some(vec!["S-U-bob".into(), "S-G-staff".into()]) }.filter();
        let guest = ReadScope { tenants: vec!["lib".into()], principals: Some(vec![]) }.filter();
        let trusted = ReadScope::tenants(vec!["lib".into()]).filter();
        assert!(alice.can_read(&doc("lib", acl.clone())));
        assert!(!bob.can_read(&doc("lib", acl.clone())), "deny wins");
        assert!(!guest.can_read(&doc("lib", acl.clone())), "no SIDs ⇒ only ACL-less docs");
        assert!(guest.can_read(&doc("lib", None)));
        assert!(trusted.can_read(&doc("lib", acl.clone())), "ACL not enforced");
        assert!(!alice.can_read(&doc("other", None)), "tenant filter always applies");
    }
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
