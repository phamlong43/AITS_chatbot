//! Typed configuration. Every knob comes from the environment (or a `.env` file)
//! so the same binary runs on a dev laptop, in docker-compose and on RKE2.
//! Heavy features are toggled with flags and only enabled when the eval set
//! proves they help (timeline principle #3).

use std::{path::PathBuf, str::FromStr};

use crate::error::{AicError, AicResult};

#[derive(Debug, Clone)]
pub struct LlmSettings {
    /// OpenAI-compatible base URL, e.g. `http://10.10.4.33:8020/v1`
    pub base_url: String,
    pub model: String,
    /// Smaller/faster model for rewrite / routing / titles. Defaults to `model`.
    pub fast_model: String,
    pub api_key: Option<String>,
    pub temperature: f32,
    pub top_p: f32,
    pub max_tokens: u32,
    pub max_concurrency: usize,
    pub max_retries: u32,
    pub timeout_secs: u64,
}

#[derive(Debug, Clone)]
pub struct EmbeddingSettings {
    /// Empty = dense retrieval disabled, BM25 only.
    pub base_url: Option<String>,
    pub model: String,
    pub api_key: Option<String>,
    pub max_concurrency: usize,
    pub batch_size: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentMode {
    /// Fixed pipeline: contextualize → retrieve → answer.
    Rag,
    /// ReAct loop with tools (search / find / grep / read).
    React,
}

impl FromStr for AgentMode {
    type Err = AicError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "rag" => Ok(AgentMode::Rag),
            "react" | "agent" => Ok(AgentMode::React),
            other => Err(AicError::Config(format!("AGENT_MODE must be rag|react, got {other}"))),
        }
    }
}

#[derive(Debug, Clone)]
pub struct RagSettings {
    pub top_k: usize,
    pub chunk_size: usize,
    pub chunk_overlap: usize,
    /// Hybrid = BM25 + dense fused with RRF (only if embeddings configured).
    pub hybrid_enabled: bool,
    /// Max characters of retrieved context injected into the answer prompt.
    pub max_context_chars: usize,
    /// Optional cap on chunks per spreadsheet (0 = no cap — nothing is dropped). Text documents are never capped.
    pub max_chunks_per_doc: usize,
    /// Max characters of one spreadsheet block (rows packed together, header row repeated).
    pub table_chunk_chars: usize,
    /// Remote knowledge service (another ai-core that owns the index, e.g. on the DGX).
    /// `None` = search the local store in `DATA_DIR`.
    pub knowledge_url: Option<String>,
    /// `x-internal-key` sent to the remote knowledge service (default: INTERNAL_API_KEY).
    pub knowledge_api_key: String,
    pub knowledge_timeout_secs: u64,
    /// Qdrant vector index (`QDRANT_URL`); `None` = vectors in the local store.
    pub qdrant_url: Option<String>,
    pub qdrant_api_key: Option<String>,
    pub qdrant_collection: String,
    pub qdrant_hnsw_ef: usize,
    pub qdrant_oversampling: f32,
}

#[derive(Debug, Clone)]
pub struct AgentSettings {
    pub mode: AgentMode,
    pub max_steps: usize,
    /// Keep this many recent messages verbatim; older ones are compacted.
    pub history_window: usize,
    pub compaction_threshold: usize,
}

#[derive(Debug, Clone)]
pub struct AccessSettings {
    /// api-core internal endpoint base, e.g. `http://localhost:8082`.
    /// Empty = dev mode (request department + public tenant only).
    pub api_core_url: Option<String>,
    pub internal_api_key: String,
    pub timeout_ms: u64,
    /// Tenant every authenticated user may read (company-wide KB).
    pub public_tenant: String,
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub service_name: String,
    pub data_dir: PathBuf,
    pub grpc_addr: String,
    pub http_addr: String,
    pub max_concurrent_rpc: usize,
    pub llm: LlmSettings,
    pub embedding: EmbeddingSettings,
    pub rag: RagSettings,
    pub agent: AgentSettings,
    pub access: AccessSettings,
}

fn env_str(key: &str, default: &str) -> String {
    std::env::var(key).ok().filter(|v| !v.trim().is_empty()).unwrap_or_else(|| default.to_string())
}

