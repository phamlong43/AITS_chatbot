//! gRPC `InferenceService` (timeline B7.2–B7.4): validation, RPC ceiling,
//! one turn per conversation, idempotency replay, cancellation.

use std::{net::SocketAddr, pin::Pin, sync::Arc};

use aic_agent::{AgentEvent, TurnInput};
use aic_core::{config::AgentMode, AicError};
use futures::Stream;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tokio_util::sync::CancellationToken;
use tonic::{Request, Response, Status};
use tracing::{info, warn};

use crate::{
    pb::{self, infer_chunk::Event, inference_service_server::{InferenceService, InferenceServiceServer}},
    state::AppState,
};

pub struct Service {
    state: Arc<AppState>,
}

type ChunkStream = Pin<Box<dyn Stream<Item = Result<pb::InferChunk, Status>> + Send>>;

fn chunk(e: Event) -> pb::InferChunk {
    pb::InferChunk { event: Some(e) }
}

fn data(name: &str, v: Value, transient: bool) -> pb::InferChunk {
    chunk(Event::Data(pb::DataPart { name: name.into(), data_json: v.to_string(), transient }))
}

/// Concatenate the `text` parts of an AI-SDK UIMessage `parts_json`.
fn message_text(msg: &pb::UiMessage) -> String {
    match serde_json::from_str::<Value>(&msg.parts_json) {
        Ok(Value::Array(parts)) => parts
            .iter()
            .filter(|p| p["type"] == "text")
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        Ok(Value::String(s)) => s,
        _ => msg.parts_json.clone(),
    }
}

fn to_status(e: &AicError) -> Status {
    match e {
        AicError::InvalidArgument(m) => Status::invalid_argument(m.clone()),
        AicError::PermissionDenied(m) => Status::permission_denied(m.clone()),
        AicError::TenantRequired => Status::permission_denied("no readable tenants"),
        AicError::NotFound(m) => Status::not_found(m.clone()),
        other => Status::internal(other.to_string()),
    }
}

fn map_event(ev: AgentEvent, msg_id: &str) -> Vec<pb::InferChunk> {
    match ev {
        AgentEvent::TextDelta { delta } => vec![chunk(Event::TextDelta(pb::TextDelta { id: msg_id.into(), delta }))],
        AgentEvent::ReasoningDelta { delta } => {
            vec![chunk(Event::ReasoningDelta(pb::ReasoningDelta { id: msg_id.into(), delta }))]
        }
        AgentEvent::Status { phase, label } => vec![data("status", json!({"phase": phase, "label": label}), true)],
        AgentEvent::Plan { steps } => vec![data("plan", json!({"steps": steps}), false)],
        AgentEvent::ToolCall { id, name, input } => vec![chunk(Event::ToolInput(pb::ToolInput {
            tool_call_id: id,
            tool_name: name,
            input_json: input.to_string(),
            r#final: true,
        }))],
        AgentEvent::ToolResult { id, name, summary, ok } => vec![chunk(Event::ToolOutput(pb::ToolOutput {
            tool_call_id: id,
            output_json: json!({"tool": name, "summary": summary, "ok": ok}).to_string(),
            error_text: if ok { None } else { Some(summary) },
        }))],
        AgentEvent::Sources { sources } => sources
            .into_iter()
            .map(|s| {
                chunk(Event::DocumentSource(pb::DocumentSource {
                    source_id: s.source_id,
                    media_id: s.media_id,
                    tenant_id: s.tenant_id,
                    file_name: s.file_name,
                    section: s.section,
                    page: s.page,
                    snippet: s.snippet,
                    score: s.score,
                }))
            })
            .collect(),
        AgentEvent::Verification { invalid_citations } => {
            vec![data("verification", json!({"invalid_citations": invalid_citations}), false)]
        }
        AgentEvent::Usage { usage, model } => vec![chunk(Event::Usage(pb::Usage {
            prompt_tokens: usage.prompt_tokens as i64,
            completion_tokens: usage.completion_tokens as i64,
            total_tokens: usage.total() as i64,
            total_cost_usd: 0.0,
            model,
        }))],
        AgentEvent::Finish { reason } => {
            vec![chunk(Event::Finish(pb::Finish { finish_reason: reason, checkpoint_id: String::new(), ..Default::default() }))]
        }
        AgentEvent::Error { message } => vec![chunk(Event::Error(pb::ErrorEvent { error_text: message }))],
    }
}

