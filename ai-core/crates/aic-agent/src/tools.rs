//! Agent tools over the internal knowledge store (timeline B9.6–B9.9).
//! Every tool receives the caller's tenant list ⇒ permission filtering happens
//! right after retrieval, before anything reaches the LLM (B10.8).

use aic_core::{domain::ReadScope, text::truncate_chars, AicResult};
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
    BrowseFolder { #[serde(default)] folder: Option<String> },
    Answer {},
}

impl ToolCall {
    pub fn name(&self) -> &'static str {
        match self {
            ToolCall::SearchKnowledge { .. } => "search_knowledge",
            ToolCall::FindDocuments { .. } => "find_documents",
            ToolCall::GrepDocuments { .. } => "grep_documents",
            ToolCall::ReadDocument { .. } => "read_document",
            ToolCall::BrowseFolder { .. } => "browse_folder",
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
            ToolCall::BrowseFolder { folder } => format!("browse:{}", aic_core::text::fold(folder.as_deref().unwrap_or("").trim())),
            ToolCall::Answer {} => "answer".into(),
        }
    }

    pub fn status_label(&self) -> (&'static str, String) {
        match self {
            ToolCall::SearchKnowledge { query, .. } => ("searching", format!("Đang tìm tài liệu: {query}")),
            ToolCall::FindDocuments { name } => ("finding", format!("Đang tìm file: {name}")),
            ToolCall::GrepDocuments { pattern, .. } => ("grepping", format!("Đang tìm chính xác: {pattern}")),
            ToolCall::ReadDocument { .. } => ("reading", "Đang đọc tài liệu".to_string()),
            ToolCall::BrowseFolder { folder } => ("browsing", match folder.as_deref() {
                Some(f) if !f.trim().is_empty() => format!("Đang xem thư mục: {f}"),
                _ => "Đang thống kê kho tài liệu".to_string(),
            }),
            ToolCall::Answer {} => ("writing", "Đang viết câu trả lời".to_string()),
        }
    }
}

/// Result of one tool execution: text the agent sees + a short UI summary + optional facts.
pub struct ToolOutcome {
    pub observation: String,
    pub summary: String,
    /// Metadata facts (counts, folder listings, file lists) handed to the answer writer verbatim —
    /// the writer only sees cited passages otherwise and would "count" citations instead.
    pub facts: Option<String>,
}

pub struct ToolContext<'a> {
    pub retriever: &'a Retriever,
    pub scope: &'a ReadScope,
    pub registry: &'a mut SourceRegistry,
}

const OBS_SNIPPET: usize = 500;
const FIND_LIMIT: usize = 15;
const BROWSE_FILES: usize = 30;
const BROWSE_SUBFOLDERS: usize = 40;

/// Human/LLM-readable folder statistics. Counts include only documents the reader may open.
fn render_folder_info(requested: Option<&str>, info: &aic_rag::store::FolderInfo) -> String {
    let mut s = String::new();
    let requested = requested.map(str::trim).filter(|r| !r.is_empty());
    match (&info.folder, requested) {
        (None, Some(r)) => {
            s.push_str(&format!("browse_folder(\"{r}\"): không có thư mục nào khớp tên này trong phạm vi người dùng được xem.\n"));
            return s;
        }
        (Some(f), _) => s.push_str(&format!("Thư mục: {f}\n")),
        (None, None) => s.push_str("Toàn bộ kho tài liệu người dùng được xem:\n"),
    }
    if !info.candidates.is_empty() {
        s.push_str(&format!("Các thư mục khác cũng khớp tên (hỏi lại người dùng nếu cần): {}\n", info.candidates.join(" | ")));
    }
    s.push_str(&format!("Tổng số tài liệu đã đánh chỉ mục (tính cả thư mục con): {}\n", info.documents));
    if !info.subfolders.is_empty() {
        s.push_str(&format!("Thư mục con trực tiếp ({}):\n", info.subfolders.len()));
        for c in info.subfolders.iter().take(BROWSE_SUBFOLDERS) {
            s.push_str(&format!("- {} — {} tài liệu\n", c.name, c.documents));
        }
        if info.subfolders.len() > BROWSE_SUBFOLDERS {
            s.push_str(&format!("- … và {} thư mục con khác\n", info.subfolders.len() - BROWSE_SUBFOLDERS));
        }
    }
    if !info.by_type.is_empty() {
        let t: Vec<String> = info.by_type.iter().map(|c| format!("{} {}", c.documents, c.name)).collect();
        s.push_str(&format!("Theo loại file: {}\n", t.join(", ")));
    }
    if info.files_direct > 0 {
        s.push_str(&format!("Tài liệu nằm trực tiếp trong thư mục này ({}):\n", info.files_direct));
        for d in &info.files {
            s.push_str(&format!("- {} (media_id={})\n", d.file_name, d.media_id));
        }
        if info.files_direct > info.files.len() {
            s.push_str(&format!("- … và {} tài liệu khác\n", info.files_direct - info.files.len()));
        }
    }
    for st in &info.sync {
        s.push_str(&format!(
            "Đồng bộ kho '{}': đã xử lý {} file (đánh chỉ mục được {}, {} file không đọc được chữ — chủ yếu PDF scan cần OCR){}. \
             Chỉ tính các loại pdf/docx/xlsx/pptx; doc, xls, ảnh, video… không được đánh chỉ mục.\n",
            st.tenant,
            st.processed,
            st.indexed,
            st.failed,
            st.last_run.as_deref().map(|t| format!(", lần chạy xong gần nhất {t}")).unwrap_or_else(|| ", lượt đồng bộ đầu tiên chưa xong".into())
        ));
    }
    s
}

