//! `aic sync` — mirror a folder tree of the digital library into the knowledge store (timeline B3).
//!
//! Sources:
//! * a local folder or UNC path (`\\thuvienso.aits.vn\<share>`),
//! * `ssh://<user@host>/<abs path>` — a mirror on another host (the DGX), read through an SSH-like
//!   transport: one `find` for the listing and one `tar` stream for the files to (re)index.
//!
//! The folder tree becomes each document's path (`<label> › folder › … › file`). Incremental: the manifest
//! `DATA_DIR/sync/<tenant>.json` records file versions and ACL fingerprints, so later runs only index
//! added/changed files, remove deleted ones and refresh ACLs that changed. Source ACLs (`acl.jsonl` from
//! `fe-agent/ops/thuvienso/acl_scan.py`) are stored on each document for permission filtering.
//! Prints counts only; failures go to `DATA_DIR/sync/<tenant>-failures.log`.

use std::{
    collections::{HashMap, HashSet},
    io::Write,
    sync::Arc,
    time::{Duration, Instant},
};

use aic_core::domain::DocAcl;
use aic_rag::{IndexOutcome, Indexer, KnowledgeStore};
use aic_sync::{acl_fingerprint, parse_acl_jsonl, EntryState, ManifestEntry, RemoteFile, SmbConnector, SshSource, SyncManifest, SyncPlan};
use futures::StreamExt;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

pub struct SyncArgs {
    pub source: String,
    pub tenant: String,
    pub label: Option<String>,
    pub max_mb: u64,
    pub concurrency: usize,
    pub timeout_s: u64,
    pub retry_failed: bool,
    pub dry_run: bool,
    /// Transport for `ssh://` sources (program + args); default `ssh -o BatchMode=yes <user@host>`.
    pub transport: Option<String>,
    /// ACL file: local path, or remote absolute path for `ssh://` sources. Default for ssh: `<root>-acl/acl.jsonl`.
    pub acl: Option<String>,
    /// Process at most N added/changed files this run.
    pub limit: Option<usize>,
}

/// Checkpoint (persist store + manifest) every N processed files or every CHECKPOINT_INTERVAL,
/// whichever comes first. Each checkpoint rewrites the whole index file, so keep them sparse.
const CHECKPOINT_EVERY: usize = 2000;
const CHECKPOINT_INTERVAL: Duration = Duration::from_secs(600);

enum Source {
    Local(Arc<SmbConnector>),
    Ssh(Arc<SshSource>),
}

fn parse_source(a: &SyncArgs) -> anyhow::Result<Source> {
    if let Some(rest) = a.source.strip_prefix("ssh://") {
        let (host, path) = rest.split_once('/').ok_or_else(|| anyhow::anyhow!("ssh source must be ssh://user@host/abs/path"))?;
        let root = format!("/{}", path.trim_end_matches('/'));
        let transport: Vec<String> = match &a.transport {
            Some(t) => t.split_whitespace().map(String::from).collect(),
            None => vec!["ssh".into(), "-o".into(), "BatchMode=yes".into(), host.to_string()],
        };
        return Ok(Source::Ssh(Arc::new(SshSource::new(transport, root)?)));
    }
    Ok(Source::Local(Arc::new(SmbConnector::new(&a.source))))
}

fn default_label(source: &str) -> String {
    let s = source.trim_end_matches(['\\', '/']);
    s.rsplit(['\\', '/']).next().unwrap_or(s).to_string()
}

