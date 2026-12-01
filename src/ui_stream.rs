//! Translates ai-core `InferChunk`s into AI SDK v6 **UI Message Stream**
//! chunks (SSE `data: {json}` frames, terminated by `data: [DONE]`) and
//! accumulates the final assistant `UIMessage` for persistence.

use serde_json::{json, Value};

use crate::pb::{infer_chunk::Event, InferChunk};

#[derive(Default)]
pub struct UiStreamEncoder {
    text_open: Option<String>,
    reasoning_open: Option<String>,
    counter: usize,
    // accumulated assistant message
    text: String,
    reasoning: String,
    sources: Vec<Value>,
    plan: Option<Value>,
    tools: Vec<Value>,
    pub usage: Option<Value>,
    pub finish_reason: Option<String>,
    pub error: Option<String>,
}

impl UiStreamEncoder {
    pub fn new() -> Self {
        Self::default()
    }

    fn next_id(&mut self, prefix: &str) -> String {
        self.counter += 1;
        format!("{prefix}_{}", self.counter)
    }

    fn close_reasoning(&mut self, out: &mut Vec<Value>) {
        if let Some(id) = self.reasoning_open.take() {
            out.push(json!({"type": "reasoning-end", "id": id}));
        }
    }

    fn close_text(&mut self, out: &mut Vec<Value>) {
        if let Some(id) = self.text_open.take() {
            out.push(json!({"type": "text-end", "id": id}));
        }
    }

    /// Map one upstream chunk to zero or more UI chunks.
    pub fn push(&mut self, chunk: InferChunk) -> Vec<Value> {
        let mut out = Vec::new();
        let Some(ev) = chunk.event else { return out };
        match ev {
            Event::TextDelta(t) => {
                self.close_reasoning(&mut out);
                if self.text_open.is_none() {
                    let id = self.next_id("text");
                    out.push(json!({"type": "text-start", "id": id}));
                    self.text_open = Some(id);
                }
                self.text.push_str(&t.delta);
                out.push(json!({"type": "text-delta", "id": self.text_open, "delta": t.delta}));
            }
            Event::ReasoningDelta(r) => {
                if self.reasoning_open.is_none() {
                    let id = self.next_id("reasoning");
                    out.push(json!({"type": "reasoning-start", "id": id}));
                    self.reasoning_open = Some(id);
                }
                self.reasoning.push_str(&r.delta);
                out.push(json!({"type": "reasoning-delta", "id": self.reasoning_open, "delta": r.delta}));
            }
            Event::ToolInput(t) => {
                let input: Value = serde_json::from_str(&t.input_json).unwrap_or(Value::Null);
                self.tools.push(json!({"toolCallId": t.tool_call_id, "toolName": t.tool_name, "input": input}));
                out.push(json!({"type": "tool-input-available", "toolCallId": t.tool_call_id, "toolName": t.tool_name, "input": input}));
            }
            Event::ToolOutput(t) => {
                let output: Value = serde_json::from_str(&t.output_json).unwrap_or(Value::Null);
                if let Some(tool) = self.tools.iter_mut().find(|x| x["toolCallId"] == t.tool_call_id) {
                    tool["output"] = output.clone();
                }
                match t.error_text {
                    Some(err) => out.push(json!({"type": "tool-output-error", "toolCallId": t.tool_call_id, "errorText": err})),
                    None => out.push(json!({"type": "tool-output-available", "toolCallId": t.tool_call_id, "output": output})),
                }
            }
            Event::Data(d) => {
                let data: Value = serde_json::from_str(&d.data_json).unwrap_or(Value::Null);
                if d.name == "plan" {
                    self.plan = Some(data.clone());
                }
                let mut v = json!({"type": format!("data-{}", d.name), "data": data});
                if d.transient {
                    v["transient"] = json!(true);
                }
                out.push(v);
            }
            Event::DocumentSource(s) => {
                let meta = json!({"aits": {
                    "mediaId": s.media_id, "tenantId": s.tenant_id, "section": s.section,
                    "page": s.page, "snippet": s.snippet, "score": s.score,
                }});
                let part = json!({
                    "type": "source-document", "sourceId": s.source_id, "mediaType": "file",
                    "title": s.file_name, "filename": s.file_name, "providerMetadata": meta,
                });
                self.sources.push(part.clone());
                out.push(part);
            }
            Event::Source(s) => {
                let part = json!({"type": "source-url", "sourceId": s.source_id, "url": s.url, "title": s.title});
                self.sources.push(part.clone());
                out.push(part);
            }
            Event::Usage(u) => {
                self.usage = Some(json!({
                    "promptTokens": u.prompt_tokens, "completionTokens": u.completion_tokens,
                    "totalTokens": u.total_tokens, "model": u.model,
                }));
            }
            Event::Finish(f) => {
                self.finish_reason = Some(f.finish_reason);
            }
            Event::Error(e) => {
                self.error = Some(e.error_text.clone());
                out.push(json!({"type": "error", "errorText": e.error_text}));
            }
        }
        out
    }

