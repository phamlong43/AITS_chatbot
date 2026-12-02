//! Per-source sync state (`DATA_DIR/sync/<tenant>.json`): what was indexed from which file version,
//! so the next run only touches added / changed / removed files.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use aic_core::AicResult;
use serde::{Deserialize, Serialize};

use crate::source::RemoteFile;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryState {
    Indexed,
    /// Supported type but extraction failed (scanned PDF without OCR, corrupt file, timeout…).
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestEntry {
    pub etag: String,
    pub size: u64,
    pub media_id: String,
    pub state: EntryState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Fingerprint of the source ACL applied to the document (`acl::acl_fingerprint`).
    #[serde(default)]
    pub acl: Option<String>,
    /// Version (etag) of the OCR sidecar (`<ocr root>/<path>.md`) the document was indexed from — scanned
    /// files without a text layer. A newer sidecar triggers a re-index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncManifest {
    pub source: String,
    pub tenant: String,
    pub label: String,
    /// RFC 3339 time of the last completed run.
    #[serde(default)]
    pub last_run: Option<String>,
    pub files: BTreeMap<String, ManifestEntry>,
}

impl SyncManifest {
    pub fn path_for(data_dir: &Path, tenant: &str) -> PathBuf {
        data_dir.join("sync").join(format!("{tenant}.json"))
    }

    pub fn load_or_new(path: &Path, source: &str, tenant: &str, label: &str) -> AicResult<Self> {
        if path.exists() {
            let mut m: SyncManifest = serde_json::from_slice(&fs::read(path)?)?;
            m.source = source.into();
            m.label = label.into();
            return Ok(m);
        }
        Ok(SyncManifest { source: source.into(), tenant: tenant.into(), label: label.into(), ..Default::default() })
    }

    /// Atomic write (tmp + rename).
    pub fn save(&self, path: &Path) -> AicResult<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(tmp, path)?;
        Ok(())
    }

    /// Previous listing in the shape [`crate::SyncPlan::diff`] expects. Failed entries are left out
    /// when `retry_failed` so they show up as "added" again.
    pub fn previous(&self, retry_failed: bool) -> Vec<RemoteFile> {
        self.files
            .iter()
            .filter(|(_, e)| !(retry_failed && e.state == EntryState::Failed))
            .map(|(p, e)| RemoteFile { path: p.clone(), size: e.size, etag: e.etag.clone() })
            .collect()
    }
}
