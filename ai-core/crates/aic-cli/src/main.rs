//! `aic` — developer CLI for ai-core (timeline B2.6, B4.2, B5.3, B5.4).
//!
//! Works directly on `DATA_DIR` (no server needed). After `ingest` it asks a
//! running server to reload its index (best-effort).

mod embed;
mod eval;
mod sync;

use std::{path::Path, sync::Arc};

use aic_agent::{Agent, AgentEvent, ConversationStore, TurnInput};
use aic_core::{config::AgentMode, Settings};
use aic_llm::{EmbeddingClient, LlmClient};
use aic_rag::{IndexOutcome, Indexer, KnowledgeStore, RagPipeline, Retriever};
use anyhow::Context;
use clap::{Parser, Subcommand};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[derive(Parser)]
#[command(name = "aic", version, about = "ai-core developer CLI — ingest, ask, chat, eval")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Ingest a file or a folder (recursive) into a tenant. Idempotent.
    Ingest {
        path: String,
        #[arg(long, default_value = "general")]
        tenant: String,
    },
    /// Ask one question (fixed RAG pipeline, or --agent for the ReAct agent).
    Ask {
        question: String,
        #[arg(long, default_value = "general")]
        tenant: Vec<String>,
        #[arg(long)]
        agent: bool,
    },
    /// Interactive multi-turn chat with the agent.
    Chat {
        #[arg(long, default_value = "general")]
        tenant: Vec<String>,
    },
    /// Run the golden question set and print a score table.
    Eval {
        #[arg(default_value = "eval/golden.jsonl")]
        file: String,
        #[arg(long, default_value = "general")]
        tenant: Vec<String>,
        /// Also grade faithfulness with an LLM judge.
        #[arg(long)]
        judge: bool,
    },
    /// Show index statistics.
    Stats,
    /// Delete a document by media_id.
    Delete { media_id: String },
    /// Sync a folder tree / SMB share (digital library) into a tenant, keeping the folder tree as the
    /// document path. Incremental (manifest in DATA_DIR/sync/<tenant>.json).
    Sync {
        /// Root folder or UNC path, e.g. "\\thuvienso.aits.vn\2. VAN BAN QUAN LY CHUNG"
        source: String,
        #[arg(long)]
        tenant: String,
        /// Top breadcrumb segment (default: last segment of the source path).
        #[arg(long)]
        label: Option<String>,
        /// Skip files larger than this (MB).
        #[arg(long, default_value_t = 100)]
        max_mb: u64,
        /// Files processed in parallel.
        #[arg(long, default_value_t = 4)]
        concurrency: usize,
        /// Per-file extraction timeout (seconds).
        #[arg(long, default_value_t = 180)]
        timeout_s: u64,
        /// Re-index documents truncated by an older chunk cap (chunk count ≥ N, e.g. 300).
        #[arg(long)]
        reindex_capped: Option<usize>,
        /// Retry files that failed in an earlier run.
        #[arg(long)]
        retry_failed: bool,
        /// Only list and print the plan.
        #[arg(long)]
        dry_run: bool,
        /// Transport for ssh:// sources (program + args, remote command appended), e.g.
        /// "python fe-agent/ops/thuvienso/dgx_exec.py". Default: "ssh -o BatchMode=yes <user@host>".
        #[arg(long)]
        transport: Option<String>,
        /// Source ACL file (acl.jsonl): local path, or remote absolute path for ssh:// sources
        /// (default for ssh: <root>-acl/acl.jsonl).
        #[arg(long)]
        acl: Option<String>,
        /// Process at most N added/changed files this run (trial runs; the rest follows on the next run).
        #[arg(long)]
        limit: Option<usize>,
        /// OCR sidecar folder (`<path>.md` per scanned file): local path, or remote absolute path for ssh://
        /// sources (default for ssh: <root>-ocr).
        #[arg(long)]
        ocr: Option<String>,
    },
    /// Export chunks as JSONL (`id, chunk_id, media_id, tenant_id, text, acl_mode, allow, deny`) for the
    /// DGX-side embedding job (`fe-agent/ops/db/embed_qdrant.py`).
    ExportChunks {
        #[arg(long)]
        tenant: Option<String>,
        #[arg(short, long)]
        out: String,
    },
    /// Embed (BGE-M3) every chunk that has no dense vector yet — no re-extraction. Incremental.
    Embed {
        /// Only this tenant (default: all).
        #[arg(long)]
        tenant: Option<String>,
        /// Chunks per request group.
        #[arg(long, default_value_t = 256)]
        group: usize,
        /// Groups in flight.
        #[arg(long, default_value_t = 4)]
        concurrency: usize,
        /// Embed at most N chunks this run.
        #[arg(long)]
        limit: Option<usize>,
    },
}

