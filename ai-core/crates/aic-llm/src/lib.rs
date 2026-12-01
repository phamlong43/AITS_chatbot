//! `aic-llm` — client for OpenAI-compatible servers (vLLM serving Qwen3 at
//! `http://10.10.4.33:8020/v1`, BGE-M3 embeddings on DGX).
//!
//! Features (timeline B1.3): concurrency limit via semaphore, retry with
//! exponential backoff on 429/5xx/network errors, SSE streaming with
//! cancellation, `<think>` splitting for reasoning models.

mod chat;
mod embedding;
mod error;
mod think;

pub use chat::{ChatOptions, ChatOutput, LlmClient, StreamEvent};
pub use embedding::EmbeddingClient;
pub use error::LlmError;
pub use think::{ThinkSplitter, ThinkPiece};
