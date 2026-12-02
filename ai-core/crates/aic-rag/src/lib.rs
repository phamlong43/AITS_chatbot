//! `aic-rag` — the retrieval half of the agent.
//!
//! * [`store`]     — persistent knowledge store (documents + chunks + vectors)
//! * [`bm25`]      — Vietnamese BM25 sparse index
//! * [`indexer`]   — bytes → text → chunks → (embeddings) → store (idempotent)
//! * [`retriever`] — tenant-filtered hybrid search (BM25 ⊕ dense, RRF), local or remote
//! * [`remote`]    — client for a remote knowledge service (index on another host, e.g. the DGX)
//! * [`sources`]   — `[D1]` citation registry + context formatting
//! * [`prompts`]   — grounded-answer prompts
//! * [`pipeline`]  — minimal retrieve → answer pipeline (timeline B5 MVP)

pub mod bm25;
pub mod indexer;
pub mod pipeline;
pub mod prompts;
pub mod qdrant;
pub mod remote;
pub mod retriever;
pub mod sources;
pub mod store;

pub use indexer::{is_spreadsheet, IndexOutcome, Indexer};
pub use pipeline::{RagAnswer, RagPipeline};
pub use qdrant::{QdrantIndex, QdrantSettings, VectorPoint};
pub use remote::{ReadResult, RemoteKnowledge};
pub use retriever::{Hit, Retriever};
pub use sources::SourceRegistry;
pub use store::KnowledgeStore;
