//! Golden-set evaluation (timeline B4.2 / B5.4): recall@k, citation presence,
//! correct refusal for out-of-scope questions, optional LLM-judge faithfulness.
//! Results are written to `eval/results/<timestamp>.json` for baseline diffs.

use aic_core::{domain::ChatMessage, text::fold};
use aic_llm::{ChatOptions, LlmClient};
use aic_rag::{RagPipeline, Retriever};
use anyhow::Context;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
struct Case {
    id: String,
    question: String,
    #[serde(default)]
    expected_files: Vec<String>,
    #[serde(default)]
    expect_refusal: bool,
    #[serde(default)]
    category: Option<String>,
}

#[derive(Debug, Serialize)]
struct CaseResult {
    id: String,
    category: Option<String>,
    recall_hit: Option<bool>,
    has_citation: bool,
    refused: bool,
    refusal_correct: Option<bool>,
    faithfulness: Option<f32>,
    answer: String,
}

const REFUSAL_MARKERS: &[&str] = &["khong tim thay", "khong co thong tin", "khong co trong tai lieu"];

pub async fn run(
    file: &str,
    tenants: &[String],
    judge: bool,
    retriever: &Retriever,
    pipeline: &RagPipeline,
    llm: &LlmClient,
) -> anyhow::Result<()> {
    let raw = std::fs::read_to_string(file).with_context(|| format!("read {file}"))?;
    let cases: Vec<Case> = raw
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with("//"))
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()
        .context("parse golden jsonl")?;
    let k = retriever.default_k();
    println!("Evaluating {} cases (k={k}) …\n", cases.len());
    println!("{:<8} {:<14} {:>7} {:>9} {:>8} {:>7}", "id", "category", "recall", "citation", "refusal", "faith");
    let mut results = Vec::new();
    for c in &cases {
        let hits = retriever.retrieve(&c.question, &aic_core::domain::ReadScope::tenants(tenants.to_vec()), k).await?;
        let recall_hit = (!c.expected_files.is_empty()).then(|| {
            c.expected_files.iter().any(|ef| hits.iter().any(|h| fold(&h.chunk.file_name).contains(&fold(ef))))
        });
        let ans = pipeline.answer(&c.question, &aic_core::domain::ReadScope::tenants(tenants.to_vec()), None).await?;
        let folded = fold(&ans.answer);
        let refused = REFUSAL_MARKERS.iter().any(|m| folded.contains(m));
        let has_citation = !ans.cited.is_empty();
        let refusal_correct = Some(refused == c.expect_refusal);
        let faithfulness = if judge && !c.expect_refusal {
            Some(judge_faithfulness(llm, &c.question, &ans.answer, &ans.retrieved).await.unwrap_or(0.0))
        } else {
            None
        };
        println!(
            "{:<8} {:<14} {:>7} {:>9} {:>8} {:>7}",
            c.id,
            c.category.as_deref().unwrap_or("-"),
            fmt_opt(recall_hit),
            if has_citation { "✔" } else { "✘" },
            fmt_opt(refusal_correct),
            faithfulness.map(|f| format!("{f:.2}")).unwrap_or_else(|| "-".into())
        );
        results.push(CaseResult {
            id: c.id.clone(),
            category: c.category.clone(),
            recall_hit,
            has_citation,
            refused,
            refusal_correct,
            faithfulness,
            answer: ans.answer,
        });
    }

    let rate = |f: &dyn Fn(&CaseResult) -> Option<bool>| {
        let v: Vec<bool> = results.iter().filter_map(f).collect();
        if v.is_empty() { None } else { Some(v.iter().filter(|b| **b).count() as f32 / v.len() as f32) }
    };
    let recall = rate(&|r| r.recall_hit);
    let citation = rate(&|r| if r.refused { None } else { Some(r.has_citation) });
    let refusal = rate(&|r| r.refusal_correct);
    let faith: Vec<f32> = results.iter().filter_map(|r| r.faithfulness).collect();
    let faith_avg = (!faith.is_empty()).then(|| faith.iter().sum::<f32>() / faith.len() as f32);

    println!("\n── Summary ─────────────────────────");
    println!("recall@{k}        : {}", pct(recall));
    println!("citation rate    : {}", pct(citation));
    println!("refusal accuracy : {}", pct(refusal));
    println!("faithfulness     : {}", faith_avg.map(|f| format!("{f:.2}")).unwrap_or_else(|| "- (use --judge)".into()));

    let dir = std::path::Path::new("eval/results");
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("{}.json", chrono::Local::now().format("%Y%m%d-%H%M%S")));
    std::fs::write(
        &path,
        serde_json::to_vec_pretty(&serde_json::json!({
            "k": k, "recall": recall, "citation_rate": citation, "refusal_accuracy": refusal,
            "faithfulness": faith_avg, "cases": results,
        }))?,
    )?;
    println!("\nSaved → {}", path.display());
    Ok(())
}

fn fmt_opt(b: Option<bool>) -> &'static str {
    match b {
        Some(true) => "✔",
        Some(false) => "✘",
        None => "-",
    }
}

fn pct(v: Option<f32>) -> String {
    v.map(|x| format!("{:.1}%", x * 100.0)).unwrap_or_else(|| "-".into())
}

async fn judge_faithfulness(
    llm: &LlmClient,
    question: &str,
    answer: &str,
    sources: &[aic_core::domain::SourceRef],
) -> anyhow::Result<f32> {
    let ctx: String = sources.iter().map(|s| format!("[{}] {}\n", s.source_id, s.snippet)).collect();
    let prompt = format!(
        "Chấm mức độ BÁM TÀI LIỆU của câu trả lời (0.0–1.0): 1.0 = mọi khẳng định đều có trong tài liệu; 0.0 = bịa hoàn toàn.\n\nTÀI LIỆU:\n{ctx}\nCÂU HỎI: {question}\nCÂU TRẢ LỜI: {answer}\n\nChỉ in ra một số thập phân."
    );
    let out = llm.chat(&[ChatMessage::user(prompt)], ChatOptions::precise(10)).await?;
    Ok(out.content.trim().chars().filter(|c| c.is_ascii_digit() || *c == '.').collect::<String>().parse::<f32>()?.clamp(0.0, 1.0))
}
