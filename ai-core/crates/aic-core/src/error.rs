use thiserror::Error;

/// Error type shared across ai-core crates.
#[derive(Debug, Error)]
pub enum AicError {
    #[error("configuration error: {0}")]
    Config(String),

    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    /// Retrieval was attempted without an explicit tenant filter.
    /// RAG never searches the whole store (timeline B5.1 — fail-closed).
    #[error("tenant filter is required for retrieval")]
    TenantRequired,

    #[error("permission denied: {0}")]
    PermissionDenied(String),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("unsupported document type: {0}")]
    UnsupportedFormat(String),

    #[error("document parse error: {0}")]
    Parse(String),

    #[error("llm error: {0}")]
    Llm(String),

    #[error("storage error: {0}")]
    Storage(String),

    #[error("cancelled")]
    Cancelled,

    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

pub type AicResult<T> = Result<T, AicError>;

impl From<std::io::Error> for AicError {
    fn from(e: std::io::Error) -> Self {
        AicError::Storage(e.to_string())
    }
}

impl From<serde_json::Error> for AicError {
    fn from(e: serde_json::Error) -> Self {
        AicError::Storage(format!("json: {e}"))
    }
}