pub async fn run(store: Arc<KnowledgeStore>, indexer: Indexer, data_dir: &std::path::Path, a: SyncArgs) -> anyhow::Result<()> {
    let started = Instant::now();
    let source = parse_source(&a)?;
    let label = a.label.clone().unwrap_or_else(|| default_label(&a.source));

    // ---- listing (metadata only) ----
    println!("[sync] listing {} …", a.source);
    let listing = match &source {
        Source::Local(c) => {
            let c = c.clone();
            tokio::task::spawn_blocking(move || c.walk()).await??
        }
        Source::Ssh(s) => {
            let s = s.clone();
            tokio::task::spawn_blocking(move || s.walk()).await??
        }
    };
    let total_files = listing.files.len();
    let max_bytes = a.max_mb * 1024 * 1024;
    let (mut unsupported, mut too_big) = (0usize, 0usize);
    let current: Vec<RemoteFile> = listing
        .files
        .into_iter()
        .filter(|f| {
            let name = f.path.rsplit('/').next().unwrap_or(&f.path);
            if !aic_ingest::is_supported(name) {
                unsupported += 1;
                false
            } else if f.size > max_bytes {
                too_big += 1;
                false
            } else {
                true
            }
        })
        .collect();
    println!(
        "[sync] {} folders, {} files: {} supported, {} other types skipped, {} larger than {} MB skipped, {} unreadable entries",
        listing.directories,
        total_files,
        current.len(),
        unsupported,
        too_big,
        a.max_mb,
        listing.unreadable.len()
    );

    // ---- source ACLs ----
    let acl_bytes: Option<Vec<u8>> = match (&source, &a.acl) {
        (Source::Local(_), Some(p)) => Some(std::fs::read(p)?),
        (Source::Local(_), None) => None,
        (Source::Ssh(s), explicit) => {
            let path = explicit.clone().unwrap_or_else(|| format!("{}-acl/acl.jsonl", s.root));
            let s = s.clone();
            tokio::task::spawn_blocking(move || s.read_optional(&path)).await??
        }
    };
    let acls: HashMap<String, DocAcl> = match acl_bytes {
        Some(b) => {
            let (m, bad) = parse_acl_jsonl(&b);
            println!("[sync] ACL: {} entries ({} malformed lines skipped)", m.len(), bad);
            m
        }
        None => {
            println!("[sync] ACL: none — documents are governed by tenant membership only");
            HashMap::new()
        }
    };
    let acl_of = |path: &str| acls.get(path).cloned();

    // ---- plan ----
    let manifest_path = SyncManifest::path_for(data_dir, &a.tenant);
    let mut manifest = SyncManifest::load_or_new(&manifest_path, &a.source, &a.tenant, &label)?;
    let plan = SyncPlan::diff(&manifest.previous(a.retry_failed), &current);
    let work_set: HashSet<&str> = plan.added.iter().chain(&plan.changed).map(|f| f.path.as_str()).collect();
    let acl_updates: Vec<&RemoteFile> = current
        .iter()
        .filter(|f| !work_set.contains(f.path.as_str()))
        .filter(|f| match manifest.files.get(&f.path) {
            Some(e) if e.state == EntryState::Indexed => e.acl.as_deref() != Some(acl_fingerprint(acls.get(&f.path)).as_str()),
            _ => false,
        })
        .collect();
    println!(
        "[sync] plan: {} added, {} changed, {} removed, {} ACL-only updates",
        plan.added.len(),
        plan.changed.len(),
        plan.removed.len(),
        acl_updates.len()
    );
    if a.dry_run {
        println!("[sync] dry run — nothing written");
        return Ok(());
    }

    std::fs::create_dir_all(data_dir.join("sync"))?;
    let fail_log_path = data_dir.join("sync").join(format!("{}-failures.log", a.tenant));
    let mut fail_log = std::fs::OpenOptions::new().create(true).append(true).open(&fail_log_path)?;
    for u in &listing.unreadable {
        writeln!(fail_log, "UNREADABLE\t{u}")?;
    }

    store.begin_batch();

    for f in &plan.removed {
        if let Some(e) = manifest.files.remove(&f.path) {
            store.delete(&e.media_id)?;
        }
    }
    let mut acl_updated = 0usize;
    for f in &acl_updates {
        let acl = acl_of(&f.path);
        let fp = acl_fingerprint(acl.as_ref());
        if let Some(e) = manifest.files.get_mut(&f.path) {
            store.set_acl(&e.media_id, acl)?;
            e.acl = Some(fp);
            acl_updated += 1;
        }
    }

    // ---- fetch (producer) → index (consumer, bounded parallelism) ----
    let work: Vec<RemoteFile> = plan.added.into_iter().chain(plan.changed).take(a.limit.unwrap_or(usize::MAX)).collect();
    let todo = work.len();
    let by_path: HashMap<String, RemoteFile> = work.iter().map(|f| (f.path.clone(), f.clone())).collect();
    let (tx, rx) = mpsc::channel::<(String, anyhow::Result<Vec<u8>>)>(a.concurrency.max(1) * 2);
    let producer = {
        let paths: Vec<String> = work.iter().map(|f| f.path.clone()).collect();
        match &source {
            Source::Local(c) => {
                let c = c.clone();
                tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
                    for p in paths {
                        let bytes = std::fs::read(c.full_path(&p)).map_err(anyhow::Error::from);
                        if tx.blocking_send((p, bytes)).is_err() {
                            break;
                        }
                    }
                    Ok(())
                })
            }
            Source::Ssh(s) => {
                let s = s.clone();
                tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
                    s.stream_files(&paths, |p, bytes| tx.blocking_send((p, Ok(bytes))).is_ok())?;
                    Ok(())
                })
            }
        }
    };

    let timeout = Duration::from_secs(a.timeout_s);
    let tenant = a.tenant.clone();
    let mut results = ReceiverStream::new(rx)
        .map(|(path, bytes)| {
            let indexer = indexer.clone();
            let tenant = tenant.clone();
            let label = label.clone();
            async move {
                let media_id = format!("{}-{}", tenant, &aic_ingest::sha256_hex(format!("{tenant}:{path}").as_bytes())[..16]);
                let file_name = path.rsplit('/').next().unwrap_or(&path).to_string();
                let breadcrumb = std::iter::once(label.as_str()).chain(path.split('/')).collect::<Vec<_>>().join(" › ");
                let outcome = match bytes {
                    Err(e) => Err(e.context("read failed")),
                    Ok(bytes) => match tokio::time::timeout(timeout, indexer.index_bytes(&media_id, &tenant, &file_name, Some(breadcrumb), bytes)).await {
                        Ok(r) => r.map_err(anyhow::Error::from),
                        Err(_) => Err(anyhow::anyhow!("timeout after {}s", timeout.as_secs())),
                    },
                };
                (path, media_id, outcome)
            }
        })
        .buffer_unordered(a.concurrency.max(1));

    let (mut indexed, mut unchanged, mut failed, mut done) = (0usize, 0usize, 0usize, 0usize);
    let mut received: HashSet<String> = HashSet::new();
    let mut last_report = Instant::now();
    let mut last_checkpoint = Instant::now();
    while let Some((path, media_id, outcome)) = results.next().await {
        done += 1;
        received.insert(path.clone());
        let Some(f) = by_path.get(&path) else { continue };
        let acl = acl_of(&path);
        let fp = acl_fingerprint(acl.as_ref());
        let (state, error, acl_fp) = match outcome {
            Ok(o) => {
                if matches!(o, IndexOutcome::Indexed { .. }) {
                    indexed += 1;
                } else {
                    unchanged += 1;
                }
                store.set_acl(&media_id, acl)?;
                (EntryState::Indexed, None, Some(fp))
            }
            Err(e) => {
                failed += 1;
                let msg = format!("{e:#}");
                writeln!(fail_log, "FAILED\t{path}\t{}", msg.lines().next().unwrap_or(""))?;
                // a failed re-index must not leave a stale older version searchable
                store.delete(&media_id)?;
                (EntryState::Failed, Some(msg.chars().take(300).collect()), None)
            }
        };
        manifest.files.insert(path, ManifestEntry { etag: f.etag.clone(), size: f.size, media_id, state, error, acl: acl_fp });

        if done % CHECKPOINT_EVERY == 0 || last_checkpoint.elapsed() >= CHECKPOINT_INTERVAL {
            last_checkpoint = Instant::now();
            store.flush()?;
            manifest.save(&manifest_path)?;
        }
        if last_report.elapsed() >= Duration::from_secs(30) || done == todo {
            last_report = Instant::now();
            println!(
                "[sync] {done}/{todo}  indexed {indexed}  unchanged {unchanged}  failed {failed}  ({:.0}s)",
                started.elapsed().as_secs_f64()
            );
        }
    }
    if let Err(e) = producer.await? {
        println!("[sync] warning: fetch stopped early: {e:#} — re-run to continue");
    }
    let missing: Vec<&RemoteFile> = work.iter().filter(|f| !received.contains(&f.path)).collect();
    for f in &missing {
        writeln!(fail_log, "NOT_RECEIVED\t{}", f.path)?;
    }

    store.end_batch()?;
    manifest.last_run = Some(chrono::Utc::now().to_rfc3339());
    manifest.save(&manifest_path)?;
    println!(
        "[sync] done in {:.0}s: indexed {indexed}, unchanged {unchanged}, failed {failed}, not received {}, removed {}, ACL updated {acl_updated}. Store: {:?}",
        started.elapsed().as_secs_f64(),
        missing.len(),
        plan.removed.len(),
        store.stats()
    );
    println!("[sync] manifest: {}  failures: {}", manifest_path.display(), fail_log_path.display());
    Ok(())
}