/// One writer at a time: `aic sync` / `aic embed` / `aic ingest` each load the whole index, change it in
/// memory and rewrite it — two of them in parallel would overwrite each other's work.
struct WriterLock(std::path::PathBuf);

impl WriterLock {
    fn acquire(data_dir: &Path) -> anyhow::Result<Self> {
        let dir = data_dir.join("index");
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(".aic-writer.lock");
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                use std::io::Write as _;
                let _ = writeln!(f, "pid {} since {}", std::process::id(), chrono::Utc::now().to_rfc3339());
                Ok(Self(path))
            }
            Err(_) => anyhow::bail!(
                "another aic writer is running ({}: {}). If it crashed, delete that file and retry.",
                path.display(),
                std::fs::read_to_string(&path).unwrap_or_default().trim()
            ),
        }
    }
}

impl Drop for WriterLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

struct Ctx {
    settings: Settings,
    store: Arc<KnowledgeStore>,
    llm: LlmClient,
    retriever: Retriever,
    indexer: Indexer,
}

impl Ctx {
    fn build() -> anyhow::Result<Self> {
        let settings = Settings::load()?;
        let store = Arc::new(KnowledgeStore::open(&settings.data_dir)?);
        let llm = LlmClient::new(settings.llm.clone())?;
        let embedder = EmbeddingClient::new(settings.embedding.clone())?;
        let mut retriever = Retriever::new(store.clone(), embedder.clone(), settings.rag.clone());
        let mut indexer = Indexer::new(store.clone(), embedder, &settings.rag);
        if let Some(qs) = aic_rag::QdrantSettings::from_rag(&settings.rag) {
            let q = aic_rag::QdrantIndex::new(qs)?;
            retriever = retriever.with_qdrant(q.clone());
            indexer = indexer.with_qdrant(q);
        }
        Ok(Self { settings, store, llm, retriever, indexer })
    }

