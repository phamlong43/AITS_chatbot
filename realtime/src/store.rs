//! `chat_sessions` + `messages` (timeline B11.1). JSON file store with atomic
//! writes; the API is the seam to swap for Postgres.

use std::{fs, path::PathBuf};

use chrono::{DateTime, Utc};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatSession {
    pub id: String,
    pub user_id: String,
    pub title: String,
    #[serde(default)]
    pub department_id: Option<String>,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub deleted_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Stored in AI SDK `UIMessage` shape so the FE can render history directly.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredMessage {
    pub id: String,
    pub session_id: String,
    pub role: String,
    pub parts: Vec<Value>,
    #[serde(default)]
    pub metadata: Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Default, Serialize, Deserialize)]
struct Db {
    sessions: Vec<ChatSession>,
    messages: Vec<StoredMessage>,
}

pub struct Store {
    path: PathBuf,
    db: RwLock<Db>,
}

impl Store {
    pub fn open(dir: &std::path::Path) -> anyhow::Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join("chat.json");
        let db = if path.exists() { serde_json::from_slice(&fs::read(&path)?)? } else { Db::default() };
        Ok(Self { path, db: RwLock::new(db) })
    }

    fn persist(&self, db: &Db) -> anyhow::Result<()> {
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_vec(db)?)?;
        fs::rename(tmp, &self.path)?;
        Ok(())
    }

    /// Visible session owned by `user_id` (others' or deleted ⇒ `None`).
    pub fn session(&self, id: &str, user_id: &str) -> Option<ChatSession> {
        self.db.read().sessions.iter().find(|s| s.id == id && s.user_id == user_id && s.deleted_at.is_none()).cloned()
    }

    pub fn create_session(&self, user_id: &str, title: &str, department_id: Option<String>, id: Option<String>) -> anyhow::Result<ChatSession> {
        let now = Utc::now();
        let s = ChatSession {
            id: id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            user_id: user_id.into(),
            title: title.into(),
            department_id,
            archived: false,
            deleted_at: None,
            created_at: now,
            updated_at: now,
        };
        let mut db = self.db.write();
        if db.sessions.iter().any(|x| x.id == s.id) {
            anyhow::bail!("session id already exists");
        }
        db.sessions.push(s.clone());
        self.persist(&db)?;
        Ok(s)
    }

    pub fn update_session(&self, id: &str, user_id: &str, f: impl FnOnce(&mut ChatSession)) -> anyhow::Result<Option<ChatSession>> {
        let mut db = self.db.write();
        let Some(s) = db.sessions.iter_mut().find(|s| s.id == id && s.user_id == user_id && s.deleted_at.is_none()) else {
            return Ok(None);
        };
        f(s);
        s.updated_at = Utc::now();
        let out = s.clone();
        self.persist(&db)?;
        Ok(Some(out))
    }

    pub fn list_sessions(&self, user_id: &str, include_archived: bool) -> Vec<ChatSession> {
        let mut v: Vec<ChatSession> = self
            .db
            .read()
            .sessions
            .iter()
            .filter(|s| s.user_id == user_id && s.deleted_at.is_none() && (include_archived || !s.archived))
            .cloned()
            .collect();
        v.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        v
    }

    pub fn add_message(&self, m: StoredMessage) -> anyhow::Result<()> {
        let mut db = self.db.write();
        if let Some(s) = db.sessions.iter_mut().find(|s| s.id == m.session_id) {
            s.updated_at = Utc::now();
        }
        db.messages.push(m);
        self.persist(&db)
    }

    pub fn messages(&self, session_id: &str) -> Vec<StoredMessage> {
        self.db.read().messages.iter().filter(|m| m.session_id == session_id).cloned().collect()
    }

    pub fn message_count(&self, session_id: &str) -> usize {
        self.db.read().messages.iter().filter(|m| m.session_id == session_id).count()
    }
}
