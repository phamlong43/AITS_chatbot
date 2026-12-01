/// Outcome of the ambiguity check before planning (timeline B9.14).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClarifyDecision {
    /// The question is clear enough — proceed.
    Proceed,
    /// Ask the user this question first; `options` are optional quick replies.
    Ask { question: String, options: Vec<String> },
}
