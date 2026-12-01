//! `aic-sync` — digital-library sync and OCR (timeline B3). Status: scaffold.

pub mod ocr;
pub mod plan;
pub mod smb;
pub mod source;

pub use ocr::OcrEngine;
pub use plan::SyncPlan;
pub use source::{RemoteFile, SourceConnector};
