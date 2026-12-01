use aic_core::AicResult;
use async_trait::async_trait;

/// Decides what (if anything) from a finished turn is worth remembering.
#[async_trait]
pub trait MemoryExtractor: Send + Sync {
    async fn extract(&self, user_message: &str, assistant_answer: &str) -> AicResult<Vec<String>>;
}
