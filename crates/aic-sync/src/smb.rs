//! SMB share connector. Not implemented yet (first version: a mounted UNC path read via std::fs).

use aic_core::{AicError, AicResult};
use async_trait::async_trait;

use crate::source::{RemoteFile, SourceConnector};

pub struct SmbConnector {
    pub root: String,
}

#[async_trait]
impl SourceConnector for SmbConnector {
    async fn list(&self) -> AicResult<Vec<RemoteFile>> {
        Err(AicError::Config(format!("SMB connector for {} is not implemented yet (timeline B3)", self.root)))
    }
    async fn fetch(&self, file: &RemoteFile) -> AicResult<Vec<u8>> {
        Err(AicError::Config(format!("SMB fetch of {} is not implemented yet (timeline B3)", file.path)))
    }
}
