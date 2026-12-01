//! Minimal retrieve → answer pipeline (timeline B5.3 MVP, used by CLI + eval).

use aic_core::{
    domain::{ChatMessage, ReadScope, SourceRef, Usage},
    AicResult,
};
use aic_llm::{ChatOptions, LlmClient};

use crate::{prompts, retriever::Retriever, sources::SourceRegistry};

#[derive(Debug, Clone)]
pub struct RagAnswer {
    pub answer: String,
    pub cited: Vec<SourceRef>,
    pub retrieved: Vec<SourceRef>,
    pub usage: Usage,
}

#[derive(Clone)]
pub struct RagPipeline {
    retriever: Retriever,
    llm: LlmClient,
}

impl RagPipeline {
    pub fn new(retriever: Retriever, llm: LlmClient) -> Self {
        Self { retriever, llm }
    }

    pub async fn answer(&self, question: &str, scope: &ReadScope, k: Option<usize>) -> AicResult<RagAnswer> {
        let hits = self.retriever.retrieve(question, scope, k.unwrap_or(self.retriever.default_k())).await?;
        let mut reg = SourceRegistry::new();
        for h in &hits {
            reg.add(&h.chunk, h.score);
        }
        let messages = vec![
            ChatMessage::system(prompts::ANSWER_SYSTEM),
            ChatMessage::user(prompts::answer_user_prompt(question, &reg.render_context(self.retriever.max_context_chars()))),
        ];
        tracing::debug!(prompt = %messages[1].content, "rag answer prompt");
        let out = self.llm.chat(&messages, ChatOptions { temperature: Some(0.2), ..Default::default() }).await?;
        Ok(RagAnswer { cited: reg.cited(&out.content), retrieved: reg.all(), answer: out.content, usage: out.usage })
    }
}
