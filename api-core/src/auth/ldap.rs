//! Company directory (Active Directory `AITS` / aits.com.vn) login — timeline B10.2.
//!
//! * Bind **as the user** (`AITS\<username>` + password) — no service account is needed; a failed bind
//!   (`invalidCredentials`, rc 49) means wrong username/password.
//! * Read the user's `objectSid` and `tokenGroups` (all transitive security-group SIDs, constructed by
//!   AD on a base-scope search of the user object). These SIDs are matched against the NTFS ACLs of the
//!   digital library to filter retrieval (see `fe-agent/ops/docs/thu-vien-so.md`).
//! * Transport is always encrypted: `ldaps://…` or `ldap://…` + StartTLS (`LDAP_STARTTLS=true`).
//! * Directory unreachable / not configured ⇒ `503`, the specified behaviour (break-glass local admin
//!   keeps working).

use std::time::Duration;

use ldap3::{LdapConnAsync, LdapConnSettings, LdapError, Scope, SearchEntry};
use tracing::warn;

use crate::error::{ApiError, ApiResult};

#[derive(Debug, Clone)]
pub struct DirectoryIdentity {
    pub username: String,
    pub email: String,
    pub display_name: String,
    /// User SID first, then group SIDs (deduplicated).
    pub sids: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct LdapSettings {
    /// One or more servers, tried in order (`ldap://han-cdc01.aits.com.vn:389`, …).
    pub urls: Vec<String>,
    /// NetBIOS domain used for the bind name `DOMAIN\user`.
    pub netbios_domain: String,
    /// Search base, e.g. `DC=aits,DC=com,DC=vn`.
    pub base_dn: String,
    pub starttls: bool,
    /// Only for testing against a DC whose certificate chain the host does not trust.
    pub tls_no_verify: bool,
    pub timeout: Duration,
}

pub enum Directory {
    Unconfigured,
    Ldap(LdapSettings),
}

impl Directory {
    pub fn from_settings(s: Option<LdapSettings>) -> Self {
        match s {
            Some(s) if !s.urls.is_empty() => Directory::Ldap(s),
            _ => Directory::Unconfigured,
        }
    }

