use aic_core::AicResult;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteFile {
    /// Path relative to the library root, `/`-separated (becomes the breadcrumb).
    pub path: String,
    pub size: u64,
    /// Change marker (mtime+size or content hash).
    pub etag: String,
}

#[async_trait]
pub trait SourceConnector: Send + Sync {
    async fn list(&self) -> AicResult<Vec<RemoteFile>>;
    async fn fetch(&self, file: &RemoteFile) -> AicResult<Vec<u8>>;
}
