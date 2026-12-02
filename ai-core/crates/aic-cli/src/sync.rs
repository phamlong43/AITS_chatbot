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
    /// Re-index documents that were truncated by an older chunk cap (chunk_count ≥ this value).
    pub reindex_capped: Option<usize>,
    pub dry_run: bool,
    /// Transport for `ssh://` sources (program + args); default `ssh -o BatchMode=yes <user@host>`.
    pub transport: Option<String>,
    /// ACL file: local path, or remote absolute path for `ssh://` sources. Default for ssh: `<root>-acl/acl.jsonl`.
    pub acl: Option<String>,
    /// Process at most N added/changed files this run.
    pub limit: Option<usize>,
    /// Root of OCR sidecars (`<root>/<path>.md`, from `fe-agent/ops/thuvienso/ocr_vlm.py`) for scanned files
    /// without a text layer: local folder, or remote absolute path for `ssh://`. Default for ssh: `<root>-ocr`.
    pub ocr: Option<String>,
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

    // ---- OCR sidecars: a scanned file is indexed from `<ocr root>/<path>.md` but keeps its own name, path,
    // media id and ACL ----
    let ocr_source: Option<Source> = match (&source, &a.ocr) {
        (Source::Local(_), Some(p)) => Some(Source::Local(Arc::new(SmbConnector::new(p)))),
        (Source::Local(_), None) => None,
        (Source::Ssh(s), explicit) => {
            let root = explicit.clone().unwrap_or_else(|| format!("{}-ocr", s.root));
            Some(Source::Ssh(Arc::new(SshSource::new(s.transport.clone(), root)?)))
        }
    };
    let mut sidecars: HashMap<String, String> = HashMap::new();
    if let Some(os) = &ocr_source {
        let listing = match os {
            Source::Local(c) => {
                let c = c.clone();
                tokio::task::spawn_blocking(move || c.walk()).await?
            }
            Source::Ssh(s) => {
                let s = s.clone();
                tokio::task::spawn_blocking(move || s.walk()).await?
            }
        };
        match listing {
            Ok(l) => {
                for f in l.files {
                    if let Some(orig) = f.path.strip_suffix(".md") {
                        sidecars.insert(orig.to_string(), f.etag);
                    }
                }
                println!("[sync] OCR: {} sidecars", sidecars.len());
            }
            Err(e) if a.ocr.is_some() => return Err(e.into()),
            Err(_) => println!("[sync] OCR: no sidecar folder"),
        }
    }
    // use the sidecar when the file itself had no text layer (or was already indexed from OCR)
    let wants_ocr = |path: &str, e: Option<&ManifestEntry>| -> bool {
        sidecars.contains_key(path)
            && e.is_some_and(|e| e.ocr.is_some() || e.error.as_deref().is_some_and(|m| m.contains("no extractable text")))
    };

    // ---- plan ----
    let manifest_path = SyncManifest::path_for(data_dir, &a.tenant);
    let mut manifest = SyncManifest::load_or_new(&manifest_path, &a.source, &a.tenant, &label)?;
    let mut plan = SyncPlan::diff(&manifest.previous(a.retry_failed), &current);
    let work_set: HashSet<&str> = plan.added.iter().chain(&plan.changed).map(|f| f.path.as_str()).collect();
    let acl_updates: Vec<&RemoteFile> = current
        .iter()
        .filter(|f| !work_set.contains(f.path.as_str()))
        .filter(|f| match manifest.files.get(&f.path) {
            Some(e) if e.state == EntryState::Indexed => e.acl.as_deref() != Some(acl_fingerprint(acls.get(&f.path)).as_str()),
            _ => false,
        })
        .collect();
    // self-heal: the manifest says "indexed" but the index has no such document (interrupted run, manual
    // delete…) ⇒ index it again. Then, on request, documents truncated by an older chunk cap.
    let mut in_plan: HashSet<String> = plan.added.iter().chain(&plan.changed).map(|f| f.path.clone()).collect();
    // OCR: scanned files whose sidecar is new (failed before for lack of text) or newer than the indexed one
    let mut ocr_new: Vec<RemoteFile> = Vec::new();
    for f in current.iter().filter(|f| !in_plan.contains(&f.path)) {
        let (Some(e), Some(side)) = (manifest.files.get(&f.path), sidecars.get(&f.path)) else { continue };
        let first_time = e.state == EntryState::Failed && wants_ocr(&f.path, Some(e));
        let newer = e.ocr.as_ref().is_some_and(|v| v != side);
        if first_time || newer {
            ocr_new.push(f.clone());
        }
    }
    in_plan.extend(ocr_new.iter().map(|f| f.path.clone()));
    plan.changed.extend(ocr_new.iter().cloned());
    let mut missing: Vec<RemoteFile> = Vec::new();
    let mut capped: Vec<(RemoteFile, String)> = Vec::new();
    for f in current.iter().filter(|f| !in_plan.contains(&f.path)) {
        let Some(e) = manifest.files.get(&f.path).filter(|e| e.state == EntryState::Indexed) else { continue };
        match store.get_document(&e.media_id) {
            None => missing.push(f.clone()),
            Some(d) if a.reindex_capped.is_some_and(|cap| d.chunk_count >= cap) => capped.push((f.clone(), e.media_id.clone())),
            Some(_) => {}
        }
    }
    // the run limit applies before anything is deleted (a capped document is only dropped when it will be re-indexed now)
    let budget = a.limit.unwrap_or(usize::MAX).saturating_sub(plan.added.len() + plan.changed.len() + missing.len());
    capped.truncate(budget);
    plan.changed.extend(missing.iter().cloned());
    plan.changed.extend(capped.iter().map(|(f, _)| f.clone()));
    println!(
        "[sync] plan: {} added, {} changed (incl. {} from OCR, {} missing from the index, {} re-index of capped documents), {} removed, {} ACL-only updates",
        plan.added.len(),
        plan.changed.len(),
        ocr_new.len(),
        missing.len(),
        capped.len(),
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
            if let Some(qd) = indexer.qdrant() {
                qd.delete_media(&e.media_id).await?;
            }
        }
    }
    for (_, media_id) in &capped {
        store.delete(media_id)?; // otherwise the indexer sees the same sha and skips it as unchanged
        if let Some(qd) = indexer.qdrant() {
            qd.delete_media(media_id).await?;
        }
    }
    let mut acl_updated = 0usize;
    for f in &acl_updates {
        let acl = acl_of(&f.path);
        let fp = acl_fingerprint(acl.as_ref());
        if let Some(e) = manifest.files.get_mut(&f.path) {
            if let Some(qd) = indexer.qdrant() {
                qd.set_acl(&e.media_id, acl.as_ref()).await?;
            }
            store.set_acl(&e.media_id, acl)?;
            e.acl = Some(fp);
            acl_updated += 1;
        }
    }

    // ---- fetch (producer) → index (consumer, bounded parallelism) ----
    let work: Vec<RemoteFile> = plan.added.into_iter().chain(plan.changed).take(a.limit.unwrap_or(usize::MAX)).collect();
    let todo = work.len();
    let by_path: HashMap<String, RemoteFile> = work.iter().map(|f| (f.path.clone(), f.clone())).collect();
    let via_ocr: Arc<HashSet<String>> =
        Arc::new(work.iter().filter(|f| wants_ocr(&f.path, manifest.files.get(&f.path))).map(|f| f.path.clone()).collect());
    let (tx, rx) = mpsc::channel::<(String, anyhow::Result<Vec<u8>>)>(a.concurrency.max(1) * 2);
    let producer = {
        let (ocr_paths, paths): (Vec<String>, Vec<String>) = work.iter().map(|f| f.path.clone()).partition(|p| via_ocr.contains(p));
        match (&source, &ocr_source) {
            (Source::Local(c), oc) => {
                let c = c.clone();
                let oc = match oc {
                    Some(Source::Local(o)) => Some(o.clone()),
                    _ => None,
                };
                tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
                    for p in paths {
                        let bytes = std::fs::read(c.full_path(&p)).map_err(anyhow::Error::from);
                        if tx.blocking_send((p, bytes)).is_err() {
                            return Ok(());
                        }
                    }
                    if let Some(oc) = oc {
                        for p in ocr_paths {
                            let bytes = std::fs::read(oc.full_path(&format!("{p}.md"))).map_err(anyhow::Error::from);
                            if tx.blocking_send((p, bytes)).is_err() {
                                break;
                            }
                        }
                    }
                    Ok(())
                })
            }
            (Source::Ssh(s), os) => {
                let s = s.clone();
                let os = match os {
                    Some(Source::Ssh(o)) => Some(o.clone()),
                    _ => None,
                };
                tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
                    let mut open = true;
                    s.stream_files(&paths, |p, bytes| {
                        open = tx.blocking_send((p, Ok(bytes))).is_ok();
                        open
                    })?;
                    if let (true, Some(os)) = (open, os) {
                        let sidecar_paths: Vec<String> = ocr_paths.iter().map(|p| format!("{p}.md")).collect();
                        os.stream_files(&sidecar_paths, |p, bytes| {
                            let orig = p.strip_suffix(".md").unwrap_or(&p).to_string();
                            tx.blocking_send((orig, Ok(bytes))).is_ok()
                        })?;
                    }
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
            let via = via_ocr.contains(&path);
            async move {
                let media_id = format!("{}-{}", tenant, &aic_ingest::sha256_hex(format!("{tenant}:{path}").as_bytes())[..16]);
                let file_name = path.rsplit('/').next().unwrap_or(&path).to_string();
                let breadcrumb = std::iter::once(label.as_str()).chain(path.split('/')).collect::<Vec<_>>().join(" › ");
                // OCR sidecar: Markdown text, but the document keeps the scanned file's name
                let extract_name = if via { format!("{file_name}.md") } else { file_name.clone() };
                let outcome = match bytes {
                    Err(e) => Err(e.context("read failed")),
                    Ok(bytes) => match tokio::time::timeout(
                        timeout,
                        indexer.index_bytes_as(&media_id, &tenant, &file_name, &extract_name, Some(breadcrumb), bytes),
                    )
                    .await
                    {
                        Ok(r) => r.map_err(anyhow::Error::from),
                        Err(_) => Err(anyhow::anyhow!("timeout after {}s", timeout.as_secs())),
                    },
                };
                (path, media_id, outcome, via)
            }
        })
        .buffer_unordered(a.concurrency.max(1));

    let (mut indexed, mut unchanged, mut failed, mut done) = (0usize, 0usize, 0usize, 0usize);
    let mut received: HashSet<String> = HashSet::new();
    let mut last_report = Instant::now();
    let mut last_checkpoint = Instant::now();
    while let Some((path, media_id, outcome, via)) = results.next().await {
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
                if let Some(qd) = indexer.qdrant() {
                    qd.set_acl(&media_id, acl.as_ref()).await?;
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
                if let Some(qd) = indexer.qdrant() {
                    let _ = qd.delete_media(&media_id).await;
                }
                (EntryState::Failed, Some(msg.chars().take(300).collect()), None)
            }
        };
        // remember the sidecar version even on failure, so a retry goes to the OCR text again (not the scan)
        let ocr = if via { sidecars.get(&path).cloned() } else { None };
        manifest.files.insert(path, ManifestEntry { etag: f.etag.clone(), size: f.size, media_id, state, error, acl: acl_fp, ocr });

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
