//! Structure-aware chunker for Vietnamese internal documents.
//!
//! Rules (timeline B2.2 / B3.16):
//! * Split on headings: Markdown `#`, `Chương/Phần` (L1), `Mục` (L2), `Điều` (L3),
//!   and short numbered titles `1.`, `1.2.` …
//! * Each chunk carries the heading breadcrumb (`Chương II › Điều 5`) and page.
//! * Tables (consecutive `|` rows) are kept as one block; oversize tables are
//!   split by rows with the header row repeated.
//! * Paragraphs are packed up to `chunk_size` chars with `overlap` chars carried
//!   over inside the same section.

use aic_core::domain::{Chunk, CHUNKER_VERSION};
use regex::Regex;

#[derive(Debug, Clone)]
pub struct ChunkerConfig {
    pub chunk_size: usize,
    pub overlap: usize,
    /// Max characters of one table block; long tables are split by rows with the header row repeated.
    pub table_chunk_size: usize,
}

impl Default for ChunkerConfig {
    fn default() -> Self {
        Self { chunk_size: 1200, overlap: 150, table_chunk_size: 2400 }
    }
}

#[derive(Debug)]
enum Unit {
    Para(String),
    Table(Vec<String>),
}

struct Section {
    breadcrumb: Option<String>,
    page: Option<u32>,
    units: Vec<Unit>,
}

struct HeadingRules {
    md: Regex,
    l1: Regex,
    l2: Regex,
    l3: Regex,
    numbered: Regex,
}

impl HeadingRules {
    fn new() -> Self {
        Self {
            md: Regex::new(r"^(#{1,6})\s+(.+)$").unwrap(),
            l1: Regex::new(r"(?i)^(chương|phần|chapter)\s+[ivxlc\d]+\b").unwrap(),
            l2: Regex::new(r"(?i)^(mục|section)\s+\d+").unwrap(),
            l3: Regex::new(r"(?i)^(điều|article)\s+\d+").unwrap(),
            numbered: Regex::new(r"^(\d+(?:\.\d+)*)\.?\s+\p{Lu}").unwrap(),
        }
    }

    /// Returns `(level, title)` if the line is a heading.
    fn detect(&self, line: &str) -> Option<(usize, String)> {
        if let Some(c) = self.md.captures(line) {
            return Some((c[1].len(), c[2].trim().to_string()));
        }
        if line.chars().count() > 140 {
            return None;
        }
        if self.l1.is_match(line) {
            return Some((1, line.to_string()));
        }
        if self.l2.is_match(line) {
            return Some((2, line.to_string()));
        }
        if self.l3.is_match(line) {
            return Some((3, line.to_string()));
        }
        if line.chars().count() <= 100 && !line.ends_with('.') && !line.ends_with(',') {
            if let Some(c) = self.numbered.captures(line) {
                let depth = c[1].matches('.').count();
                return Some(((2 + depth).min(6), line.to_string()));
            }
        }
        None
    }
}

/// Split extracted text into [`Chunk`]s.
pub fn chunk_document(
    media_id: &str,
    tenant_id: &str,
    file_name: &str,
    text: &str,
    paged: bool,
    cfg: &ChunkerConfig,
) -> Vec<Chunk> {
    let rules = HeadingRules::new();
    let mut sections: Vec<Section> = Vec::new();
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut cur = Section { breadcrumb: None, page: if paged { Some(1) } else { None }, units: Vec::new() };
    let mut para = String::new();
    let mut table: Vec<String> = Vec::new();

    let pages: Vec<&str> = if paged { text.split('\x0c').collect() } else { vec![text] };
    for (pi, page_text) in pages.iter().enumerate() {
        let page_no = if paged { Some(pi as u32 + 1) } else { None };
        for raw in page_text.lines() {
            let line = raw.trim();
            if line.starts_with('|') {
                flush_para(&mut para, &mut cur);
                table.push(line.to_string());
                continue;
            }
            if !table.is_empty() {
                cur.units.push(Unit::Table(std::mem::take(&mut table)));
            }
            if line.is_empty() {
                flush_para(&mut para, &mut cur);
                continue;
            }
            if let Some((level, title)) = rules.detect(line) {
                flush_para(&mut para, &mut cur);
                let next_page = page_no.or(cur.page);
                let finished = std::mem::replace(
                    &mut cur,
                    Section { breadcrumb: None, page: next_page, units: Vec::new() },
                );
                if !finished.units.is_empty() {
                    sections.push(finished);
                }
                while stack.last().map(|(l, _)| *l >= level).unwrap_or(false) {
                    stack.pop();
                }
                stack.push((level, title));
                cur.breadcrumb = Some(stack.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join(" › "));
                continue;
            }
            if cur.units.is_empty() && para.is_empty() {
                cur.page = page_no.or(cur.page);
            }
            if !para.is_empty() {
                para.push(' ');
            }
            para.push_str(line);
        }
        // page boundary closes a paragraph
        flush_para(&mut para, &mut cur);
    }
    if !table.is_empty() {
        cur.units.push(Unit::Table(table));
    }
    flush_para(&mut para, &mut cur);
    if !cur.units.is_empty() {
        sections.push(cur);
    }

    let mut chunks = Vec::new();
    for sec in sections {
        for text in pack(&sec.units, cfg) {
            let ordinal = chunks.len();
            chunks.push(Chunk {
                chunk_id: format!("{media_id}:{ordinal}"),
                media_id: media_id.to_string(),
                tenant_id: tenant_id.to_string(),
                file_name: file_name.to_string(),
                section: sec.breadcrumb.clone(),
                page: sec.page,
                ordinal,
                text,
                chunker_version: CHUNKER_VERSION.to_string(),
            });
        }
    }
    chunks
}

