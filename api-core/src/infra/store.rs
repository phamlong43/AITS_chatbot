//! Persistence. A single JSON document guarded by a lock, written atomically.
//! Good enough for dev/pilot-of-one; the `Store` API is the seam to replace
//! with Postgres (sqlx) without touching handlers.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

use crate::domain::{Department, Document, Membership, OtpChallenge, User};

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Db {
    pub users: Vec<User>,
    pub departments: Vec<Department>,
    pub memberships: Vec<Membership>,
    pub documents: Vec<Document>,
    #[serde(default)]
    pub otps: Vec<OtpChallenge>,
    /// Active refresh-token ids (jti). Logout / rotation removes them.
    #[serde(default)]
    pub refresh_tokens: HashSet<String>,
    /// Password hashes are kept out of `User` serialisation for API responses,
    /// so they are persisted here keyed by user id.
    #[serde(default)]
    pub credentials: std::collections::HashMap<String, String>,
    /// AD security identifiers per user id (user SID + transitive group SIDs), refreshed at every
    /// directory login; matched against the digital library's NTFS ACLs.
    #[serde(default)]
    pub principals: std::collections::HashMap<String, Vec<String>>,
}

pub struct Store {
    path: PathBuf,
    db: RwLock<Db>,
}

impl Store {
    pub fn open(data_dir: &Path) -> anyhow::Result<Self> {
        fs::create_dir_all(data_dir)?;
        let path = data_dir.join("db.json");
        let db = if path.exists() { serde_json::from_slice(&fs::read(&path)?)? } else { Db::default() };
        Ok(Self { path, db: RwLock::new(db) })
    }

    pub fn read<R>(&self, f: impl FnOnce(&Db) -> R) -> R {
        f(&self.db.read())
    }

    /// Mutate and persist atomically (write tmp + rename).
    pub fn write<R>(&self, f: impl FnOnce(&mut Db) -> R) -> anyhow::Result<R> {
        let mut db = self.db.write();
        let r = f(&mut db);
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(&*db)?)?;
        fs::rename(&tmp, &self.path)?;
        Ok(r)
    }
}
