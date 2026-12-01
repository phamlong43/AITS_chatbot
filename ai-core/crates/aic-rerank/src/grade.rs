//! Context grading and query refinement (timeline B8.3).

use aic_core::AicResult;
use async_trait::async_trait;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grade {
    /// Context answers the question — generate.
    Relevant,
    /// Partly relevant — generate, consider one refine round.
    Partial,
    /// Off-topic — rewrite the query and search again (or refuse).
    Irrelevant,
}

#[async_trait]
pub trait Grader: Send + Sync {
    async fn grade(&self, question: &str, context: &str) -> AicResult<Grade>;
    /// Rewrite the query for a second retrieval round.
    async fn refine(&self, question: &str, context: &str) -> AicResult<String>;
}