    fn agent(&self) -> anyhow::Result<Agent> {
        Ok(Agent::new(
            self.llm.clone(),
            self.retriever.clone(),
            ConversationStore::open(&self.settings.data_dir)?,
            self.settings.agent.clone(),
        ))
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()))
        .with_target(false)
        .init();
    let cli = Cli::parse();
    let writes = match &cli.cmd {
        Cmd::Sync { dry_run, .. } => !dry_run,
        Cmd::Embed { .. } | Cmd::Ingest { .. } | Cmd::Delete { .. } => true,
        _ => false,
    };
    // take the lock before loading the index so we never start from a state another writer is replacing
    let _lock = if writes { Some(WriterLock::acquire(&Settings::load()?.data_dir)?) } else { None };
    let ctx = Ctx::build()?;
    match cli.cmd {
        Cmd::Ingest { path, tenant } => ingest(&ctx, &path, &tenant).await,
        Cmd::Ask { question, tenant, agent } => {
            if agent {
                run_agent_turn(&ctx.agent()?, &format!("cli-{}", uuid::Uuid::new_v4().simple()), &question, tenant, Some(AgentMode::React)).await
            } else {
                ask(&ctx, &question, &tenant).await
            }
        }
        Cmd::Chat { tenant } => chat(&ctx, tenant).await,
        Cmd::Eval { file, tenant, judge } => {
            let pipeline = RagPipeline::new(ctx.retriever.clone(), ctx.llm.clone());
            eval::run(&file, &tenant, judge, &ctx.retriever, &pipeline, &ctx.llm).await
        }
        Cmd::Stats => {
            println!("{}", serde_json::to_string_pretty(&ctx.store.stats())?);
            Ok(())
        }
        Cmd::Delete { media_id } => {
            println!("deleted: {}", ctx.store.delete(&media_id)?);
            Ok(())
        }
        Cmd::Sync { source, tenant, label, max_mb, concurrency, timeout_s, retry_failed, reindex_capped, dry_run, transport, acl, limit, ocr } => {
            let args = sync::SyncArgs { source, tenant, label, max_mb, concurrency, timeout_s, retry_failed, reindex_capped, dry_run, transport, acl, limit, ocr };
            sync::run(ctx.store.clone(), ctx.indexer.clone(), &ctx.settings.data_dir, args).await?;
            if !dry_run {
                notify_server_reload(&ctx.settings).await;
            }
            Ok(())
        }
        Cmd::ExportChunks { tenant, out } => {
            use std::io::Write as _;
            let mut f = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(&out)?);
            let n = ctx.store.export_chunks(tenant.as_deref(), |c, text, acl| {
                let (mode, allow, deny) = match acl {
                    None => ("open", Vec::new(), Vec::new()),
                    Some(a) => ("acl", a.allow.clone(), a.deny.clone()),
                };
                let line = serde_json::json!({
                    "id": aic_rag::qdrant::point_id(&c.chunk_id), "chunk_id": c.chunk_id, "media_id": c.media_id,
                    "tenant_id": c.tenant_id, "text": text, "acl_mode": mode, "allow": allow, "deny": deny,
                });
                serde_json::to_writer(&mut f, &line)?;
                f.write_all(b"\n")
            })?;
            f.flush()?;
            println!("exported {n} chunks to {out}");
            Ok(())
        }
        Cmd::Embed { tenant, group, concurrency, limit } => {
            let embedder = EmbeddingClient::new(ctx.settings.embedding.clone())?;
            embed::run(ctx.store.clone(), embedder, embed::EmbedArgs { tenant, group, concurrency, limit }).await?;
            notify_server_reload(&ctx.settings).await;
            Ok(())
        }
    }
}

fn collect_files(root: &Path, out: &mut Vec<std::path::PathBuf>) -> std::io::Result<()> {
    if root.is_file() {
        out.push(root.to_path_buf());
        return Ok(());
    }
    for entry in std::fs::read_dir(root)? {
        let p = entry?.path();
        if p.is_dir() {
            collect_files(&p, out)?;
        } else if aic_ingest::is_supported(&p.file_name().unwrap_or_default().to_string_lossy()) {
            out.push(p);
        }
    }
    Ok(())
}

async fn ingest(ctx: &Ctx, path: &str, tenant: &str) -> anyhow::Result<()> {
    let root = Path::new(path);
    let mut files = Vec::new();
    collect_files(root, &mut files).with_context(|| format!("read {path}"))?;
    files.sort();
    println!("Ingesting {} file(s) into tenant '{tenant}' …", files.len());
    let (mut ok, mut same, mut failed) = (0, 0, 0);
    for f in files {
        let rel = f.strip_prefix(root).unwrap_or(&f).to_string_lossy().replace('\\', "/");
        let rel = if rel.is_empty() { f.file_name().unwrap_or_default().to_string_lossy().to_string() } else { rel };
        // deterministic id ⇒ re-running never duplicates (B2.6)
        let media_id = format!("{}-{}", tenant, &aic_ingest::sha256_hex(format!("{tenant}:{rel}").as_bytes())[..16]);
        let file_name = f.file_name().unwrap_or_default().to_string_lossy().to_string();
        let breadcrumb = rel.split('/').collect::<Vec<_>>().join(" › ");
        let bytes = std::fs::read(&f)?;
        match ctx.indexer.index_bytes(&media_id, tenant, &file_name, Some(breadcrumb), bytes).await {
            Ok(IndexOutcome::Indexed { chunks, with_vectors }) => {
                ok += 1;
                println!("  ✔ {rel}  ({chunks} chunks{})", if with_vectors { ", +dense" } else { "" });
            }
            Ok(IndexOutcome::Unchanged) => {
                same += 1;
                println!("  = {rel}  (unchanged)");
            }
            Err(e) => {
                failed += 1;
                println!("  ✘ {rel}  {e}");
            }
        }
    }
    println!("Done: {ok} indexed, {same} unchanged, {failed} failed. Store: {:?}", ctx.store.stats());
    notify_server_reload(&ctx.settings).await;
    Ok(())
}

