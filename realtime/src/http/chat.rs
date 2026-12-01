//! `POST /api/v1/chat` — the streaming bridge (timeline B11.2 / B11.3).
//!
//! Accepts either our compact body `{sessionId?, departmentId?, message}` or
//! the AI SDK `useChat` body `{id, messages:[…]}` (last user message is sent).
//! The upstream stream is consumed by a detached task so the answer is still
//! persisted if the browser disconnects mid-stream.

use std::{convert::Infallible, sync::Arc};

use axum::{
    body::Body,
    extract::{Path, State},
    http::{header, StatusCode},
    response::Response,
    Json,
};
use chrono::Utc;
use futures::StreamExt;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tracing::{info, warn};

use crate::{
    auth::AuthUser,
    error::{ApiError, ApiResult},
    pb::{AgentState, InferRequest, UiMessage},
    state::AppState,
    store::StoredMessage,
    ui_stream::{sse_frame, UiStreamEncoder, SSE_DONE},
};

type S = State<Arc<AppState>>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatBody {
    #[serde(default, alias = "id")]
    session_id: Option<String>,
    #[serde(default)]
    department_id: Option<String>,
    #[serde(default)]
    message: Option<Value>,
    #[serde(default)]
    messages: Option<Vec<Value>>,
    #[serde(default)]
    agent_enabled: Option<bool>,
    #[serde(default)]
    idempotency_key: Option<String>,
}

fn text_of(parts: &[Value]) -> String {
    parts.iter().filter(|p| p["type"] == "text").filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n")
}

