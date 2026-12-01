use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Settings {
    pub http_addr: String,
    pub data_dir: PathBuf,
    /// Must equal api-core's JWT_SECRET.
    pub jwt_secret: String,
    pub ai_core_grpc_url: String,
    /// Default for `agent_state.is_agent_enabled` when the client does not say.
    pub agent_enabled_default: bool,
    pub cors_origins: Vec<String>,
}

fn env_str(k: &str, d: &str) -> String {
    std::env::var(k).ok().filter(|v| !v.trim().is_empty()).unwrap_or_else(|| d.to_string())
}

/// Service-scoped key first (`REALTIME_X`, used in the shared platform `.env`), then the plain key `X`
/// (standalone deployments where the service gets its own environment).
fn env_scoped(key: &str, default: &str) -> String {
    env_str(&format!("REALTIME_{key}"), &env_str(key, default))
}

impl Settings {
    pub fn from_env() -> anyhow::Result<Self> {
        let s = Self {
            http_addr: env_scoped("HTTP_ADDR", "0.0.0.0:8083"),
            data_dir: PathBuf::from(env_scoped("DATA_DIR", "./data")),
            jwt_secret: env_str("JWT_SECRET", "dev-jwt-secret-change-me-please-32bytes"),
            ai_core_grpc_url: env_str("AI_CORE_GRPC_URL", "http://127.0.0.1:50051"),
            agent_enabled_default: matches!(env_str("AGENT_ENABLED_DEFAULT", "true").to_lowercase().as_str(), "1" | "true" | "yes"),
            cors_origins: env_str("CORS_ORIGINS", "http://localhost:3000").split(',').map(|s| s.trim().to_string()).collect(),
        };
        if s.jwt_secret.len() < 32 {
            anyhow::bail!("JWT_SECRET must be at least 32 characters");
        }
        Ok(s)
    }
}
