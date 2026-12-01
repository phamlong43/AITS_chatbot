//! `aic-agent` — one main ReAct agent that orchestrates a turn (timeline B6 + B9).
//!
//! Turn lifecycle:
//! 1. load conversation (short-term memory + rolling summary)
//! 2. contextualize the question against history       (B6.3)
//! 3. prefetch `search_knowledge` for the standalone question
//! 4. ReAct loop: decide → call tool → observe (bounded) (B9.2–B9.15)
//! 5. stream a grounded answer with `[Dn]` citations     (B5.2 / B7.3)
//! 6. self-check citations, persist history, compact     (B9.13 / B6.5)

pub mod agent;
pub mod conversation;
pub mod events;
pub mod prompts;
pub mod tools;

pub use agent::{Agent, TurnInput, TurnSummary};
pub use conversation::ConversationStore;
pub use events::AgentEvent;