fn flush_para(para: &mut String, sec: &mut Section) {
    let p = para.trim();
    if !p.is_empty() {
        sec.units.push(Unit::Para(p.to_string()));
    }
    para.clear();
}

/// Pack a section's units into chunk texts.
fn pack(units: &[Unit], cfg: &ChunkerConfig) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut buf = String::new();
    let push_buf = |buf: &mut String, out: &mut Vec<String>| {
        let t = buf.trim().to_string();
        if !t.is_empty() {
            out.push(t);
        }
        buf.clear();
    };

    for unit in units {
        match unit {
            Unit::Table(rows) => {
                push_buf(&mut buf, &mut out);
                for block in split_table(rows, cfg.table_chunk_size.max(cfg.chunk_size)) {
                    out.push(block);
                }
            }
            Unit::Para(p) => {
                if buf.chars().count() + p.chars().count() + 1 <= cfg.chunk_size {
                    if !buf.is_empty() {
                        buf.push('\n');
                    }
                    buf.push_str(p);
                    continue;
                }
                // flush and start a new chunk with overlap from the previous one
                let tail = tail_chars(&buf, cfg.overlap);
                push_buf(&mut buf, &mut out);
                if p.chars().count() <= cfg.chunk_size {
                    if !tail.is_empty() {
                        buf.push_str(&tail);
                        buf.push('\n');
                    }
                    buf.push_str(p);
                } else {
                    for piece in split_long(p, cfg.chunk_size, cfg.overlap) {
                        out.push(piece);
                    }
                }
            }
        }
    }
    push_buf(&mut buf, &mut out);
    out
}

fn tail_chars(s: &str, n: usize) -> String {
    if n == 0 {
        return String::new();
    }
    let chars: Vec<char> = s.chars().collect();
    let start = chars.len().saturating_sub(n);
    // start at a word boundary
    let mut tail: String = chars[start..].iter().collect();
    if start > 0 {
        if let Some(i) = tail.find(' ') {
            tail = tail[i + 1..].to_string();
        }
    }
    tail
}

/// Split an oversize paragraph at sentence boundaries where possible.
fn split_long(p: &str, size: usize, overlap: usize) -> Vec<String> {
    let chars: Vec<char> = p.chars().collect();
    let mut out = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let mut end = (start + size).min(chars.len());
        if end < chars.len() {
            if let Some(off) = chars[start..end].iter().rposition(|c| matches!(c, '.' | ';' | '!' | '?')) {
                if off > size / 2 {
                    end = start + off + 1;
                }
            }
        }
        out.push(chars[start..end].iter().collect::<String>().trim().to_string());
        if end >= chars.len() {
            break;
        }
        start = end.saturating_sub(overlap).max(start + 1);
    }
    out
}

/// Keep tables whole; if too large, split by rows repeating the header row.
fn split_table(rows: &[String], max: usize) -> Vec<String> {
    let whole = rows.join("\n");
    if whole.chars().count() <= max || rows.len() < 3 {
        return vec![whole];
    }
    let header = &rows[0];
    let mut out = Vec::new();
    let mut buf = header.clone();
    for row in &rows[1..] {
        if buf.chars().count() + row.chars().count() + 1 > max && buf != *header {
            out.push(std::mem::replace(&mut buf, header.clone()));
        }
        buf.push('\n');
        buf.push_str(row);
    }
    out.push(buf);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breadcrumbs_follow_headings() {
        let text = "QUY ĐỊNH\nChương I Quy định chung\nĐiều 1 Phạm vi\nÁp dụng cho toàn công ty.\nĐiều 2 Đối tượng\nNhân viên chính thức.\nChương II Thực hiện\nĐiều 3 Trách nhiệm\nTrưởng phòng chịu trách nhiệm.";
        let cs = chunk_document("m1", "t1", "qd.txt", text, false, &ChunkerConfig::default());
        let d2 = cs.iter().find(|c| c.text.contains("Nhân viên")).unwrap();
        assert_eq!(d2.section.as_deref(), Some("Chương I Quy định chung › Điều 2 Đối tượng"));
        let d3 = cs.iter().find(|c| c.text.contains("Trưởng phòng")).unwrap();
        assert_eq!(d3.section.as_deref(), Some("Chương II Thực hiện › Điều 3 Trách nhiệm"));
    }

    #[test]
    fn tables_are_not_split() {
        let text = "# Bảng phí\n| Hạng | Phí |\n| A | 1 |\n| B | 2 |\nGhi chú cuối.";
        let cs = chunk_document("m", "t", "f.md", text, false, &ChunkerConfig::default());
        assert!(cs.iter().any(|c| c.text.contains("| A | 1 |") && c.text.contains("| B | 2 |")));
    }

    #[test]
    fn long_paragraph_is_split_with_overlap() {
        let p = "Câu văn mẫu. ".repeat(300);
        let cs = chunk_document("m", "t", "f.txt", &p, false, &ChunkerConfig { chunk_size: 500, overlap: 50, table_chunk_size: 1000 });
        assert!(cs.len() > 3);
        assert!(cs.iter().all(|c| c.text.chars().count() <= 500));
    }

    #[test]
    fn tracks_pdf_pages() {
        let text = "Trang một nội dung\x0cĐiều 9 Thanh toán\nThanh toán trong 30 ngày.";
        let cs = chunk_document("m", "t", "f.pdf", text, true, &ChunkerConfig::default());
        let c = cs.iter().find(|c| c.text.contains("30 ngày")).unwrap();
        assert_eq!(c.page, Some(2));
    }
}
