//! What a sync run has to do, computed from the previous and current listings.

use std::collections::HashMap;

use crate::source::RemoteFile;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SyncPlan {
    pub added: Vec<RemoteFile>,
    pub changed: Vec<RemoteFile>,
    pub removed: Vec<RemoteFile>,
}

impl SyncPlan {
    pub fn diff(previous: &[RemoteFile], current: &[RemoteFile]) -> Self {
        let prev: HashMap<&str, &RemoteFile> = previous.iter().map(|f| (f.path.as_str(), f)).collect();
        let cur: HashMap<&str, &RemoteFile> = current.iter().map(|f| (f.path.as_str(), f)).collect();
        let mut plan = SyncPlan::default();
        for f in current {
            match prev.get(f.path.as_str()) {
                None => plan.added.push(f.clone()),
                Some(old) if old.etag != f.etag => plan.changed.push(f.clone()),
                _ => {}
            }
        }
        plan.removed = previous.iter().filter(|f| !cur.contains_key(f.path.as_str())).cloned().collect();
        plan
    }

    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.changed.is_empty() && self.removed.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(path: &str, etag: &str) -> RemoteFile {
        RemoteFile { path: path.into(), size: 1, etag: etag.into() }
    }

    #[test]
    fn detects_added_changed_removed() {
        let plan = SyncPlan::diff(&[f("a", "1"), f("b", "1"), f("c", "1")], &[f("a", "1"), f("b", "2"), f("d", "1")]);
        assert_eq!(plan.added, vec![f("d", "1")]);
        assert_eq!(plan.changed, vec![f("b", "2")]);
        assert_eq!(plan.removed, vec![f("c", "1")]);
        assert!(SyncPlan::diff(&[f("a", "1")], &[f("a", "1")]).is_empty());
    }
}