async fn notify_server_reload(s: &Settings) {
    let port = s.http_addr.rsplit(':').next().unwrap_or("8081");
    let url = format!("http://127.0.0.1:{port}/v1/admin/reload");
    let res = reqwest::Client::new()
        .post(&url)
        .header("x-internal-key", &s.access.internal_api_key)
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await;
    match res {
        Ok(r) if r.status().is_success() => println!("(running ai-core server reloaded its index)"),
        _ => {}
    }
}

async fn ask(ctx: &Ctx, question: &str, tenants: &[String]) -> anyhow::Result<()> {
    let pipeline = RagPipeline::new(ctx.retriever.clone(), ctx.llm.clone());
    let a = pipeline.answer(question, &aic_core::domain::ReadScope::tenants(tenants.to_vec()), None).await?;
    println!("\n{}\n", a.answer.trim());
    if !a.cited.is_empty() {
        println!("Nguồn:");
        for s in &a.cited {
            println!("  [{}] {}", s.source_id, s.label());
        }
    }
    println!("\nĐã truy xuất:");
    for s in &a.retrieved {
        println!("  [{}] {:.3}  {}", s.source_id, s.score, s.label());
    }
    println!("(tokens: {})", a.usage.total());
    Ok(())
}

async fn run_agent_turn(
    agent: &Agent,
    conversation_id: &str,
    text: &str,
    tenants: Vec<String>,
    mode: Option<AgentMode>,
) -> anyhow::Result<()> {
    use std::io::Write;
    let (tx, mut rx) = mpsc::channel(256);
    let input = TurnInput { conversation_id: conversation_id.into(), user_id: "cli-user".into(), text: text.into(), scope: aic_core::domain::ReadScope::tenants(tenants), mode };
    let a = agent.clone();
    let handle = tokio::spawn(async move { a.run(input, tx, CancellationToken::new()).await });
    let mut started_text = false;
    while let Some(ev) = rx.recv().await {
        match ev {
            AgentEvent::Status { label, .. } => eprintln!("  · {label}"),
            AgentEvent::Plan { steps } => eprintln!("  · Kế hoạch: {}", steps.join(" → ")),
            AgentEvent::ToolResult { name, summary, .. } => eprintln!("    ↳ {name}: {summary}"),
            AgentEvent::ReasoningDelta { delta } => eprint!("  💭 {delta}"),
            AgentEvent::TextDelta { delta } => {
                if !started_text {
                    println!();
                    started_text = true;
                }
                print!("{delta}");
                std::io::stdout().flush().ok();
            }
            AgentEvent::Sources { sources } => {
                println!("\n\nNguồn:");
                for s in sources {
                    println!("  [{}] {}", s.source_id, s.label());
                }
            }
            AgentEvent::Verification { invalid_citations } => eprintln!("  ⚠ trích dẫn không hợp lệ: {invalid_citations:?}"),
            AgentEvent::Usage { usage, .. } => eprintln!("\n  (tokens: {})", usage.total()),
            AgentEvent::Error { message } => eprintln!("\n  ✘ {message}"),
            _ => {}
        }
    }
    handle.await??;
    println!();
    Ok(())
}

async fn chat(ctx: &Ctx, tenants: Vec<String>) -> anyhow::Result<()> {
    let agent = ctx.agent()?;
    let conv = format!("cli-{}", uuid::Uuid::new_v4().simple());
    println!("Chat với agent (tenant: {}). Gõ 'exit' để thoát.", tenants.join(","));
    let stdin = std::io::stdin();
    loop {
        print!("\n> ");
        use std::io::Write;
        std::io::stdout().flush().ok();
        let mut line = String::new();
        if stdin.read_line(&mut line)? == 0 {
            break;
        }
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line == "exit" || line == "quit" {
            break;
        }
        if let Err(e) = run_agent_turn(&agent, &conv, line, tenants.clone(), None).await {
            eprintln!("error: {e}");
        }
    }
    Ok(())
}
