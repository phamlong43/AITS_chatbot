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
    /// NetBIOS domain for the bind name `DOMAIN\user` (AITS).
    pub ldap_domain: String,
    pub ldap_base_dn: String,
    pub ldap_starttls: bool,
    pub ldap_tls_no_verify: bool,
    pub ldap_timeout_secs: u64,
    pub cors_origins: Vec<String>,
    pub max_upload_mb: usize,
}

fn env_str(k: &str, d: &str) -> String {
    std::env::var(k).ok().filter(|v| !v.trim().is_empty()).unwrap_or_else(|| d.to_string())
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
            http_addr: env_str("HTTP_ADDR", "0.0.0.0:8082"),
            data_dir: PathBuf::from(env_str("DATA_DIR", "./data")),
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
            ldap_domain: env_str("LDAP_DOMAIN", "AITS"),
            ldap_base_dn: env_str("LDAP_BASE_DN", "DC=aits,DC=com,DC=vn"),
            ldap_starttls: matches!(env_str("LDAP_STARTTLS", "true").to_lowercase().as_str(), "1" | "true" | "yes"),
            ldap_tls_no_verify: matches!(env_str("LDAP_TLS_NO_VERIFY", "false").to_lowercase().as_str(), "1" | "true" | "yes"),
            ldap_timeout_secs: env_num("LDAP_TIMEOUT_SECS", 5)?,
            cors_origins: env_str("CORS_ORIGINS", "http://localhost:3000").split(',').map(|s| s.trim().to_string()).collect(),
            max_upload_mb: env_num("MAX_UPLOAD_MB", 50)?,
        };
        if s.jwt_secret.len() < 32 {
            anyhow::bail!("JWT_SECRET must be at least 32 characters");
        }
        Ok(s)
    }

    /// `LDAP_URL` may list several servers, comma-separated (tried in order).
    pub fn ldap_settings(&self) -> Option<crate::auth::ldap::LdapSettings> {
        let urls: Vec<String> =
            self.ldap_url.as_deref()?.split(',').map(|u| u.trim().to_string()).filter(|u| !u.is_empty()).collect();
        Some(crate::auth::ldap::LdapSettings {
            urls,
            netbios_domain: self.ldap_domain.clone(),
            base_dn: self.ldap_base_dn.clone(),
            starttls: self.ldap_starttls,
            tls_no_verify: self.ldap_tls_no_verify,
            timeout: std::time::Duration::from_secs(self.ldap_timeout_secs.max(1)),
        })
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
