use std::collections::HashSet;

use aic_core::{
    config::{AgentMode, AgentSettings},
    domain::{ChatMessage, ReadScope, Role, Usage},
    text::truncate_chars,
    AicError, AicResult,
};
use aic_llm::{ChatOptions, LlmClient, StreamEvent, ThinkPiece, ThinkSplitter};
use aic_rag::{prompts as rag_prompts, Retriever, SourceRegistry};
use futures::StreamExt;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::{
    conversation::{Conversation, ConversationStore},
    events::AgentEvent,
    prompts,
    tools::{self, parse_decision, ToolCall, ToolContext},
};

/// Input for one conversational turn.
#[derive(Debug, Clone)]
pub struct TurnInput {
    pub conversation_id: String,
    /// Verified user id (from api-core JWT via realtime).
    pub user_id: String,
    pub text: String,
    /// What this user may read (tenants + source-ACL principals) — already resolved, fail-closed.
    pub scope: ReadScope,
    pub mode: Option<AgentMode>,
}

#[derive(Debug, Clone)]
pub struct TurnSummary {
    pub answer: String,
    pub usage: Usage,
    pub tool_calls: usize,
    pub finish_reason: String,
}

#[derive(Clone)]
pub struct Agent {
    llm: LlmClient,
    retriever: Retriever,
    conversations: ConversationStore,
    cfg: AgentSettings,
}

type Tx = mpsc::Sender<AgentEvent>;

async fn emit(tx: &Tx, ev: AgentEvent) {
    // receiver gone (client disconnected) is not an error: keep running so the
    // answer is still persisted.
    let _ = tx.send(ev).await;
}

impl Agent {
    pub fn new(llm: LlmClient, retriever: Retriever, conversations: ConversationStore, cfg: AgentSettings) -> Self {
        Self { llm, retriever, conversations, cfg }
    }

    pub fn conversations(&self) -> &ConversationStore {
        &self.conversations
    }

    /// Run a full turn, streaming [`AgentEvent`]s into `tx`.
    pub async fn run(&self, input: TurnInput, tx: Tx, cancel: CancellationToken) -> AicResult<TurnSummary> {
        let result = self.run_inner(&input, &tx, &cancel).await;
        match &result {
            Ok(s) => emit(&tx, AgentEvent::Finish { reason: s.finish_reason.clone() }).await,
            Err(AicError::Cancelled) => emit(&tx, AgentEvent::Finish { reason: "cancelled".into() }).await,
            Err(e) => emit(&tx, AgentEvent::Error { message: e.to_string() }).await,
        }
        result
    }

    async fn run_inner(&self, input: &TurnInput, tx: &Tx, cancel: &CancellationToken) -> AicResult<TurnSummary> {
        if input.text.trim().is_empty() {
            return Err(AicError::InvalidArgument("message text is empty".into()));
        }
        if !input.scope.has_tenants() {
            return Err(AicError::TenantRequired);
        }
        let mut usage = Usage::default();
        let mut conv = self.conversations.load(&input.conversation_id, &input.user_id)?;
        let history = conv.recent(self.cfg.history_window);

        // 1. contextualize (B6.3)
        let standalone = if history.is_empty() {
            input.text.clone()
        } else {
            emit(tx, AgentEvent::status("contextualizing", "Đang hiểu ngữ cảnh hội thoại")).await;
            match self.contextualize(&conv, &input.text).await {
                Ok((q, u)) => {
                    usage.add(u);
                    q
                }
                Err(e) => {
                    warn!(error = %e, "contextualize failed — using raw question");
                    input.text.clone()
                }
            }
        };
        check_cancel(cancel)?;

        // 2. gather evidence
        let mut registry = SourceRegistry::new();
        let mode = input.mode.unwrap_or(self.cfg.mode);
        let tool_calls = self.gather(&standalone, &input.scope, mode, &mut registry, &mut usage, tx, cancel).await?;
        check_cancel(cancel)?;

        // 3. grounded streaming answer
        emit(tx, AgentEvent::status("writing", "Đang viết câu trả lời")).await;
        let context = registry.render_context(self.retriever.max_context_chars());
        let mut messages = vec![ChatMessage::system(rag_prompts::ANSWER_SYSTEM)];
        if let Some(summary) = &conv.summary {
            messages.push(ChatMessage::system(format!("Tóm tắt phần đầu cuộc hội thoại:\n{summary}")));
        }
        messages.extend(history.iter().cloned());
        let q = if standalone != input.text {
            format!("{}\n(Hiểu là: {standalone})", input.text)
        } else {
            input.text.clone()
        };
        messages.push(ChatMessage::user(rag_prompts::answer_user_prompt_with_facts(&q, &context, registry.facts())));

        let (answer, finish, u) = self.stream_answer(&messages, tx, cancel).await?;
        usage.add(u);

        // 4. self-check citations (B9.13)
        let cited = registry.cited(&answer);
        if !cited.is_empty() {
            emit(tx, AgentEvent::Sources { sources: cited }).await;
        }
        let invalid = registry.invalid_citations(&answer);
        if !invalid.is_empty() {
            warn!(?invalid, "answer cited non-existent sources");
            emit(tx, AgentEvent::Verification { invalid_citations: invalid }).await;
        }
        emit(tx, AgentEvent::Usage { usage, model: self.llm.model().to_string() }).await;

        // 5. persist + compact (B6.2 / B6.5)
        self.conversations.append(&mut conv, Role::User, &input.text);
        self.conversations.append(&mut conv, Role::Assistant, &answer);
        self.conversations.save(&conv)?;
        if conv.messages.len().saturating_sub(conv.summarized_upto) > self.cfg.compaction_threshold {
            let me = self.clone();
            tokio::spawn(async move {
                if let Err(e) = me.compact(conv).await {
                    warn!(error = %e, "compaction failed");
                }
            });
        }
        info!(conversation = %input.conversation_id, tool_calls, tokens = usage.total(), "turn complete");
        Ok(TurnSummary { answer, usage, tool_calls, finish_reason: finish })
    }

