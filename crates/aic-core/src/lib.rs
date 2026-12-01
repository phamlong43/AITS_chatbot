//! `aic-core` — shared building blocks for every ai-core crate.
//!
//! * [`config`]  — typed settings loaded from environment / `.env`
//! * [`domain`]  — documents, chunks, chat messages, citations
//! * [`error`]   — the common error type
//! * [`text`]    — Vietnamese-aware normalisation + tokenisation (used by BM25, grep, glob)

pub mod config;
pub mod domain;
pub mod error;
pub mod text;

pub use config::Settings;
pub use error::{AicError, AicResult};
