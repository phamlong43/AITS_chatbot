use aic_core::{AicError, AicResult};
use async_trait::async_trait;

#[async_trait]
pub trait OcrEngine: Send + Sync {
    /// Returns plain text per page.
    async fn recognize(&self, file_name: &str, bytes: &[u8]) -> AicResult<Vec<String>>;
}

/// Default: no OCR — scanned documents are reported as "needs OCR".
pub struct NoOcr;

#[async_trait]
impl OcrEngine for NoOcr {
    async fn recognize(&self, file_name: &str, _bytes: &[u8]) -> AicResult<Vec<String>> {
        Err(AicError::UnsupportedFormat(format!("{file_name}: scanned document needs OCR (not configured)")))
    }
}