pub async fn execute(call: &ToolCall, ctx: ToolContext<'_>) -> AicResult<ToolOutcome> {
    match call {
        ToolCall::SearchKnowledge { query, k } => {
            let k = k.unwrap_or(ctx.retriever.default_k()).clamp(1, 12);
            let hits = ctx.retriever.retrieve(query, ctx.scope, k).await?;
            if hits.is_empty() {
                return Ok(ToolOutcome {
                    observation: format!("search_knowledge(\"{query}\"): không có kết quả."),
                    summary: "0 kết quả".into(),
                    facts: None,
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
            Ok(ToolOutcome { observation: obs, summary: format!("{} đoạn liên quan", hits.len()), facts: None })
        }
        ToolCall::FindDocuments { name } => {
            let docs = ctx.retriever.find_documents(name, ctx.scope, FIND_LIMIT).await?;
            let more = if docs.len() >= FIND_LIMIT { " (có thể còn nữa — dùng browse_folder để đếm đủ)" } else { "" };
            let mut obs = format!("find_documents(\"{name}\") → {} file khớp tên{more}:\n", docs.len());
            for d in &docs {
                obs.push_str(&format!(
                    "- {} (media_id={}, {} đoạn){}\n",
                    d.file_name,
                    d.media_id,
                    d.chunk_count,
                    d.path.as_deref().map(|p| format!(", đường dẫn: {p}")).unwrap_or_default()
                ));
            }
            Ok(ToolOutcome { summary: format!("{} file", docs.len()), facts: Some(obs.clone()), observation: obs })
        }
        ToolCall::BrowseFolder { folder } => {
            let info = ctx.retriever.browse(ctx.scope, folder.as_deref(), BROWSE_FILES).await?;
            let obs = render_folder_info(folder.as_deref(), &info);
            let not_found = info.folder.is_none() && folder.as_deref().is_some_and(|f| !f.trim().is_empty());
            let summary = match &info.folder {
                Some(f) => format!("{} tài liệu trong {}", info.documents, f.rsplit(" › ").next().unwrap_or(f)),
                None if not_found => "không tìm thấy thư mục".to_string(),
                None => format!("{} tài liệu", info.documents),
            };
            // a miss is useful to the planner (try another name) but must not reach the answer writer as data
            let facts = (!not_found).then(|| obs.clone());
            Ok(ToolOutcome { summary, facts, observation: obs })
        }
        ToolCall::GrepDocuments { pattern, regex } => {
            let matches = ctx.retriever.grep(pattern, ctx.scope, regex.unwrap_or(false), 12).await?;
            let mut obs = format!("grep_documents(\"{pattern}\") → {} chỗ:\n", matches.len());
            for (m, chunk) in &matches {
                let id = ctx.registry.add(chunk, 1.0);
                obs.push_str(&format!(
                    "[{id}] {} (media_id={}){}{}: …{}…\n",
                    m.file_name,
                    m.media_id,
                    m.section.as_deref().map(|s| format!(" › {s}")).unwrap_or_default(),
                    m.page.map(|p| format!(" › tr.{p}")).unwrap_or_default(),
                    m.context.replace('\n', " ")
                ));
            }
            Ok(ToolOutcome { observation: obs, summary: format!("{} chỗ khớp", matches.len()), facts: None })
        }
        ToolCall::ReadDocument { media_id, section } => {
            let (meta, chunks, text) = ctx.retriever.read_document(media_id, ctx.scope, section.as_deref(), 6000).await?;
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
            Ok(ToolOutcome { observation: obs, summary: format!("đọc {} đoạn của {}", chunks.len(), meta.file_name), facts: None })
        }
        ToolCall::Answer {} => Ok(ToolOutcome { observation: String::new(), summary: String::new(), facts: None }),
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
            "browse" | "browse_folder" | "ls" | "list_folder" | "stats" | "document_stats" | "count" => "browse_folder",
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
