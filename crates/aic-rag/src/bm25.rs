//! In-memory BM25 index over chunk texts (Okapi BM25, k1=1.2, b=0.75).
//! Rebuilt from the store on mutation — fine up to ~10^5 chunks. Production
//! swaps this for Qdrant sparse vectors behind the same `KnowledgeStore` API.

use std::collections::HashMap;

use aic_core::text::terms;

const K1: f32 = 1.2;
const B: f32 = 0.75;

#[derive(Default)]
pub struct Bm25Index {
    postings: HashMap<String, Vec<(u32, u16)>>,
    doc_len: Vec<u32>,
    avgdl: f32,
}

impl Bm25Index {
    pub fn build<'a>(texts: impl Iterator<Item = &'a str>) -> Self {
        let mut idx = Bm25Index::default();
        let mut total = 0u64;
        for (i, text) in texts.enumerate() {
            let ts = terms(text);
            idx.doc_len.push(ts.len() as u32);
            total += ts.len() as u64;
            let mut tf: HashMap<String, u16> = HashMap::new();
            for t in ts {
                *tf.entry(t).or_default() += 1;
            }
            for (t, f) in tf {
                idx.postings.entry(t).or_default().push((i as u32, f));
            }
        }
        idx.avgdl = if idx.doc_len.is_empty() { 0.0 } else { total as f32 / idx.doc_len.len() as f32 };
        idx
    }

    /// Score documents allowed by `filter`; returns top `k` `(doc_index, score)`.
    pub fn search(&self, query: &str, k: usize, filter: impl Fn(usize) -> bool) -> Vec<(usize, f32)> {
        let n = self.doc_len.len() as f32;
        if n == 0.0 {
            return vec![];
        }
        let mut qterms = terms(query);
        qterms.sort();
        qterms.dedup();
        let mut scores: HashMap<u32, f32> = HashMap::new();
        for t in &qterms {
            let Some(plist) = self.postings.get(t) else { continue };
            let df = plist.len() as f32;
            let idf = ((n - df + 0.5) / (df + 0.5) + 1.0).ln();
            // bigrams are rarer and more specific — small boost
            let weight = if t.contains('_') { 1.3 } else { 1.0 };
            for &(doc, tf) in plist {
                if !filter(doc as usize) {
                    continue;
                }
                let dl = self.doc_len[doc as usize] as f32;
                let tf = tf as f32;
                let s = idf * (tf * (K1 + 1.0)) / (tf + K1 * (1.0 - B + B * dl / self.avgdl.max(1.0)));
                *scores.entry(doc).or_default() += s * weight;
            }
        }
        let mut v: Vec<(usize, f32)> = scores.into_iter().map(|(d, s)| (d as usize, s)).collect();
        v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        v.truncate(k);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_relevant_first_and_ignores_accents() {
        let docs = ["Quy trình mua hàng gồm 5 bước", "Chính sách nghỉ phép năm", "Mua sắm thiết bị văn phòng"];
        let idx = Bm25Index::build(docs.iter().copied());
        let hits = idx.search("quy trinh mua hang", 3, |_| true);
        assert_eq!(hits[0].0, 0);
        let hits = idx.search("nghi phep", 3, |_| true);
        assert_eq!(hits[0].0, 1);
    }

    #[test]
    fn respects_filter() {
        let idx = Bm25Index::build(["nghỉ phép", "nghỉ phép năm"].into_iter());
        let hits = idx.search("nghỉ phép", 5, |d| d == 1);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, 1);
    }
}
