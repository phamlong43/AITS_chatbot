use aic_core::{AicError, AicResult};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

#[async_trait]
pub trait WebSearch: Send + Sync {
    async fn search(&self, query: &str, limit: usize) -> AicResult<Vec<SearchResult>>;
}

/// Default: web search disabled.
pub struct Disabled;

#[async_trait]
impl WebSearch for Disabled {
    async fn search(&self, _query: &str, _limit: usize) -> AicResult<Vec<SearchResult>> {
        Err(AicError::Config("web_search is disabled (WEB_TOOLS_ENABLED=false)".into()))
    }
}
