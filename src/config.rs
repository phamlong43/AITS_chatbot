use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Settings {
    pub http_addr: String,
    pub data_dir: PathBuf,
    /// HS256 secret shared with realtime (token verification).
    pub jwt_secret: String,
    pub access_ttl_secs: i64,
    pub refresh_ttl_secs: i64,
    /// Shared secret for service-to-service calls (ai-core ⇄ api-core).
    pub internal_api_key: String,
    pub ai_core_http_url: String,
    /// Company-wide tenant every user can read.
    pub public_tenant: String,
    pub admin_username: String,
    pub admin_password: String,
    /// Dev only: return the OTP code in the API response instead of emailing it.
    pub otp_dev_echo: bool,
    pub otp_ttl_secs: i64,
    /// LDAP/AD — empty = disabled (login with provider=ldap returns 503).
    pub ldap_url: Option<String>,
    pub ldap_domain: String,
    pub cors_origins: Vec<String>,
    pub max_upload_mb: usize,
}

fn env_str(k: &str, d: &str) -> String {
    std::env::var(k).ok().filter(|v| !v.trim().is_empty()).unwrap_or_else(|| d.to_string())
}

/// Service-scoped key first (`API_CORE_X`, used in the shared platform `.env`), then the plain key `X`
/// (standalone deployments where the service gets its own environment).
fn env_scoped(key: &str, default: &str) -> String {
    env_str(&format!("API_CORE_{key}"), &env_str(key, default))
}

fn env_num<T: std::str::FromStr>(k: &str, d: T) -> anyhow::Result<T> {
    match std::env::var(k).ok().filter(|v| !v.trim().is_empty()) {
        None => Ok(d),
        Some(v) => v.trim().parse().map_err(|_| anyhow::anyhow!("{k}: cannot parse '{v}'")),
    }
}

impl Settings {
    pub fn from_env() -> anyhow::Result<Self> {
        let s = Self {
            http_addr: env_scoped("HTTP_ADDR", "0.0.0.0:8082"),
            data_dir: PathBuf::from(env_scoped("DATA_DIR", "./data")),
            jwt_secret: env_str("JWT_SECRET", "dev-jwt-secret-change-me-please-32bytes"),
            access_ttl_secs: env_num("ACCESS_TOKEN_TTL_SECS", 3600)?,
            refresh_ttl_secs: env_num("REFRESH_TOKEN_TTL_SECS", 14 * 24 * 3600)?,
            internal_api_key: env_str("INTERNAL_API_KEY", "dev-internal-key-change-me"),
            ai_core_http_url: env_str("AI_CORE_HTTP_URL", "http://127.0.0.1:8081").trim_end_matches('/').to_string(),
            public_tenant: env_str("PUBLIC_TENANT", "general"),
            admin_username: env_str("ADMIN_USERNAME", "admin"),
            admin_password: env_str("ADMIN_PASSWORD", "Admin@123"),
            otp_dev_echo: matches!(env_str("OTP_DEV_ECHO", "true").to_lowercase().as_str(), "1" | "true" | "yes"),
            otp_ttl_secs: env_num("OTP_TTL_SECS", 300)?,
            ldap_url: std::env::var("LDAP_URL").ok().filter(|v| !v.trim().is_empty()),
            ldap_domain: env_str("LDAP_DOMAIN", "aits.vn"),
            cors_origins: env_str("CORS_ORIGINS", "http://localhost:3000").split(',').map(|s| s.trim().to_string()).collect(),
            max_upload_mb: env_num("MAX_UPLOAD_MB", 50)?,
        };
        if s.jwt_secret.len() < 32 {
            anyhow::bail!("JWT_SECRET must be at least 32 characters");
        }
        Ok(s)
    }

    pub fn redacted_summary(&self) -> String {
        format!(
            "http={} data_dir={} ai_core={} public_tenant={} otp_dev_echo={} ldap={}",
            self.http_addr,
            self.data_dir.display(),
            self.ai_core_http_url,
            self.public_tenant,
            self.otp_dev_echo,
            self.ldap_url.as_deref().unwrap_or("disabled")
        )
    }
}