    async fn contextualize(&self, conv: &Conversation, question: &str) -> AicResult<(String, Usage)> {
        let mut transcript = String::new();
        for m in conv.recent(6) {
            transcript.push_str(&format!("{}: {}\n", m.role.as_str(), truncate_chars(&m.content, 600)));
        }
        let messages = vec![
            ChatMessage::system(rag_prompts::CONTEXTUALIZE_SYSTEM),
            ChatMessage::user(format!("LỊCH SỬ:\n{transcript}\nCÂU HỎI CUỐI: {question}")),
        ];
        let out = self
            .llm
            .chat(&messages, ChatOptions { model: Some(self.llm.fast_model().to_string()), ..ChatOptions::precise(200) })
            .await?;
        let q = out.content.trim().trim_matches('"').to_string();
        Ok((if q.is_empty() { question.to_string() } else { q }, out.usage))
    }

    /// Evidence gathering: prefetch search, then (React mode) a bounded tool loop.
    #[allow(clippy::too_many_arguments)]
    async fn gather(
        &self,
        question: &str,
        scope: &ReadScope,
        mode: AgentMode,
        registry: &mut SourceRegistry,
        usage: &mut Usage,
        tx: &Tx,
        cancel: &CancellationToken,
    ) -> AicResult<usize> {
        let mut observations: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut calls = 0usize;

        // prefetch — saves one LLM round-trip for the common case
        let first = ToolCall::SearchKnowledge { query: question.to_string(), k: None };
        observations.push(self.call_tool(&first, scope, registry, tx, &mut calls).await);
        seen.insert(first.signature());

        if mode == AgentMode::Rag {
            return Ok(calls);
        }

        let mut repeats = 0;
        for step in 1..=self.cfg.max_steps {
            check_cancel(cancel)?;
            let obs_text = budget_observations(&observations, 9000);
            let messages = vec![
                ChatMessage::system(prompts::AGENT_SYSTEM),
                ChatMessage::user(prompts::agent_user_prompt(question, &obs_text, step, self.cfg.max_steps)),
            ];
            let out = match self
                .llm
                .chat(&messages, ChatOptions { json_mode: true, ..ChatOptions::precise(400) })
                .await
            {
                Ok(o) => o,
                Err(e) => {
                    warn!(error = %e, "agent decision failed — answering with gathered evidence");
                    break;
                }
            };
            usage.add(out.usage);
            let Some(decision) = parse_decision(&out.content) else {
                warn!(raw = %truncate_chars(&out.content, 200), "unparseable decision — stop loop");
                break;
            };
            if !decision.thought.is_empty() {
                emit(tx, AgentEvent::ReasoningDelta { delta: format!("{}\n", decision.thought) }).await;
            }
            if step == 1 && decision.plan.len() > 1 {
                emit(tx, AgentEvent::Plan { steps: decision.plan.clone() }).await;
            }
            if matches!(decision.call, ToolCall::Answer {}) {
                break;
            }
            let sig = decision.call.signature();
            if !seen.insert(sig) {
                repeats += 1;
                observations.push(format!(
                    "(Bạn đã gọi {} với cùng tham số — dùng kết quả cũ hoặc chọn answer.)",
                    decision.call.name()
                ));
                if repeats >= 2 {
                    break;
                }
                continue;
            }
            observations.push(self.call_tool(&decision.call, scope, registry, tx, &mut calls).await);
        }
        Ok(calls)
    }

