use aic_core::AicResult;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubagentTask {
    pub goal: String,
    /// Tenants the parent turn may read — subagents never widen access.
    pub tenants: Vec<String>,
    pub max_steps: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubagentReport {
    pub summary: String,
    /// Media ids the subagent cited, merged into the parent's `[Dn]` registry.
    pub cited_media_ids: Vec<String>,
}

#[async_trait]
pub trait Subagent: Send + Sync {
    fn name(&self) -> &str;
    async fn run(&self, task: SubagentTask) -> AicResult<SubagentReport>;
}