pub async fn chat(State(st): S, user: AuthUser, Json(b): Json<ChatBody>) -> ApiResult<Response> {
    let uid = user.0.sub.clone();
    // pick the new user message
    let msg = b
        .message
        .clone()
        .or_else(|| b.messages.as_ref().and_then(|m| m.iter().rev().find(|x| x["role"] == "user").cloned()))
        .ok_or_else(|| ApiError::BadRequest("message is required".into()))?;
    let parts: Vec<Value> = match &msg["parts"] {
        Value::Array(a) => a.clone(),
        _ => match msg["text"].as_str().or(msg["content"].as_str()) {
            Some(t) => vec![json!({"type": "text", "text": t})],
            None => vec![],
        },
    };
    let text = text_of(&parts);
    if text.trim().is_empty() {
        return Err(ApiError::BadRequest("message has no text".into()));
    }

    // resolve or create the session (others' sessions ⇒ 404)
    let session = match &b.session_id {
        Some(id) => match st.store.session(id, &uid) {
            Some(s) => s,
            None if st.store.message_count(id) == 0 && !id.is_empty() => {
                // client-generated id for a brand-new chat (useChat)
                st.store.create_session(&uid, "", b.department_id.clone(), Some(id.clone())).map_err(|_| ApiError::NotFound)?
            }
            None => return Err(ApiError::NotFound),
        },
        None => st.store.create_session(&uid, "", b.department_id.clone(), None)?,
    };
    let is_first = st.store.message_count(&session.id) == 0;
    let user_msg_id = msg["id"].as_str().map(String::from).unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    st.store.add_message(StoredMessage {
        id: user_msg_id.clone(),
        session_id: session.id.clone(),
        role: "user".into(),
        parts: parts.clone(),
        metadata: Value::Null,
        created_at: Utc::now(),
    })?;

    let department_id = b.department_id.clone().or(session.department_id.clone()).unwrap_or_default();
    let req = InferRequest {
        conversation_id: session.id.clone(),
        message: Some(UiMessage {
            id: user_msg_id,
            role: "user".into(),
            parts_json: Value::Array(parts).to_string(),
            metadata_json: "{}".into(),
        }),
        agent_state: Some(AgentState {
            thinking_mode: None,
            is_agent_enabled: Some(b.agent_enabled.unwrap_or(st.settings.agent_enabled_default)),
        }),
        department_id,
        idempotency_key: b.idempotency_key.clone(),
        user_id: uid.clone(),
        ..Default::default()
    };

    let (tx, rx) = mpsc::channel::<String>(256);
    let st2 = st.clone();
    let session_id = session.id.clone();
    tokio::spawn(async move {
        let assistant_id = format!("msg_{}", uuid::Uuid::new_v4().simple());
        let send = |frame: String| {
            let tx = tx.clone();
            async move {
                let _ = tx.send(frame).await; // client may be gone — keep going
            }
        };
        send(sse_frame(&json!({"type": "start", "messageId": assistant_id}))).await;
        send(sse_frame(&json!({"type": "data-session", "data": {"sessionId": session_id}, "transient": true}))).await;
        send(sse_frame(&json!({"type": "start-step"}))).await;

        // title in parallel with the answer (first message only)
        let title_task = is_first.then(|| {
            let st = st2.clone();
            let (t, sid) = (text.clone(), session_id.clone());
            tokio::spawn(async move { st.ai_core.title(&t, &sid).await.ok() })
        });

        let mut enc = UiStreamEncoder::new();
        match st2.ai_core.infer(req).await {
            Ok(mut stream) => {
                while let Some(item) = stream.next().await {
                    match item {
                        Ok(chunk) => {
                            for v in enc.push(chunk) {
                                send(sse_frame(&v)).await;
                            }
                        }
                        Err(status) => {
                            warn!(%status, "upstream stream error");
                            enc.error = Some(status.message().to_string());
                            send(sse_frame(&json!({"type": "error", "errorText": status.message()}))).await;
                            break;
                        }
                    }
                }
            }
            Err(status) => {
                let msg = match status.code() {
                    tonic::Code::Unavailable => "Không kết nối được ai-core. Vui lòng thử lại sau.".to_string(),
                    tonic::Code::Aborted => "Hội thoại này đang có một câu trả lời đang chạy.".to_string(),
                    tonic::Code::PermissionDenied => "Bạn không có quyền truy cập kho tài liệu này.".to_string(),
                    tonic::Code::ResourceExhausted => "Hệ thống đang quá tải, vui lòng thử lại.".to_string(),
                    _ => status.message().to_string(),
                };
                warn!(code = ?status.code(), "InferChat failed: {}", status.message());
                enc.error = Some(msg.clone());
                send(sse_frame(&json!({"type": "error", "errorText": msg}))).await;
            }
        }

        let mut extra = Vec::new();
        if let Some(task) = title_task {
            let title = task.await.ok().flatten().filter(|t| !t.is_empty()).unwrap_or_else(|| text.chars().take(50).collect());
            let _ = st2.store.update_session(&session_id, &uid, |s| s.title = title.clone());
            extra.push(json!({"type": "data-title", "data": {"sessionId": session_id, "title": title}, "transient": true}));
        }
        for v in enc.finish(extra) {
            send(sse_frame(&v)).await;
        }
        send(SSE_DONE.to_string()).await;

        if enc.has_text() || enc.error.is_none() {
            let _ = st2.store.add_message(StoredMessage {
                id: assistant_id,
                session_id: session_id.clone(),
                role: "assistant".into(),
                parts: enc.parts(),
                metadata: enc.metadata(),
                created_at: Utc::now(),
            });
        }
        info!(session = %session_id, finish = ?enc.finish_reason, "chat turn relayed");
    });

    let body = Body::from_stream(ReceiverStream::new(rx).map(|s| Ok::<_, Infallible>(s)));
    Ok(Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-cache, no-transform")
        .header("x-vercel-ai-ui-message-stream", "v1")
        .header("x-accel-buffering", "no")
        .body(body)
        .map_err(|e| anyhow::anyhow!(e))?)
}

/// `POST /api/v1/chat/{session_id}/stop` — CancelInfer (stops < 2 s).
pub async fn stop(State(st): S, user: AuthUser, Path(session_id): Path<String>) -> ApiResult<Json<Value>> {
    st.store.session(&session_id, &user.0.sub).ok_or(ApiError::NotFound)?;
    let accepted = st.ai_core.cancel(&session_id).await.map_err(|e| ApiError::Upstream(e.message().to_string()))?;
    Ok(Json(json!({"accepted": accepted})))
}