    pub async fn authenticate(&self, username: &str, password: &str) -> ApiResult<DirectoryIdentity> {
        let cfg = match self {
            Directory::Unconfigured => return Err(ApiError::Unavailable("LDAP chưa được cấu hình (LDAP_URL)".into())),
            Directory::Ldap(c) => c,
        };
        // AD accepts an empty password as an *unauthenticated* bind — never allow it.
        if username.trim().is_empty() || password.is_empty() {
            return Err(ApiError::Unauthorized("sai tên đăng nhập hoặc mật khẩu".into()));
        }
        let mut last_err = None;
        for url in &cfg.urls {
            match tokio::time::timeout(cfg.timeout * 3, authenticate_on(cfg, url, username, password)).await {
                Ok(Ok(id)) => return Ok(id),
                Ok(Err(e @ ApiError::Unauthorized(_))) => return Err(e),
                Ok(Err(e)) => {
                    warn!(%url, error = %e, "LDAP server failed — trying next");
                    last_err = Some(e);
                }
                Err(_) => {
                    warn!(%url, "LDAP server timed out — trying next");
                    last_err = Some(ApiError::Unavailable(format!("LDAP {url}: timeout")));
                }
            }
        }
        Err(last_err.unwrap_or_else(|| ApiError::Unavailable("LDAP không khả dụng".into())))
    }
}

fn unavailable(url: &str, e: impl std::fmt::Display) -> ApiError {
    ApiError::Unavailable(format!("LDAP {url}: {e}"))
}

async fn authenticate_on(cfg: &LdapSettings, url: &str, username: &str, password: &str) -> ApiResult<DirectoryIdentity> {
    let settings = LdapConnSettings::new()
        .set_conn_timeout(cfg.timeout)
        .set_starttls(cfg.starttls && url.starts_with("ldap://"))
        .set_no_tls_verify(cfg.tls_no_verify);
    let (conn, mut ldap) = LdapConnAsync::with_settings(settings, url).await.map_err(|e| unavailable(url, e))?;
    ldap3::drive!(conn);
    ldap.with_timeout(cfg.timeout);

    let bind_name = format!("{}\\{}", cfg.netbios_domain, username);
    match ldap.simple_bind(&bind_name, password).await.map_err(|e| unavailable(url, e))?.success() {
        Ok(_) => {}
        Err(LdapError::LdapResult { result }) if result.rc == 49 => {
            let _ = ldap.unbind().await;
            return Err(ApiError::Unauthorized("sai tên đăng nhập hoặc mật khẩu".into()));
        }
        Err(e) => return Err(unavailable(url, e)),
    }

    let filter = format!("(&(objectCategory=person)(objectClass=user)(sAMAccountName={}))", escape_filter(username));
    let (rs, _) = ldap
        .search(&cfg.base_dn, Scope::Subtree, &filter, vec!["objectSid", "mail", "displayName", "userPrincipalName", "sAMAccountName"])
        .await
        .map_err(|e| unavailable(url, e))?
        .success()
        .map_err(|e| unavailable(url, e))?;
    let entry = rs.into_iter().next().map(SearchEntry::construct).ok_or_else(|| {
        ApiError::Unauthorized("tài khoản không có trong thư mục".into())
    })?;

    let (rs, _) = ldap
        .search(&entry.dn, Scope::Base, "(objectClass=*)", vec!["tokenGroups"])
        .await
        .map_err(|e| unavailable(url, e))?
        .success()
        .map_err(|e| unavailable(url, e))?;
    let groups = rs.into_iter().next().map(SearchEntry::construct);
    let _ = ldap.unbind().await;

    let mut sids: Vec<String> = Vec::new();
    for raw in entry.bin_attrs.get("objectSid").into_iter().flatten() {
        sids.extend(sid_to_string(raw));
    }
    if sids.is_empty() {
        return Err(unavailable(url, "objectSid missing"));
    }
    if let Some(g) = groups {
        for raw in g.bin_attrs.get("tokenGroups").into_iter().flatten() {
            if let Some(s) = sid_to_string(raw) {
                if !sids.contains(&s) {
                    sids.push(s);
                }
            }
        }
    }

    let first = |k: &str| entry.attrs.get(k).and_then(|v| v.first()).cloned();
    let sam = first("sAMAccountName").unwrap_or_else(|| username.to_string());
    let email = first("mail").or_else(|| first("userPrincipalName")).unwrap_or_default();
    Ok(DirectoryIdentity {
        username: sam.to_lowercase(),
        display_name: first("displayName").unwrap_or_else(|| sam.clone()),
        email: email.to_lowercase(),
        sids,
    })
}

/// RFC 4515 escaping for a value inside a search filter.
pub fn escape_filter(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for ch in v.chars() {
        match ch {
            '*' => out.push_str("\\2a"),
            '(' => out.push_str("\\28"),
            ')' => out.push_str("\\29"),
            '\\' => out.push_str("\\5c"),
            '\0' => out.push_str("\\00"),
            c => out.push(c),
        }
    }
    out
}

/// Binary Windows SID → `S-1-5-21-…` (revision, sub-authority count, 48-bit big-endian authority,
/// little-endian 32-bit sub-authorities).
pub fn sid_to_string(b: &[u8]) -> Option<String> {
    if b.len() < 8 {
        return None;
    }
    let count = b[1] as usize;
    if b.len() < 8 + 4 * count {
        return None;
    }
    let authority = b[2..8].iter().fold(0u64, |acc, x| (acc << 8) | *x as u64);
    let mut s = format!("S-{}-{}", b[0], authority);
    for i in 0..count {
        let o = 8 + 4 * i;
        s.push_str(&format!("-{}", u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])));
    }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_binary_sids() {
        // S-1-5-32-544 (BUILTIN\Administrators)
        assert_eq!(sid_to_string(&[1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 0x20, 0x02, 0, 0]).as_deref(), Some("S-1-5-32-544"));
        // S-1-1-0 (Everyone)
        assert_eq!(sid_to_string(&[1, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0]).as_deref(), Some("S-1-1-0"));
        // domain user S-1-5-21-3499103083-3066493636-2932019964-1033
        let mut b = vec![1u8, 5, 0, 0, 0, 0, 0, 5];
        for v in [21u32, 3499103083, 3066493636, 2932019964, 1033] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        assert_eq!(sid_to_string(&b).as_deref(), Some("S-1-5-21-3499103083-3066493636-2932019964-1033"));
        assert_eq!(sid_to_string(&[1, 3, 0, 0]), None);
    }

    #[test]
    fn escapes_filter_values() {
        assert_eq!(escape_filter("a*b(c)\\"), "a\\2ab\\28c\\29\\5c");
    }

    #[tokio::test]
    async fn rejects_empty_password_and_unconfigured() {
        let d = Directory::Ldap(LdapSettings {
            urls: vec!["ldap://127.0.0.1:1".into()],
            netbios_domain: "AITS".into(),
            base_dn: "DC=aits,DC=com,DC=vn".into(),
            starttls: true,
            tls_no_verify: false,
            timeout: Duration::from_millis(200),
        });
        assert!(matches!(d.authenticate("user", "").await, Err(ApiError::Unauthorized(_))));
        assert!(matches!(d.authenticate("user", "x").await, Err(ApiError::Unavailable(_))));
        assert!(matches!(Directory::Unconfigured.authenticate("u", "p").await, Err(ApiError::Unavailable(_))));
    }
}
