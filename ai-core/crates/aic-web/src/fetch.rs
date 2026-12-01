use aic_core::AicResult;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FetchedPage {
    pub url: String,
    pub title: String,
    /// Readable text extracted from the page, truncated to the configured limit.
    pub text: String,
}

#[async_trait]
pub trait WebFetch: Send + Sync {
    async fn fetch(&self, url: &str) -> AicResult<FetchedPage>;
}
