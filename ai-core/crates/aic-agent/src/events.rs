use aic_core::domain::{SourceRef, Usage};
use serde::Serialize;
use serde_json::Value;

/// Everything the agent reports while running a turn. Transports (gRPC, CLI)
/// translate these into their own wire format.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentEvent {
    /// Coarse phase for the UI status indicator.
    Status { phase: String, label: String },
    /// Short todo plan for multi-step questions (B9.12).
    Plan { steps: Vec<String> },
    ToolCall { id: String, name: String, input: Value },
    ToolResult { id: String, name: String, summary: String, ok: bool },
    ReasoningDelta { delta: String },
    TextDelta { delta: String },
    /// Sources cited by the final answer.
    Sources { sources: Vec<SourceRef> },
    /// Self-check result (B9.13): fabricated citation ids, if any.
    Verification { invalid_citations: Vec<String> },
    Usage { usage: Usage, model: String },
    Finish { reason: String },
    Error { message: String },
}

impl AgentEvent {
    pub fn status(phase: &str, label: impl Into<String>) -> Self {
        AgentEvent::Status { phase: phase.to_string(), label: label.into() }
    }
}
