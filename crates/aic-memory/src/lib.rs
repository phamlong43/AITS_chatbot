//! `aic-memory` — long-term, per-user memory (timeline B9.2x). Status: scaffold.

pub mod extract;

use aic_core::AicResult;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryScope {
    /// Survives across sessions.
    User,
    /// Only for the current conversation.
    Session,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryItem {
    pub id: String,
    pub user_id: String,
    pub scope: MemoryScope,
    pub text: String,
    /// RFC 3339 timestamp.
    pub created_at: String,
}

#[async_trait]
pub trait MemoryStore: Send + Sync {
    async fn remember(&self, item: MemoryItem) -> AicResult<()>;
    async fn recall(&self, user_id: &str, query: &str, k: usize) -> AicResult<Vec<MemoryItem>>;
    async fn forget(&self, user_id: &str, id: &str) -> AicResult<bool>;
}

/// Default: memory off — remembers nothing, recalls nothing.
pub struct Disabled;

#[async_trait]
impl MemoryStore for Disabled {
    async fn remember(&self, _item: MemoryItem) -> AicResult<()> {
        Ok(())
    }
    async fn recall(&self, _user_id: &str, _query: &str, _k: usize) -> AicResult<Vec<MemoryItem>> {
        Ok(Vec::new())
    }
    async fn forget(&self, _user_id: &str, _id: &str) -> AicResult<bool> {
        Ok(false)
    }
}
