//! Vietnamese-aware text utilities.
//!
//! Vietnamese is written as space-separated syllables with diacritics; users
//! frequently type without accents. We therefore index:
//!  * folded unigrams  (`quy trinh`)  — accent-insensitive recall
//!  * folded bigrams   (`quy_trinh`) — approximates multi-syllable words
//!
//! The same functions are used for queries so both sides match.

use unicode_normalization::UnicodeNormalization;

/// Unicode NFC + collapse whitespace.
pub fn normalize(s: &str) -> String {
    let nfc: String = s.nfc().collect();
    let mut out = String::with_capacity(nfc.len());
    let mut prev_space = false;
    for ch in nfc.chars() {
        // keep newlines and form feeds (page breaks of PDFs / OCR output — the chunker counts pages on them)
        if ch.is_whitespace() && ch != '\n' && ch != '\x0c' {
            if !prev_space {
                out.push(' ');
            }
            prev_space = true;
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out
}

/// Remove Vietnamese diacritics and lowercase: `Điều khoản` → `dieu khoan`.
pub fn fold(s: &str) -> String {
    s.nfd()
        .filter(|c| !is_combining_mark(*c))
        .map(|c| match c {
            'đ' | 'Đ' => 'd',
            other => other,
        })
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn is_combining_mark(c: char) -> bool {
    matches!(c as u32, 0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
}

/// Split folded text into word tokens (letters/digits, keeping codes like `qt-07`).
pub fn words(folded: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = folded.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let keep_joiner = (c == '-' || c == '/' || c == '.')
            && !cur.is_empty()
            && chars.get(i + 1).map(|n| n.is_alphanumeric()).unwrap_or(false)
            && cur.chars().any(|x| x.is_ascii_digit() || x.is_ascii_uppercase() || x.is_alphabetic());
        if c.is_alphanumeric() || keep_joiner {
            cur.push(c);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Very common Vietnamese function words carry little signal for ranking.
const STOPWORDS: &[&str] = &[
    "va", "la", "cua", "co", "cac", "nhung", "duoc", "cho", "trong", "voi", "mot", "nay", "khi", "thi",
    "de", "o", "tai", "ve", "nhu", "theo", "tu", "da", "se", "dang", "khong", "hay", "hoac", "ma", "nao",
    "gi", "the", "ra", "vao", "len", "a", "an", "the", "of", "to", "and", "is", "in",
];

pub fn is_stopword(w: &str) -> bool {
    STOPWORDS.contains(&w)
}

/// Index/query terms: folded unigrams (minus stopwords) + folded bigrams.
pub fn terms(s: &str) -> Vec<String> {
    let folded = fold(&normalize(s));
    let ws = words(&folded);
    let mut out: Vec<String> = ws.iter().filter(|w| !is_stopword(w)).cloned().collect();
    for pair in ws.windows(2) {
        out.push(format!("{}_{}", pair[0], pair[1]));
    }
    out
}

/// Truncate on a char boundary, appending `…` when cut.
pub fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_vietnamese() {
        assert_eq!(fold("Điều khoản Mua hàng"), "dieu khoan mua hang");
        assert_eq!(fold("Quy trình ỨNG"), "quy trinh ung");
    }

    #[test]
    fn keeps_codes() {
        let w = words(&fold("Xem QT-07 và 123/QĐ-AITS, Điều 5.2"));
        assert!(w.contains(&"qt-07".to_string()));
        assert!(w.contains(&"123/qd-aits".to_string()));
        assert!(w.contains(&"5.2".to_string()));
    }

    #[test]
    fn terms_include_bigrams() {
        let t = terms("quy trình mua hàng");
        assert!(t.contains(&"quy_trinh".to_string()));
        assert!(t.contains(&"mua".to_string()));
    }
}
