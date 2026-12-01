//! Citation registry: assigns stable `D1, D2, …` ids to chunks seen during a
//! turn, renders them into the prompt and resolves which ones the answer cited.

use std::collections::HashMap;

use aic_core::{domain::{Chunk, SourceRef}, text::truncate_chars};
use regex::Regex;

#[derive(Default, Clone)]
pub struct SourceRegistry {
    order: Vec<(SourceRef, String)>,
    ordinals: HashMap<String, usize>,
    by_chunk: HashMap<String, usize>,
    /// Metadata facts from folder/file tools (counts, listings) — given to the answer writer verbatim.
    facts: Vec<String>,
}

impl SourceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_fact(&mut self, fact: String) {
        if !fact.trim().is_empty() && !self.facts.contains(&fact) {
            self.facts.push(fact);
        }
    }

    pub fn facts(&self) -> &[String] {
        &self.facts
    }

    /// Register a chunk; returns its `D<n>` id (deduplicated by chunk id).
    pub fn add(&mut self, chunk: &Chunk, score: f32) -> String {
        if let Some(&i) = self.by_chunk.get(&chunk.chunk_id) {
            return self.order[i].0.source_id.clone();
        }
        let id = format!("D{}", self.order.len() + 1);
        let src = SourceRef {
            source_id: id.clone(),
            media_id: chunk.media_id.clone(),
            tenant_id: chunk.tenant_id.clone(),
            file_name: chunk.file_name.clone(),
            section: chunk.section.clone(),
            page: chunk.page,
            snippet: truncate_chars(&chunk.text, 400),
            score,
        };
        self.ordinals.insert(id.clone(), chunk.ordinal);
        self.by_chunk.insert(chunk.chunk_id.clone(), self.order.len());
        self.order.push((src, chunk.text.clone()));
        id
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn all(&self) -> Vec<SourceRef> {
        self.order.iter().map(|(s, _)| s.clone()).collect()
    }

    /// Render sources for the answer prompt, bounded by `max_chars`.
    /// Sources are grouped per document (in first-seen order) so the model sees
    /// that e.g. a document header and its "Điều 5" belong to the same file.
    pub fn render_context(&self, max_chars: usize) -> String {
        let mut files: Vec<&str> = Vec::new();
        for (src, _) in &self.order {
            if !files.contains(&src.media_id.as_str()) {
                files.push(&src.media_id);
            }
        }
        let mut out = String::new();
        let mut used = 0usize;
        'outer: for media_id in files {
            let mut group: Vec<&(SourceRef, String)> = self.order.iter().filter(|(s, _)| s.media_id == media_id).collect();
            // original reading order inside the document
            group.sort_by_key(|(s, _)| self.ordinals.get(&s.source_id).copied().unwrap_or(usize::MAX));
            let header = format!("=== TÀI LIỆU: {} ===
", group[0].0.file_name);
            out.push_str(&header);
            used += header.chars().count();
            for (src, text) in group {
                // contextual header: the leaf heading is written as part of the passage
                let heading = src
                    .section
                    .as_deref()
                    .map(|s| format!("### {}
", s.rsplit(" › ").next().unwrap_or(s)))
                    .unwrap_or_default();
                let page = src.page.map(|p| format!(" (trang {p})")).unwrap_or_default();
                let path = src.section.as_deref().unwrap_or("đầu văn bản");
                let block = format!("[{}] Vị trí: {}{}
{}{}

", src.source_id, path, page, heading, text.trim());
                let n = block.chars().count();
                if used + n > max_chars && used > 0 {
                    break 'outer;
                }
                used += n;
                out.push_str(&block);
            }
        }
        out
    }

    /// Sources actually cited as `[Dn]` in `answer`, in first-citation order.
    pub fn cited(&self, answer: &str) -> Vec<SourceRef> {
        let re = Regex::new(r"\[D(\d+)\]").unwrap();
        let mut seen = Vec::new();
        for cap in re.captures_iter(answer) {
            let id = format!("D{}", &cap[1]);
            if !seen.contains(&id) {
                seen.push(id);
            }
        }
        seen.iter().filter_map(|id| self.order.iter().find(|(s, _)| &s.source_id == id).map(|(s, _)| s.clone())).collect()
    }

    /// Citations in the answer that do not exist in the registry (fabricated).
    pub fn invalid_citations(&self, answer: &str) -> Vec<String> {
        let re = Regex::new(r"\[D(\d+)\]").unwrap();
        re.captures_iter(answer)
            .map(|c| format!("D{}", &c[1]))
            .filter(|id| !self.order.iter().any(|(s, _)| &s.source_id == id))
            .collect()
    }
}