fn env_opt(key: &str) -> Option<String> {
    std::env::var(key).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn env_parse<T: FromStr>(key: &str, default: T) -> AicResult<T> {
    match env_opt(key) {
        None => Ok(default),
        Some(v) => v.parse::<T>().map_err(|_| AicError::Config(format!("{key}: cannot parse '{v}'"))),
    }
}

fn env_bool(key: &str, default: bool) -> bool {
    env_opt(key)
        .map(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(default)
}

impl Settings {
    /// Load `.env` (if present) then read the environment.
    pub fn load() -> AicResult<Self> {
        let _ = dotenvy::dotenv();
        Self::from_env()
    }

    pub fn from_env() -> AicResult<Self> {
        let model = env_str("LLM_MODEL", "qwen3-30b-a3b-instruct");
        let settings = Settings {
            service_name: env_str("SERVICE_NAME", "ai-core"),
            data_dir: PathBuf::from(env_str("DATA_DIR", "./data")),
            grpc_addr: env_str("GRPC_ADDR", "0.0.0.0:50051"),
            http_addr: env_str("HTTP_ADDR", "0.0.0.0:8081"),
            max_concurrent_rpc: env_parse("MAX_CONCURRENT_RPC", 100)?,
            llm: LlmSettings {
                base_url: env_str("LLM_BASE_URL", "http://10.10.4.33:8020/v1").trim_end_matches('/').to_string(),
                fast_model: env_str("LLM_FAST_MODEL", &model),
                model,
                api_key: env_opt("LLM_API_KEY"),
                temperature: env_parse("LLM_TEMPERATURE", 0.7)?,
                top_p: env_parse("LLM_TOP_P", 0.8)?,
                max_tokens: env_parse("LLM_MAX_TOKENS", 4096)?,
                max_concurrency: env_parse("LLM_MAX_CONCURRENCY", 16)?,
                max_retries: env_parse("LLM_MAX_RETRIES", 3)?,
                timeout_secs: env_parse("LLM_TIMEOUT_S", 300)?,
            },
            embedding: EmbeddingSettings {
                base_url: env_opt("EMBEDDING_BASE_URL").map(|u| u.trim_end_matches('/').to_string()),
                model: env_str("EMBEDDING_MODEL", "BAAI/bge-m3"),
                api_key: env_opt("EMBEDDING_API_KEY"),
                max_concurrency: env_parse("EMBEDDING_MAX_CONCURRENCY", 8)?,
                batch_size: env_parse("EMBEDDING_BATCH_SIZE", 32)?,
            },
            rag: RagSettings {
                top_k: env_parse("RAG_TOP_K", 6)?,
                chunk_size: env_parse("RAG_CHUNK_SIZE", 1200)?,
                chunk_overlap: env_parse("RAG_CHUNK_OVERLAP", 150)?,
                hybrid_enabled: env_bool("RAG_HYBRID_ENABLED", true),
                max_context_chars: env_parse("RAG_MAX_CONTEXT_CHARS", 12000)?,
                max_chunks_per_doc: env_parse("RAG_MAX_CHUNKS_PER_DOC", 0)?,
                table_chunk_chars: env_parse("RAG_TABLE_CHUNK_CHARS", 4000)?,
                knowledge_url: env_opt("KNOWLEDGE_URL").map(|u| u.trim_end_matches('/').to_string()),
                knowledge_api_key: env_opt("KNOWLEDGE_API_KEY")
                    .unwrap_or_else(|| env_str("INTERNAL_API_KEY", "dev-internal-key-change-me")),
                knowledge_timeout_secs: env_parse("KNOWLEDGE_TIMEOUT_S", 30)?,
                qdrant_url: env_opt("QDRANT_URL").map(|u| u.trim_end_matches('/').to_string()),
                qdrant_api_key: env_opt("QDRANT_API_KEY"),
                qdrant_collection: env_str("QDRANT_COLLECTION", "chunks"),
                qdrant_hnsw_ef: env_parse("QDRANT_HNSW_EF", 512)?,
                qdrant_oversampling: env_parse("QDRANT_OVERSAMPLING", 4.0)?,
            },
            agent: AgentSettings {
                mode: env_parse("AGENT_MODE", AgentMode::React)?,
                max_steps: env_parse("AGENT_MAX_STEPS", 4)?,
                history_window: env_parse("AGENT_HISTORY_WINDOW", 8)?,
                compaction_threshold: env_parse("AGENT_COMPACTION_THRESHOLD", 20)?,
            },
            access: AccessSettings {
                api_core_url: env_opt("API_CORE_URL").map(|u| u.trim_end_matches('/').to_string()),
                internal_api_key: env_str("INTERNAL_API_KEY", "dev-internal-key-change-me"),
                timeout_ms: env_parse("ACCESS_CHECK_TIMEOUT_MS", 3000)?,
                public_tenant: env_str("PUBLIC_TENANT", "general"),
            },
        };
        settings.validate()?;
        Ok(settings)
    }

    pub fn validate(&self) -> AicResult<()> {
        if self.rag.chunk_overlap >= self.rag.chunk_size {
            return Err(AicError::Config("RAG_CHUNK_OVERLAP must be < RAG_CHUNK_SIZE".into()));
        }
        if self.llm.max_concurrency == 0 || self.max_concurrent_rpc == 0 {
            return Err(AicError::Config("concurrency limits must be > 0".into()));
        }
        Ok(())
    }

    /// Log-safe summary (no secrets).
    pub fn redacted_summary(&self) -> String {
        format!(
            "service={} data_dir={} grpc={} http={} llm={}@{} embeddings={} mode={:?} top_k={} access={}",
            self.service_name,
            self.data_dir.display(),
            self.grpc_addr,
            self.http_addr,
            self.llm.model,
            self.llm.base_url,
            self.embedding.base_url.as_deref().unwrap_or("disabled (BM25 only)"),
            self.agent.mode,
            self.rag.top_k,
            self.access.api_core_url.as_deref().unwrap_or("dev-mode"),
        )
    }
}
