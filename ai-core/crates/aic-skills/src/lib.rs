//! `aic-skills` — skills, subagents and clarifying questions (timeline B9.14, B9.17–B9.30). Status: scaffold.

pub mod clarify;
pub mod skill;
pub mod subagent;

pub use clarify::ClarifyDecision;
pub use skill::{SkillManifest, SkillRegistry};
pub use subagent::{Subagent, SubagentReport, SubagentTask};
