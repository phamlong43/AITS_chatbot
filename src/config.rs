use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Settings {
    pub http_addr: String,
    pub api_core_url: String,
    pub realtime_url: String,
    pub web_dir: PathBuf,
    /// `Secure` cookie flag — set true behind HTTPS.
    pub cookie_secure: bool,
    pub max_body_mb: usize,
}

fn env_str(k: &str, d: &str) -> String {
    std::env::var(k).ok().filter(|v| !v.trim().is_empty()).unwrap_or_else(|| d.to_string())
}

/// Service-scoped key first (`FE_AGENT_X`, used in the shared platform `.env`), then the plain key `X`
/// (standalone deployments where the service gets its own environment).
fn env_scoped(key: &str, default: &str) -> String {
    env_str(&format!("FE_AGENT_{key}"), &env_str(key, default))
}

impl Settings {
    pub fn from_env() -> Self {
        Self {
            http_addr: env_scoped("HTTP_ADDR", "0.0.0.0:3000"),
            api_core_url: env_str("API_CORE_URL", "http://127.0.0.1:8082").trim_end_matches('/').into(),
            realtime_url: env_str("REALTIME_URL", "http://127.0.0.1:8083").trim_end_matches('/').into(),
            web_dir: PathBuf::from(env_str("WEB_DIR", "./web")),
            cookie_secure: matches!(env_str("COOKIE_SECURE", "false").to_lowercase().as_str(), "1" | "true" | "yes"),
            max_body_mb: env_str("MAX_BODY_MB", "60").parse().unwrap_or(60),
        }
    }
}
