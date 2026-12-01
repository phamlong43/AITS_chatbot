//! Agent tools over the internal knowledge store (timeline B9.6–B9.9).
//! Every tool receives the caller's tenant list ⇒ permission filtering happens
//! right after retrieval, before anything reaches the LLM (B10.8).

use aic_core::{text::truncate_chars, AicResult};
use aic_rag::{Retriever, SourceRegistry};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "action", content = "input", rename_all = "snake_case")]
pub enum ToolCall {
    SearchKnowledge { query: String, #[serde(default)] k: Option<usize> },
    FindDocuments { name: String },
    GrepDocuments { pattern: String, #[serde(default)] regex: Option<bool> },
    ReadDocument { media_id: String, #[serde(default)] section: Option<String> },
    Answer {},
}

impl ToolCall {
    pub fn name(&self) -> &'static str {
        match self {
            ToolCall::SearchKnowledge { .. } => "search_knowledge",
            ToolCall::FindDocuments { .. } => "find_documents",
            ToolCall::GrepDocuments { .. } => "grep_documents",
            ToolCall::ReadDocument { .. } => "read_document",
            ToolCall::Answer {} => "answer",
        }
    }

    /// Normalised signature for repeat-call detection (B9.15).
    pub fn signature(&self) -> String {
        match self {
            ToolCall::SearchKnowledge { query, .. } => format!("search:{}", aic_core::text::fold(query.trim())),
            ToolCall::FindDocuments { name } => format!("find:{}", aic_core::text::fold(name.trim())),
            ToolCall::GrepDocuments { pattern, regex } => format!("grep:{}:{}", pattern.trim(), regex.unwrap_or(false)),
            ToolCall::ReadDocument { media_id, section } => format!("read:{media_id}:{}", section.as_deref().unwrap_or("")),
            ToolCall::Answer {} => "answer".into(),
        }
    }

    pub fn status_label(&self) -> (&'static str, String) {
        match self {
            ToolCall::SearchKnowledge { query, .. } => ("searching", format!("Đang tìm tài liệu: {query}")),
            ToolCall::FindDocuments { name } => ("finding", format!("Đang tìm file: {name}")),
            ToolCall::GrepDocuments { pattern, .. } => ("grepping", format!("Đang tìm chính xác: {pattern}")),
            ToolCall::ReadDocument { .. } => ("reading", "Đang đọc tài liệu".to_string()),
            ToolCall::Answer {} => ("writing", "Đang viết câu trả lời".to_string()),
        }
    }
}

/// Result of one tool execution: text the agent sees + a short UI summary.
pub struct ToolOutcome {
    pub observation: String,
    pub summary: String,
}

pub struct ToolContext<'a> {
    pub retriever: &'a Retriever,
    pub tenants: &'a [String],
    pub registry: &'a mut SourceRegistry,
}

const OBS_SNIPPET: usize = 500;

pub async fn execute(call: &ToolCall, ctx: ToolContext<'_>) -> AicResult<ToolOutcome> {
    let store = ctx.retriever.store().clone();
    match call {
        ToolCall::SearchKnowledge { query, k } => {
            let k = k.unwrap_or(ctx.retriever.default_k()).clamp(1, 12);
            let hits = ctx.retriever.retrieve(query, ctx.tenants, k).await?;
            if hits.is_empty() {
                return Ok(ToolOutcome {
                    observation: format!("search_knowledge(\"{query}\"): không có kết quả."),
                    summary: "0 kết quả".into(),
                });
            }
            let mut obs = format!("search_knowledge(\"{query}\") → {} đoạn:\n", hits.len());
            for h in &hits {
                let id = ctx.registry.add(&h.chunk, h.score);
                obs.push_str(&format!(
                    "[{id}] {} (media_id={}) {}\n{}\n",
                    h.chunk.file_name,
                    h.chunk.media_id,
                    h.chunk.section.as_deref().map(|s| format!("› {s}")).unwrap_or_default(),
                    truncate_chars(&h.chunk.text, OBS_SNIPPET)
                ));
            }
            Ok(ToolOutcome { observation: obs, summary: format!("{} đoạn liên quan", hits.len()) })
        }
        ToolCall::FindDocuments { name } => {
            let docs = store.find_documents(name, ctx.tenants, 15)?;
            let mut obs = format!("find_documents(\"{name}\") → {} file:\n", docs.len());
            for d in &docs {
                obs.push_str(&format!(
                    "- {} (media_id={}, {} đoạn){}\n",
                    d.file_name,
                    d.media_id,
                    d.chunk_count,
                    d.path.as_deref().map(|p| format!(", đường dẫn: {p}")).unwrap_or_default()
                ));
            }
            Ok(ToolOutcome { observation: obs, summary: format!("{} file", docs.len()) })
        }
        ToolCall::GrepDocuments { pattern, regex } => {
            let matches = store.grep(pattern, ctx.tenants, regex.unwrap_or(false), 12)?;
            let mut obs = format!("grep_documents(\"{pattern}\") → {} chỗ:\n", matches.len());
            for m in &matches {
                if let Some(chunk) = store.chunk(m.chunk_index) {
                    let id = ctx.registry.add(&chunk, 1.0);
                    obs.push_str(&format!(
                        "[{id}] {} (media_id={}){}{}: …{}…\n",
                        m.file_name,
                        m.media_id,
                        m.section.as_deref().map(|s| format!(" › {s}")).unwrap_or_default(),
                        m.page.map(|p| format!(" › tr.{p}")).unwrap_or_default(),
                        m.context.replace('\n', " ")
                    ));
                }
            }
            Ok(ToolOutcome { observation: obs, summary: format!("{} chỗ khớp", matches.len()) })
        }
        ToolCall::ReadDocument { media_id, section } => {
            let (meta, chunks, text) = store.read_document(media_id, ctx.tenants, section.as_deref(), 6000)?;
            let mut ids = Vec::new();
            for c in chunks.iter().take(12) {
                ids.push(ctx.registry.add(c, 1.0));
            }
            let obs = format!(
                "read_document({}) — {} — nguồn {}:\n{}",
                media_id,
                meta.file_name,
                ids.iter().map(|i| format!("[{i}]")).collect::<Vec<_>>().join(""),
                text
            );
            Ok(ToolOutcome { observation: obs, summary: format!("đọc {} đoạn của {}", chunks.len(), meta.file_name) })
        }
        ToolCall::Answer {} => Ok(ToolOutcome { observation: String::new(), summary: String::new() }),
    }
}

/// Parsed agent decision.
#[derive(Debug, Clone)]
pub struct Decision {
    pub thought: String,
    pub plan: Vec<String>,
    pub call: ToolCall,
}

/// Robustly parse the model output: tolerate code fences, prose around the
/// JSON object, and aliases (B9.15 "repair malformed tool calls").
pub fn parse_decision(raw: &str) -> Option<Decision> {
    let start = raw.find('{')?;
    let end = raw.rfind('}')?;
    if end <= start {
        return None;
    }
    let mut v: Value = serde_json::from_str(&raw[start..=end]).ok()?;
    let thought = v.get("thought").and_then(|t| t.as_str()).unwrap_or_default().to_string();
    let plan = v
        .get("plan")
        .and_then(|p| p.as_array())
        .map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
        .unwrap_or_default();
    let action = v.get("action").and_then(|a| a.as_str()).unwrap_or("answer").trim().to_lowercase();
    let action = match action.as_str() {
        "search" | "vector_search" | "search_knowledge" => "search_knowledge",
        "find" | "glob" | "find_documents" => "find_documents",
        "grep" | "grep_documents" => "grep_documents",
        "read" | "read_document" => "read_document",
        _ => "answer",
    };
    if v.get("input").map(|i| !i.is_object()).unwrap_or(true) {
        v["input"] = Value::Object(Default::default());
    }
    let normalized = serde_json::json!({"action": action, "input": v["input"].clone()});
    let call: ToolCall = serde_json::from_value(normalized).unwrap_or(ToolCall::Answer {});
    Some(Decision { thought, plan, call })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fenced_json_and_aliases() {
        let d = parse_decision("```json\n{\"thought\":\"t\",\"action\":\"grep\",\"input\":{\"pattern\":\"QT-07\"}}\n```").unwrap();
        assert!(matches!(d.call, ToolCall::GrepDocuments { ref pattern, .. } if pattern == "QT-07"));
    }

    #[test]
    fn bad_input_falls_back_to_answer() {
        let d = parse_decision("{\"action\":\"search_knowledge\",\"input\":{}}").unwrap();
        assert!(matches!(d.call, ToolCall::Answer {}));
    }

    #[test]
    fn plan_is_extracted() {
        let d = parse_decision("{\"plan\":[\"a\",\"b\"],\"action\":\"answer\",\"input\":{}}").unwrap();
        assert_eq!(d.plan, vec!["a", "b"]);
    }
}
