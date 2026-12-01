//! `aic embed` — add dense vectors (BGE-M3) to chunks that do not have one yet, without re-extracting or
//! re-chunking documents (timeline B8.1). Vectors are stored int8-quantised (see `aic_rag::store::QVector`).
//! Incremental: re-running only embeds what is still missing.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use aic_core::text::truncate_chars;
use aic_llm::EmbeddingClient;
use aic_rag::KnowledgeStore;
use futures::StreamExt;

pub struct EmbedArgs {
    pub tenant: Option<String>,
    /// Chunks per request group (the client splits further by EMBEDDING_BATCH_SIZE).
    pub group: usize,
    pub concurrency: usize,
    pub limit: Option<usize>,
}

const CHECKPOINT_INTERVAL: Duration = Duration::from_secs(600);
/// BGE-M3 accepts 8192 tokens; chunks are ~1.2k chars, this only guards odd oversized ones.
const MAX_CHARS: usize = 12_000;

pub async fn run(store: Arc<KnowledgeStore>, embedder: EmbeddingClient, a: EmbedArgs) -> anyhow::Result<()> {
    if !embedder.is_enabled() {
        anyhow::bail!("EMBEDDING_BASE_URL is not set — nothing to embed with");
    }
    let started = Instant::now();
    let mut positions = store.missing_vector_positions(a.tenant.as_deref());
    if let Some(l) = a.limit {
        positions.truncate(l);
    }
    let total = positions.len();
    println!("[embed] model {} — {} chunks without vectors{}", embedder.model(), total, a.tenant.as_deref().map(|t| format!(" in '{t}'")).unwrap_or_default());
    if total == 0 {
        return Ok(());
    }

    store.begin_batch();
    let groups: Vec<Vec<usize>> = positions.chunks(a.group.max(1)).map(|c| c.to_vec()).collect();
    let mut results = futures::stream::iter(groups.into_iter().map(|g| {
        let store = store.clone();
        let embedder = embedder.clone();
        async move {
            let inputs = store.embed_inputs(&g);
            let texts: Vec<String> = inputs.iter().map(|(_, t)| truncate_chars(t, MAX_CHARS)).collect();
            let res = embedder.embed(&texts).await;
            (g, inputs, res)
        }
    }))
    .buffer_unordered(a.concurrency.max(1));

    let (mut done, mut failed) = (0usize, 0usize);
    let mut first_error: Option<String> = None;
    let (mut last_report, mut last_checkpoint) = (Instant::now(), Instant::now());
    while let Some((positions, inputs, res)) = results.next().await {
        match res {
            Ok(vectors) if vectors.len() == inputs.len() => {
                let items = positions.into_iter().zip(inputs).zip(vectors).map(|((p, (id, _)), v)| (p, id, v)).collect();
                done += store.set_vectors_at(items)?;
            }
            Ok(v) => {
                failed += inputs.len();
                first_error.get_or_insert_with(|| format!("vector count mismatch ({} for {})", v.len(), inputs.len()));
            }
            Err(e) => {
                failed += inputs.len();
                first_error.get_or_insert_with(|| e.to_string());
            }
        }
        if last_checkpoint.elapsed() >= CHECKPOINT_INTERVAL {
            last_checkpoint = Instant::now();
            store.flush()?;
        }
        if last_report.elapsed() >= Duration::from_secs(30) || done + failed == total {
            last_report = Instant::now();
            let secs = started.elapsed().as_secs_f64();
            println!("[embed] {}/{} embedded, {} failed ({:.0}s, {:.0} chunks/s)", done, total, failed, secs, done as f64 / secs.max(1.0));
        }
    }
    store.end_batch()?;
    if let Some(e) = first_error {
        println!("[embed] first error: {e} — re-run to retry the failed chunks");
    }
    println!("[embed] done in {:.0}s: {done} embedded, {failed} failed. Store: {:?}", started.elapsed().as_secs_f64(), store.stats());
    Ok(())
}