    async fn call_tool(
        &self,
        call: &ToolCall,
        scope: &ReadScope,
        registry: &mut SourceRegistry,
        tx: &Tx,
        calls: &mut usize,
    ) -> String {
        *calls += 1;
        let id = format!("call_{calls}");
        let (phase, label) = call.status_label();
        emit(tx, AgentEvent::status(phase, label)).await;
        let input = serde_json::to_value(call).ok().and_then(|v| v.get("input").cloned()).unwrap_or_default();
        emit(tx, AgentEvent::ToolCall { id: id.clone(), name: call.name().into(), input }).await;
        let ctx = ToolContext { retriever: &self.retriever, scope, registry };
        let res = tokio::time::timeout(std::time::Duration::from_secs(30), tools::execute(call, ctx)).await;
        match res {
            Ok(Ok(out)) => {
                emit(tx, AgentEvent::ToolResult { id, name: call.name().into(), summary: out.summary, ok: true }).await;
                if let Some(f) = out.facts {
                    registry.add_fact(f);
                }
                out.observation
            }
            Ok(Err(e)) => {
                emit(tx, AgentEvent::ToolResult { id, name: call.name().into(), summary: e.to_string(), ok: false }).await;
                // readable error so the model can fix arguments (B9.5)
                format!("{} lỗi: {e}. Hãy sửa tham số hoặc dùng công cụ khác.", call.name())
            }
            Err(_) => {
                emit(tx, AgentEvent::ToolResult { id, name: call.name().into(), summary: "timeout".into(), ok: false }).await;
                format!("{} quá thời gian. Hãy thử cách khác.", call.name())
            }
        }
    }

    async fn stream_answer(
        &self,
        messages: &[ChatMessage],
        tx: &Tx,
        cancel: &CancellationToken,
    ) -> AicResult<(String, String, Usage)> {
        let stream = self
            .llm
            .chat_stream(messages, ChatOptions { temperature: Some(0.3), ..Default::default() }, cancel.clone())
            .await?;
        futures::pin_mut!(stream);
        let mut splitter = ThinkSplitter::new();
        let mut answer = String::new();
        let mut usage = Usage::default();
        let mut finish = "stop".to_string();
        let mut cancelled = false;
        while let Some(ev) = stream.next().await {
            match ev {
                Ok(StreamEvent::Delta(d)) => {
                    for piece in splitter.push(&d) {
                        self.forward_piece(piece, &mut answer, tx).await;
                    }
                }
                Ok(StreamEvent::Usage(u)) => usage = u,
                Ok(StreamEvent::Finish(r)) => finish = r,
                Err(aic_llm::LlmError::Cancelled) => {
                    cancelled = true;
                    break;
                }
                Err(e) => return Err(e.into()),
            }
        }
        for piece in splitter.finish() {
            self.forward_piece(piece, &mut answer, tx).await;
        }
        if cancelled {
            finish = "cancelled".into();
        }
        Ok((answer, finish, usage))
    }

    async fn forward_piece(&self, piece: ThinkPiece, answer: &mut String, tx: &Tx) {
        match piece {
            ThinkPiece::Text(t) => {
                answer.push_str(&t);
                emit(tx, AgentEvent::TextDelta { delta: t }).await;
            }
            ThinkPiece::Reasoning(r) => emit(tx, AgentEvent::ReasoningDelta { delta: r }).await,
        }
    }

    /// Summarise older messages into the rolling summary (B6.5).
    async fn compact(&self, mut conv: Conversation) -> AicResult<()> {
        let keep = self.cfg.history_window;
        let upto = conv.messages.len().saturating_sub(keep);
        if upto <= conv.summarized_upto {
            return Ok(());
        }
        let mut transcript = String::new();
        if let Some(s) = &conv.summary {
            transcript.push_str(&format!("Tóm tắt trước đó:\n{s}\n\n"));
        }
        for m in &conv.messages[conv.summarized_upto..upto] {
            transcript.push_str(&format!("{}: {}\n", m.role.as_str(), truncate_chars(&m.content, 1500)));
        }
        let out = self
            .llm
            .chat(
                &[ChatMessage::system(rag_prompts::COMPACTION_SYSTEM), ChatMessage::user(transcript)],
                ChatOptions::precise(600),
            )
            .await?;
        conv.summary = Some(out.content.trim().to_string());
        conv.summarized_upto = upto;
        self.conversations.save(&conv)?;
        info!(conversation = %conv.conversation_id, upto, "conversation compacted");
        Ok(())
    }

    /// Short title for the sidebar (GenerateTitle RPC).
    pub async fn generate_title(&self, text: &str) -> AicResult<String> {
        let out = self
            .llm
            .chat(
                &[ChatMessage::system(rag_prompts::TITLE_SYSTEM), ChatMessage::user(truncate_chars(text, 1000))],
                ChatOptions { model: Some(self.llm.fast_model().to_string()), ..ChatOptions::precise(30) },
            )
            .await?;
        let t = out.content.trim().trim_matches(|c| c == '"' || c == '.').to_string();
        Ok(if t.is_empty() { truncate_chars(text, 40) } else { truncate_chars(&t, 80) })
    }
}

fn check_cancel(c: &CancellationToken) -> AicResult<()> {
    if c.is_cancelled() {
        Err(AicError::Cancelled)
    } else {
        Ok(())
    }
}

/// Keep the newest observations within a character budget (B9.4).
fn budget_observations(obs: &[String], max_chars: usize) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut used = 0;
    for o in obs.iter().rev() {
        let n = o.chars().count();
        if used + n > max_chars && !out.is_empty() {
            break;
        }
        used += n;
        out.push(o);
    }
    out.reverse();
    out.join("\n")
}
