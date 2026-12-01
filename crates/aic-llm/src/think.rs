//! Splits a token stream into reasoning (`<think>…</think>`) and answer text.
//! Tags may be split across deltas, so we keep a small carry buffer.

#[derive(Debug, Clone, PartialEq)]
pub enum ThinkPiece {
    Reasoning(String),
    Text(String),
}

#[derive(Default)]
pub struct ThinkSplitter {
    in_think: bool,
    carry: String,
}

const OPEN: &str = "<think>";
const CLOSE: &str = "</think>";

impl ThinkSplitter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, delta: &str) -> Vec<ThinkPiece> {
        self.carry.push_str(delta);
        let mut out = Vec::new();
        loop {
            let tag = if self.in_think { CLOSE } else { OPEN };
            if let Some(idx) = self.carry.find(tag) {
                let before: String = self.carry[..idx].to_string();
                self.emit(&mut out, before);
                self.carry.drain(..idx + tag.len());
                self.in_think = !self.in_think;
                continue;
            }
            // keep a possible partial tag at the end
            let keep = partial_suffix(&self.carry, tag);
            let emit_len = self.carry.len() - keep;
            if emit_len > 0 {
                let piece: String = self.carry[..emit_len].to_string();
                self.emit(&mut out, piece);
                self.carry.drain(..emit_len);
            }
            break;
        }
        out
    }

    pub fn finish(&mut self) -> Vec<ThinkPiece> {
        let rest = std::mem::take(&mut self.carry);
        let mut out = Vec::new();
        self.emit(&mut out, rest);
        out
    }

    fn emit(&self, out: &mut Vec<ThinkPiece>, s: String) {
        if s.is_empty() {
            return;
        }
        out.push(if self.in_think { ThinkPiece::Reasoning(s) } else { ThinkPiece::Text(s) });
    }
}

/// Length of the longest suffix of `s` that is a proper prefix of `tag`.
fn partial_suffix(s: &str, tag: &str) -> usize {
    for len in (1..tag.len()).rev() {
        if s.len() >= len && s.is_char_boundary(s.len() - len) && tag.starts_with(&s[s.len() - len..]) {
            return len;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_across_deltas() {
        let mut s = ThinkSplitter::new();
        let mut all = Vec::new();
        for d in ["<thi", "nk>abc</th", "ink>Xin ", "chào"] {
            all.extend(s.push(d));
        }
        all.extend(s.finish());
        let reasoning: String =
            all.iter().filter_map(|p| if let ThinkPiece::Reasoning(r) = p { Some(r.as_str()) } else { None }).collect();
        let text: String =
            all.iter().filter_map(|p| if let ThinkPiece::Text(t) = p { Some(t.as_str()) } else { None }).collect();
        assert_eq!(reasoning, "abc");
        assert_eq!(text, "Xin chào");
    }
}
