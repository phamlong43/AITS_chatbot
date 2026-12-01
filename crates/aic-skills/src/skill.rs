use aic_core::AicResult;
use serde::{Deserialize, Serialize};

/// Front matter of `skills/<name>/SKILL.md`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillManifest {
    pub name: String,
    /// When the agent should pick this skill (shown to the model).
    pub description: String,
    /// Tool names the skill may use (subset of the agent's tools).
    #[serde(default)]
    pub tools: Vec<String>,
    /// Markdown body: step-by-step instructions.
    #[serde(skip)]
    pub instructions: String,
}

pub trait SkillRegistry: Send + Sync {
    fn list(&self) -> Vec<SkillManifest>;
    fn get(&self, name: &str) -> AicResult<SkillManifest>;
}
