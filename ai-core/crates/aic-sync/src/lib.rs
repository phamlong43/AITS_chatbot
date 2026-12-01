//! `aic-sync` — digital-library sync and OCR (timeline B3).
//! Implemented (used by `aic sync`): local/UNC tree walk, SSH source (find + one tar stream), manifest,
//! diff, source ACLs (`acl.jsonl`). OCR is still a stub.

pub mod acl;
pub mod manifest;
pub mod ocr;
pub mod plan;
pub mod smb;
pub mod source;
pub mod ssh;

pub use acl::{acl_fingerprint, parse_acl_jsonl};
pub use manifest::{EntryState, ManifestEntry, SyncManifest};
pub use ssh::SshSource;
pub use ocr::OcrEngine;
pub use plan::SyncPlan;
pub use smb::{Listing, SmbConnector};
pub use source::{RemoteFile, SourceConnector};
