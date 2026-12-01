use thiserror::Error;

#[derive(Debug, Error)]
pub enum LlmError {
    #[error("http {status}: {body}")]
    Http { status: u16, body: String },
    #[error("transport: {0}")]
    Transport(String),
    #[error("decode: {0}")]
    Decode(String),
    #[error("cancelled")]
    Cancelled,
    #[error("embeddings are not configured")]
    NotConfigured,
}

impl LlmError {
    /// 429, 5xx and network errors are retryable; 4xx are not.
    pub fn is_retryable(&self) -> bool {
        match self {
            LlmError::Http { status, .. } => *status == 429 || *status >= 500,
            LlmError::Transport(_) => true,
            _ => false,
        }
    }
}

impl From<LlmError> for aic_core::AicError {
    fn from(e: LlmError) -> Self {
        match e {
            LlmError::Cancelled => aic_core::AicError::Cancelled,
            other => aic_core::AicError::Llm(other.to_string()),
        }
    }
}

impl From<reqwest::Error> for LlmError {
    fn from(e: reqwest::Error) -> Self {
        LlmError::Transport(e.to_string())
    }
}
