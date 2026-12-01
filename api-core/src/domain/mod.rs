//! Entities and pure business rules.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SystemRole {
    Admin,
    User,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AuthProvider {
    Local,
    Otp,
    Ldap,
    Google,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    /// Login name for local/LDAP accounts (normalised: `DOMAIN\u`, `u@dom` → `u`).
    pub username: Option<String>,
    pub email: String,
    pub name: String,
    pub role: SystemRole,
    pub provider: AuthProvider,
    pub active: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Department {
    /// Also the RAG tenant id.
    pub id: String,
    pub name: String,
    pub description: String,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MemberRole {
    Owner,
    Member,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Membership {
    pub department_id: String,
    pub user_id: String,
    pub role: MemberRole,
    pub joined_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DocumentStatus {
    PendingApproval,
    Published,
    Rejected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Document {
    /// = media_id in ai-core.
    pub id: String,
    pub department_id: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub uploaded_by: String,
    pub status: DocumentStatus,
    #[serde(default)]
    pub reject_reason: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OtpChallenge {
    pub email: String,
    pub code_hash: String,
    pub expires_at: DateTime<Utc>,
    pub attempts: u32,
    pub last_sent_at: DateTime<Utc>,
}

/// Normalise a login name: `AITS\nam`, `nam@aits.vn`, ` Nam ` → `nam`.
pub fn normalize_username(raw: &str) -> String {
    let s = raw.trim();
    let s = s.rsplit('\\').next().unwrap_or(s);
    let s = s.split('@').next().unwrap_or(s);
    s.to_lowercase()
}

pub fn normalize_email(raw: &str) -> String {
    raw.trim().to_lowercase()
}

pub fn is_valid_email(e: &str) -> bool {
    let parts: Vec<&str> = e.split('@').collect();
    parts.len() == 2 && !parts[0].is_empty() && parts[1].contains('.') && !e.contains(' ')
}

/// Vietnamese letters with diacritics → ASCII base letter.
const VI_MAP: &[(char, &str)] = &[
    ('a', "àáảãạăắằẳẵặâấầẩẫậ"),
    ('d', "đ"),
    ('e', "èéẻẽẹêếềểễệ"),
    ('i', "ìíỉĩị"),
    ('o', "òóỏõọôốồổỗộơớờởỡợ"),
    ('u', "ùúủũụưứừửữự"),
    ('y', "ỳýỷỹỵ"),
];

/// Department ids double as tenant ids: lowercase ASCII slug.
pub fn slugify(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        let c = VI_MAP.iter().find(|(_, set)| set.contains(c)).map(|(b, _)| *b).unwrap_or(c);
        let c = if c.is_ascii_alphanumeric() { c } else { '-' };
        if c == '-' && (out.is_empty() || out.ends_with('-')) {
            continue;
        }
        out.push(c);
    }
    out.trim_end_matches('-').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usernames() {
        assert_eq!(normalize_username("AITS\\NamNV"), "namnv");
        assert_eq!(normalize_username("namnv@aits.vn"), "namnv");
    }

    #[test]
    fn slugs() {
        assert_eq!(slugify("Phòng Kế toán"), "phong-ke-toan");
        assert_eq!(slugify("  IT / Hạ tầng "), "it-ha-tang");
    }
}
