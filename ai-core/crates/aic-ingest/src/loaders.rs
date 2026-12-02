//! Format loaders. Everything is pure Rust so the service builds without a C
//! toolchain. Output is lightweight Markdown: `#` headings, `|` table rows and
//! a form-feed (`\x0c`) between PDF pages so the chunker can track page numbers.

use std::io::{Cursor, Read};

use aic_core::{text::normalize, AicError, AicResult};
use quick_xml::{events::Event, Reader};
use regex::Regex;

#[derive(Debug, Clone)]
pub struct ExtractedDoc {
    pub text: String,
    /// True when pages are separated by `\x0c`.
    pub paged: bool,
    /// Spreadsheets: every sheet with all its rows (cells as strings) — for the full-text tier.
    pub sheets: Vec<SheetData>,
}

#[derive(Debug, Clone)]
pub struct SheetData {
    pub name: String,
    pub rows: Vec<Vec<String>>,
}

pub fn extract(file_name: &str, bytes: &[u8]) -> AicResult<ExtractedDoc> {
    let ext = file_name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let doc = match ext.as_str() {
        "txt" | "md" | "markdown" | "csv" | "json" => ExtractedDoc { text: decode_text(bytes), paged: false, sheets: vec![] },
        "html" | "htm" => ExtractedDoc { text: html_to_text(&decode_text(bytes)), paged: false, sheets: vec![] },
        "docx" => ExtractedDoc { text: docx(bytes)?, paged: false, sheets: vec![] },
        "pptx" => ExtractedDoc { text: pptx(bytes)?, paged: false, sheets: vec![] },
        "xlsx" => {
            let (text, sheets) = xlsx(bytes)?;
            ExtractedDoc { text, paged: false, sheets }
        }
        "pdf" => ExtractedDoc { text: pdf(bytes)?, paged: true, sheets: vec![] },
        other => return Err(AicError::UnsupportedFormat(other.to_string())),
    };
    let text = normalize(&doc.text);
    if text.trim().is_empty() {
        return Err(AicError::Parse(format!("{file_name}: no extractable text (scanned PDF needs OCR — timeline B3.14)")));
    }
    // OCR output (Markdown) separates pages with form feeds too
    let paged = doc.paged || text.contains('\x0c');
    Ok(ExtractedDoc { text, paged, ..doc })
}

fn decode_text(bytes: &[u8]) -> String {
    let b = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    String::from_utf8_lossy(b).into_owned()
}

fn html_to_text(html: &str) -> String {
    let re_block = Regex::new(r"(?is)<(script|style|nav|footer|head)[^>]*>.*?</(script|style|nav|footer|head)>").unwrap();
    let s = re_block.replace_all(html, " ");
    let re_h = Regex::new(r"(?i)<h([1-6])[^>]*>").unwrap();
    let s = re_h.replace_all(&s, |c: &regex::Captures| format!("\n{} ", "#".repeat(c[1].parse::<usize>().unwrap_or(1))));
    let re_br = Regex::new(r"(?i)</(p|div|li|tr|h[1-6])>|<br\s*/?>").unwrap();
    let s = re_br.replace_all(&s, "\n");
    let re_td = Regex::new(r"(?i)</t[dh]>").unwrap();
    let s = re_td.replace_all(&s, " | ");
    let re_tag = Regex::new(r"<[^>]+>").unwrap();
    let s = re_tag.replace_all(&s, "");
    s.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
}

fn zip_entry(archive: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str) -> Option<String> {
    let mut f = archive.by_name(name).ok()?;
    let mut s = String::new();
    f.read_to_string(&mut s).ok()?;
    Some(s)
}

fn open_zip(bytes: &[u8]) -> AicResult<zip::ZipArchive<Cursor<&[u8]>>> {
    zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| AicError::Parse(format!("corrupt office file: {e}")))
}

fn local(name: &[u8]) -> &[u8] {
    match name.iter().position(|&b| b == b':') {
        Some(i) => &name[i + 1..],
        None => name,
    }
}

