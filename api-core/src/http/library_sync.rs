//! Admin API for the digital-library sync (timeline B12.12, depends on ai-core `aic-sync` / B3).
//! Status: scaffold — not routed yet.
//!
//! Planned routes (admin only):
//! * `GET  /api/v1/admin/library/sources`         — configured shares and their target department
//! * `POST /api/v1/admin/library/sources`         — add a share (UNC path → department)
//! * `POST /api/v1/admin/library/sources/{id}/run` — start a sync job now
//! * `GET  /api/v1/admin/library/jobs?source=`    — job history: added / changed / removed / failed
#![allow(dead_code)]

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibrarySource {
    pub id: String,
    /// UNC path of the share, e.g. `\\fileserver\thu-vien-so\ISO`.
    pub path: String,
    pub department_id: String,
    /// Cron expression for scheduled runs; `None` = manual only.
    pub schedule: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SyncJobState {
    Queued,
    Running,
    Done,
    Failed,
}
