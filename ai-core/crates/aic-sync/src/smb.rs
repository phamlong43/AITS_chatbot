//! Folder-tree connector for the digital library (timeline B3).
//!
//! Works on any path the OS can open: a local folder or an SMB share through its UNC path
//! (`\\thuvienso.aits.vn\2. VAN BAN QUAN LY CHUNG`) — Windows handles the SMB protocol and
//! authentication with the logged-in account. Only file metadata is read while listing.

use std::{
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use aic_core::{AicError, AicResult};
use async_trait::async_trait;

use crate::source::{RemoteFile, SourceConnector};

pub struct SmbConnector {
    pub root: PathBuf,
}

/// Result of walking the tree: files found plus folders that could not be read (permissions, broken links).
#[derive(Debug, Default)]
pub struct Listing {
    pub files: Vec<RemoteFile>,
    pub unreadable: Vec<String>,
    pub directories: usize,
}

impl SmbConnector {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Blocking recursive walk. Paths are relative to the root, `/`-separated.
    pub fn walk(&self) -> AicResult<Listing> {
        if !self.root.is_dir() {
            return Err(AicError::NotFound(format!("source folder not reachable: {}", self.root.display())));
        }
        let mut out = Listing::default();
        let mut stack = vec![self.root.clone()];
        while let Some(dir) = stack.pop() {
            let entries = match fs::read_dir(&dir) {
                Ok(e) => e,
                Err(e) => {
                    out.unreadable.push(format!("{}: {e}", self.rel(&dir)));
                    continue;
                }
            };
            out.directories += 1;
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(meta) = entry.metadata() else {
                    out.unreadable.push(self.rel(&path));
                    continue;
                };
                if meta.is_dir() {
                    stack.push(path);
                } else if meta.is_file() {
                    let mtime = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
                    out.files.push(RemoteFile { path: self.rel(&path), size: meta.len(), etag: format!("{}-{mtime}", meta.len()) });
                }
            }
        }
        out.files.sort_by(|a, b| a.path.cmp(&b.path));
        out.directories = out.directories.saturating_sub(1); // exclude the root itself
        Ok(out)
    }

    pub fn full_path(&self, rel: &str) -> PathBuf {
        rel.split('/').fold(self.root.clone(), |p, part| p.join(part))
    }

    fn rel(&self, p: &Path) -> String {
        p.strip_prefix(&self.root).unwrap_or(p).to_string_lossy().replace('\\', "/")
    }
}

#[async_trait]
impl SourceConnector for SmbConnector {
    async fn list(&self) -> AicResult<Vec<RemoteFile>> {
        let me = SmbConnector::new(self.root.clone());
        let listing = tokio::task::spawn_blocking(move || me.walk()).await.map_err(|e| AicError::Storage(e.to_string()))??;
        Ok(listing.files)
    }

    async fn fetch(&self, file: &RemoteFile) -> AicResult<Vec<u8>> {
        let p = self.full_path(&file.path);
        Ok(tokio::fs::read(&p).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_tree_with_relative_paths() {
        let root = std::env::temp_dir().join(format!("aic-sync-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("A/B")).unwrap();
        fs::write(root.join("A/B/x.txt"), "1").unwrap();
        fs::write(root.join("y.md"), "22").unwrap();
        let l = SmbConnector::new(&root).walk().unwrap();
        let paths: Vec<_> = l.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec!["A/B/x.txt", "y.md"]);
        assert_eq!(l.directories, 2);
        assert_eq!(SmbConnector::new(&root).full_path("A/B/x.txt"), root.join("A").join("B").join("x.txt"));
        fs::remove_dir_all(&root).unwrap();
    }
}