    /// Close open blocks and emit the terminal chunks.
    pub fn finish(&mut self, extra: Vec<Value>) -> Vec<Value> {
        let mut out = Vec::new();
        self.close_reasoning(&mut out);
        self.close_text(&mut out);
        out.extend(extra);
        out.push(json!({"type": "finish-step"}));
        out.push(json!({"type": "finish", "messageMetadata": self.metadata()}));
        out
    }

    pub fn metadata(&self) -> Value {
        json!({"usage": self.usage, "finishReason": self.finish_reason, "error": self.error})
    }

    /// Final assistant `UIMessage.parts` for persistence.
    pub fn parts(&self) -> Vec<Value> {
        let mut parts = Vec::new();
        if let Some(p) = &self.plan {
            parts.push(json!({"type": "data-plan", "data": p}));
        }
        if !self.reasoning.is_empty() {
            parts.push(json!({"type": "reasoning", "text": self.reasoning}));
        }
        for t in &self.tools {
            parts.push(json!({"type": format!("tool-{}", t["toolName"].as_str().unwrap_or("tool")), "toolCallId": t["toolCallId"], "state": "output-available", "input": t["input"], "output": t["output"]}));
        }
        if !self.text.is_empty() {
            parts.push(json!({"type": "text", "text": self.text}));
        }
        parts.extend(self.sources.iter().cloned());
        parts
    }

    pub fn has_text(&self) -> bool {
        !self.text.is_empty()
    }
}

pub fn sse_frame(v: &Value) -> String {
    format!("data: {v}\n\n")
}

pub const SSE_DONE: &str = "data: [DONE]\n\n";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pb::{TextDelta, ReasoningDelta};

    fn c(e: Event) -> InferChunk {
        InferChunk { event: Some(e) }
    }

    #[test]
    fn reasoning_closes_before_text() {
        let mut enc = UiStreamEncoder::new();
        let mut all = enc.push(c(Event::ReasoningDelta(ReasoningDelta { id: "m".into(), delta: "hmm".into() })));
        all.extend(enc.push(c(Event::TextDelta(TextDelta { id: "m".into(), delta: "Xin".into() }))));
        all.extend(enc.push(c(Event::TextDelta(TextDelta { id: "m".into(), delta: " chào".into() }))));
        all.extend(enc.finish(vec![]));
        let types: Vec<&str> = all.iter().map(|v| v["type"].as_str().unwrap()).collect();
        assert_eq!(
            types,
            vec!["reasoning-start", "reasoning-delta", "reasoning-end", "text-start", "text-delta", "text-delta", "text-end", "finish-step", "finish"]
        );
        assert_eq!(enc.parts().iter().find(|p| p["type"] == "text").unwrap()["text"], "Xin chào");
    }
}