#[tonic::async_trait]
impl InferenceService for Service {
    type InferChatStream = ChunkStream;

    async fn infer_chat(&self, request: Request<pb::InferRequest>) -> Result<Response<Self::InferChatStream>, Status> {
        let req = request.into_inner();
        let msg = req.message.clone().ok_or_else(|| Status::invalid_argument("message is required"))?;
        let text = message_text(&msg);
        if text.trim().is_empty() {
            return Err(Status::invalid_argument("message has no text"));
        }
        if req.conversation_id.is_empty() {
            return Err(Status::invalid_argument("conversation_id is required"));
        }

        // idempotency replay
        if let Some(key) = req.idempotency_key.as_ref().filter(|k| !k.is_empty()) {
            if let Some(chunks) = self.state.idem_get(key) {
                info!(key, "idempotent replay");
                let s = futures::stream::iter(chunks.into_iter().map(Ok));
                return Ok(Response::new(Box::pin(s)));
            }
        }

        let permit = self
            .state
            .rpc_sem
            .clone()
            .try_acquire_owned()
            .map_err(|_| Status::resource_exhausted("ai-core is at max concurrent requests"))?;

        let tenants = self.state.access.tenants_for(&req.user_id, &req.department_id).await.map_err(|e| to_status(&e))?;

        let cancel: CancellationToken = self
            .state
            .begin_turn(&req.conversation_id)
            .ok_or_else(|| Status::aborted("a turn is already running for this conversation"))?;

        let mode = req.agent_state.as_ref().and_then(|a| a.is_agent_enabled).map(|on| if on { AgentMode::React } else { AgentMode::Rag });
        let input = TurnInput {
            conversation_id: req.conversation_id.clone(),
            user_id: req.user_id.clone(),
            text,
            tenants,
            mode,
        };

        let (ev_tx, mut ev_rx) = mpsc::channel::<AgentEvent>(256);
        let (out_tx, out_rx) = mpsc::channel::<Result<pb::InferChunk, Status>>(256);
        let state = self.state.clone();
        let agent = state.agent.clone();
        let conv_id = req.conversation_id.clone();
        let idem_key = req.idempotency_key.clone().filter(|k| !k.is_empty());
        let msg_id = format!("msg_{}", uuid::Uuid::new_v4().simple());

        tokio::spawn(async move {
            let _permit = permit;
            let run = tokio::spawn({
                let cancel = cancel.clone();
                async move { agent.run(input, ev_tx, cancel).await }
            });
            let mut recorded: Vec<pb::InferChunk> = Vec::new();
            let mut ok = true;
            while let Some(ev) = ev_rx.recv().await {
                if matches!(ev, AgentEvent::Error { .. }) {
                    ok = false;
                }
                for c in map_event(ev, &msg_id) {
                    recorded.push(c.clone());
                    // client gone: keep draining so the turn completes and persists
                    let _ = out_tx.send(Ok(c)).await;
                }
            }
            if let Err(e) = run.await {
                warn!(error = %e, "agent task panicked");
            }
            state.end_turn(&conv_id);
            if let (Some(k), true) = (idem_key, ok) {
                state.idem_put(k, recorded);
            }
        });

        Ok(Response::new(Box::pin(ReceiverStream::new(out_rx))))
    }

    async fn generate_title(
        &self,
        request: Request<pb::GenerateTitleRequest>,
    ) -> Result<Response<pb::GenerateTitleResponse>, Status> {
        let text = request.into_inner().message_text;
        if text.trim().is_empty() {
            return Err(Status::invalid_argument("message_text is empty"));
        }
        let title = self.state.agent.generate_title(&text).await.map_err(|e| to_status(&e))?;
        Ok(Response::new(pb::GenerateTitleResponse { title }))
    }

    async fn cancel_infer(&self, request: Request<pb::CancelRequest>) -> Result<Response<pb::CancelResponse>, Status> {
        let id = request.into_inner().conversation_id;
        let accepted = self.state.cancel(&id);
        info!(conversation = %id, accepted, "cancel requested");
        Ok(Response::new(pb::CancelResponse { accepted }))
    }
}

pub async fn serve(state: Arc<AppState>, addr: SocketAddr, shutdown: CancellationToken) -> anyhow::Result<()> {
    info!(%addr, "gRPC InferenceService listening");
    tonic::transport::Server::builder()
        .add_service(InferenceServiceServer::new(Service { state }))
        .serve_with_shutdown(addr, shutdown.cancelled_owned())
        .await?;
    Ok(())
}
