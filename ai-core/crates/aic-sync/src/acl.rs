//! Source ACLs produced by `fe-agent/ops/thuvienso/acl_scan.py`:
//! one JSON object per line `{"path": "<share>/<tree>/<file>", "owner": "...", "allow": [SID], "deny": [SID]}`.

use std::collections::HashMap;

use aic_core::domain::DocAcl;
use serde::Deserialize;

#[derive(Deserialize)]
struct Line {
    path: String,
    #[serde(default)]
    allow: Vec<String>,
    #[serde(default)]
    deny: Vec<String>,
}

/// path → ACL. Malformed lines are skipped (counted in the second value).
pub fn parse_acl_jsonl(bytes: &[u8]) -> (HashMap<String, DocAcl>, usize) {
    let mut map = HashMap::new();
    let mut bad = 0;
    for line in String::from_utf8_lossy(bytes).lines() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Line>(line) {
            Ok(mut l) => {
                l.allow.sort();
                l.allow.dedup();
                l.deny.sort();
                l.deny.dedup();
                map.insert(l.path, DocAcl { allow: l.allow, deny: l.deny });
            }
            Err(_) => bad += 1,
        }
    }
    (map, bad)
}

/// Stable fingerprint stored in the manifest to detect ACL-only changes.
pub fn acl_fingerprint(acl: Option<&DocAcl>) -> String {
    match acl {
        None => "-".into(),
        Some(a) => format!("{}|{}", a.allow.join(","), a.deny.join(",")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lines_and_skips_garbage() {
        let data = br#"{"path":"S/a.pdf","owner":"S-1-5-32-544","allow":["S-1-1-0","S-1-1-0"],"deny":[]}
not json
{"path":"S/b.docx","allow":["S-1-5-21-1"],"deny":["S-1-5-21-2"]}
"#;
        let (m, bad) = parse_acl_jsonl(data);
        assert_eq!(bad, 1);
        assert_eq!(m["S/a.pdf"].allow, vec!["S-1-1-0"]);
        assert_eq!(m["S/b.docx"].deny, vec!["S-1-5-21-2"]);
        assert_eq!(acl_fingerprint(m.get("S/b.docx")), "S-1-5-21-1|S-1-5-21-2");
        assert_eq!(acl_fingerprint(None), "-");
    }
}
