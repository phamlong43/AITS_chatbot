//! `aic-guard` — input/output guardrails (timeline B13). Status: scaffold.

pub mod injection;
pub mod pii;
pub mod policy;

use aic_core::AicResult;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "lowercase")]
pub enum Verdict {
    Allow,
    /// Continue with the rewritten text (e.g. PII masked).
    Redact { text: String },
    Block { reason: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Input,
    Output,
}

#[async_trait]
pub trait Guard: Send + Sync {
    fn name(&self) -> &str;
    async fn check(&self, direction: Direction, text: &str) -> AicResult<Verdict>;
}

/// Default: no guardrails.
pub struct AllowAll;

#[async_trait]
impl Guard for AllowAll {
    fn name(&self) -> &str {
        "allow-all"
    }
    async fn check(&self, _direction: Direction, _text: &str) -> AicResult<Verdict> {
        Ok(Verdict::Allow)
    }
}