/// DOCX: paragraphs, heading styles → `#`, tables → `| a | b |` rows.
fn docx(bytes: &[u8]) -> AicResult<String> {
    let mut zip = open_zip(bytes)?;
    let xml = zip_entry(&mut zip, "word/document.xml").ok_or_else(|| AicError::Parse("missing word/document.xml".into()))?;
    let mut reader = Reader::from_str(&xml);
    let mut out = String::new();
    let mut para = String::new();
    let mut heading: Option<usize> = None;
    let mut in_text = false;
    let mut cells: Vec<String> = Vec::new();
    let mut table_depth = 0usize;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => match local(e.name().as_ref()) {
                b"t" => in_text = true,
                b"tab" => para.push(' '),
                b"br" => para.push('\n'),
                b"tbl" => table_depth += 1,
                b"tc" => cells.push(String::new()),
                b"pStyle" => {
                    for a in e.attributes().flatten() {
                        if local(a.key.as_ref()) == b"val" {
                            let v = String::from_utf8_lossy(&a.value).to_lowercase();
                            if v.starts_with("heading") || v.starts_with("title") || v.contains("heading") {
                                let lvl = v.chars().filter(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(1);
                                heading = Some(lvl.clamp(1, 6));
                            }
                        }
                    }
                }
                _ => {}
            },
            Ok(Event::Text(t)) if in_text => para.push_str(&t.unescape().unwrap_or_default()),
            Ok(Event::End(e)) => match local(e.name().as_ref()) {
                b"t" => in_text = false,
                b"p" => {
                    let p = para.trim().to_string();
                    para.clear();
                    if table_depth > 0 {
                        if let Some(last) = cells.last_mut() {
                            if !last.is_empty() {
                                last.push(' ');
                            }
                            last.push_str(&p);
                        }
                    } else if !p.is_empty() {
                        if let Some(l) = heading.take() {
                            out.push_str(&format!("\n{} {}\n", "#".repeat(l), p));
                        } else {
                            out.push_str(&p);
                            out.push('\n');
                        }
                    }
                    heading = None;
                }
                b"tc" => {}
                b"tr" => {
                    if !cells.is_empty() {
                        out.push_str(&format!("| {} |\n", cells.join(" | ")));
                        cells.clear();
                    }
                }
                b"tbl" => {
                    table_depth = table_depth.saturating_sub(1);
                    out.push('\n');
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(e) => return Err(AicError::Parse(format!("docx xml: {e}"))),
            _ => {}
        }
    }
    Ok(out)
}

/// PPTX: one `## Slide N` section per slide, all `a:t` runs.
fn pptx(bytes: &[u8]) -> AicResult<String> {
    let mut zip = open_zip(bytes)?;
    let mut slides: Vec<(usize, String)> = (0..zip.len())
        .filter_map(|i| zip.by_index(i).ok().map(|f| f.name().to_string()))
        .filter(|n| n.starts_with("ppt/slides/slide") && n.ends_with(".xml"))
        .filter_map(|n| {
            let num = n.trim_start_matches("ppt/slides/slide").trim_end_matches(".xml").parse().ok()?;
            Some((num, n))
        })
        .collect();
    slides.sort();
    let mut out = String::new();
    for (num, name) in slides {
        let Some(xml) = zip_entry(&mut zip, &name) else { continue };
        out.push_str(&format!("\n## Slide {num}\n"));
        let mut reader = Reader::from_str(&xml);
        let mut in_t = false;
        loop {
            match reader.read_event() {
                Ok(Event::Start(e)) if local(e.name().as_ref()) == b"t" => in_t = true,
                Ok(Event::End(e)) => match local(e.name().as_ref()) {
                    b"t" => in_t = false,
                    b"p" => out.push('\n'),
                    _ => {}
                },
                Ok(Event::Text(t)) if in_t => out.push_str(&t.unescape().unwrap_or_default()),
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
    }
    Ok(out)
}

/// XLSX: each sheet as `## Sheet N` followed by `| c1 | c2 |` rows.
fn xlsx(bytes: &[u8]) -> AicResult<(String, Vec<SheetData>)> {
    let mut zip = open_zip(bytes)?;
    let mut shared: Vec<String> = Vec::new();
    if let Some(xml) = zip_entry(&mut zip, "xl/sharedStrings.xml") {
        let mut reader = Reader::from_str(&xml);
        let mut cur = String::new();
        let mut in_t = false;
        loop {
            match reader.read_event() {
                Ok(Event::Start(e)) if local(e.name().as_ref()) == b"t" => in_t = true,
                Ok(Event::Text(t)) if in_t => cur.push_str(&t.unescape().unwrap_or_default()),
                Ok(Event::End(e)) => match local(e.name().as_ref()) {
                    b"t" => in_t = false,
                    b"si" => shared.push(std::mem::take(&mut cur)),
                    _ => {}
                },
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
    }
    let mut sheets: Vec<(usize, String)> = (0..zip.len())
        .filter_map(|i| zip.by_index(i).ok().map(|f| f.name().to_string()))
        .filter(|n| n.starts_with("xl/worksheets/sheet") && n.ends_with(".xml"))
        .filter_map(|n| Some((n.trim_start_matches("xl/worksheets/sheet").trim_end_matches(".xml").parse().ok()?, n)))
        .collect();
    sheets.sort();
    let mut out = String::new();
    let mut sheet_data: Vec<SheetData> = Vec::new();
    for (num, name) in sheets {
        let Some(xml) = zip_entry(&mut zip, &name) else { continue };
        // rows are collected first so the sheet heading can state the row count
        let mut rows_out: Vec<Vec<String>> = Vec::new();
        let mut reader = Reader::from_str(&xml);
        let mut row: Vec<String> = Vec::new();
        let mut cell_is_shared = false;
        let mut in_v = false;
        let mut cell = String::new();
        loop {
            match reader.read_event() {
                Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                    b"c" => {
                        cell_is_shared = e
                            .attributes()
                            .flatten()
                            .any(|a| a.key.as_ref() == b"t" && a.value.as_ref() == b"s");
                        cell.clear();
                    }
                    b"v" | b"t" => in_v = true,
                    _ => {}
                },
                Ok(Event::Text(t)) if in_v => cell.push_str(&t.unescape().unwrap_or_default()),
                Ok(Event::End(e)) => match local(e.name().as_ref()) {
                    b"v" | b"t" => in_v = false,
                    b"c" => {
                        let val = if cell_is_shared {
                            cell.trim().parse::<usize>().ok().and_then(|i| shared.get(i).cloned()).unwrap_or_default()
                        } else {
                            cell.clone()
                        };
                        row.push(val);
                    }
                    b"row" => {
                        if row.iter().any(|c| !c.trim().is_empty()) {
                            rows_out.push(row.iter().map(|c| normalize(c.trim())).collect());
                        }
                        row.clear();
                    }
                    _ => {}
                },
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
        if rows_out.is_empty() {
            continue;
        }
        // heading with the row count (first row is usually the header) — answers "how many rows" and
        // becomes the breadcrumb of every block of this sheet
        out.push_str(&format!("\n## Sheet {num} — {} dòng\n", rows_out.len()));
        for r in &rows_out {
            out.push_str(&format!("| {} |\n", r.join(" | ")));
        }
        sheet_data.push(SheetData { name: format!("Sheet {num}"), rows: rows_out });
    }
    Ok((out, sheet_data))
}

/// PDF with a text layer. Scanned PDFs return empty text → caller reports
/// "needs OCR" (OCR pipeline is timeline B3.14).
fn pdf(bytes: &[u8]) -> AicResult<String> {
    let owned = bytes.to_vec();
    // pdf-extract can panic on exotic files: isolate it.
    let res = std::panic::catch_unwind(move || pdf_extract::extract_text_from_mem(&owned));
    match res {
        Ok(Ok(t)) => Ok(t),
        Ok(Err(e)) => Err(AicError::Parse(format!("pdf: {e}"))),
        Err(_) => Err(AicError::Parse("pdf: parser panicked (corrupt or encrypted file)".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_headings_and_tables() {
        let t = html_to_text("<h2>Mục 1</h2><p>Nội dung</p><table><tr><td>a</td><td>b</td></tr></table>");
        assert!(t.contains("## Mục 1"));
        assert!(t.contains("a | b"));
    }

    #[test]
    fn rejects_unknown() {
        assert!(extract("x.exe", b"abc").is_err());
    }

    #[test]
    fn ocr_markdown_keeps_page_breaks() {
        // OCR sidecar of a scanned PDF: pages separated by form feeds must survive normalisation
        let d = extract("scan.pdf.md", "# Trang một\nNội dung\x0c## Điều 2\nTrang hai".as_bytes()).unwrap();
        assert!(d.paged);
        assert_eq!(d.text.split('\x0c').count(), 2);
    }
}
