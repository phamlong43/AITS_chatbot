//! Conversation memory (short-term history + rolling summary), persisted as
//! one JSON file per conversation under `DATA_DIR/conversations/`.
//! Equivalent of the LangGraph Postgres checkpointer (thread_id = conversation_id).

use std::{fs, path::PathBuf};

use aic_core::{
    domain::{ChatMessage, Role},
    AicError, AicResult,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredMessage {
    pub role: Role,
    pub content: String,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Conversation {
    pub conversation_id: String,
    pub user_id: String,
    pub messages: Vec<StoredMessage>,
    /// Rolling summary of `messages[..summarized_upto]` (compaction, B6.5).
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub summarized_upto: usize,
    pub updated_at: DateTime<Utc>,
}

impl Conversation {
    fn new(conversation_id: &str, user_id: &str) -> Self {
        Self {
            conversation_id: conversation_id.to_string(),
            user_id: user_id.to_string(),
            messages: vec![],
            summary: None,
            summarized_upto: 0,
            updated_at: Utc::now(),
        }
    }

    /// The last `window` messages as chat messages (for prompts).
    pub fn recent(&self, window: usize) -> Vec<ChatMessage> {
        let start = self.messages.len().saturating_sub(window).max(self.summarized_upto.min(self.messages.len()));
        self.messages[start..].iter().map(|m| ChatMessage { role: m.role, content: m.content.clone() }).collect()
    }
}

#[derive(Clone)]
pub struct ConversationStore {
    dir: PathBuf,
}

fn safe_id(id: &str) -> AicResult<&str> {
    if id.is_empty() || id.len() > 128 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(AicError::InvalidArgument("conversation_id must be [A-Za-z0-9_-]{1,128}".into()));
    }
    Ok(id)
}

impl ConversationStore {
    pub fn open(data_dir: &std::path::Path) -> AicResult<Self> {
        let dir = data_dir.join("conversations");
        fs::create_dir_all(&dir)?;
        Ok(Self { dir })
    }

    fn path(&self, id: &str) -> AicResult<PathBuf> {
        Ok(self.dir.join(format!("{}.json", safe_id(id)?)))
    }

    /// Load or create. A conversation belongs to exactly one user.
    pub fn load(&self, conversation_id: &str, user_id: &str) -> AicResult<Conversation> {
        let p = self.path(conversation_id)?;
        if !p.exists() {
            return Ok(Conversation::new(conversation_id, user_id));
        }
        let c: Conversation = serde_json::from_slice(&fs::read(p)?)?;
        if c.user_id != user_id {
            return Err(AicError::PermissionDenied("conversation belongs to another user".into()));
        }
        Ok(c)
    }

    pub fn save(&self, c: &Conversation) -> AicResult<()> {
        let p = self.path(&c.conversation_id)?;
        let tmp = p.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(c)?)?;
        fs::rename(tmp, p)?;
        Ok(())
    }

    pub fn append(&self, c: &mut Conversation, role: Role, content: &str) {
        c.messages.push(StoredMessage { role, content: content.to_string(), at: Utc::now() });
        c.updated_at = Utc::now();
    }
}
