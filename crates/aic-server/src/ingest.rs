//! Ingest queue + worker (timeline B2.4). Status table `file_embeddings`
//! (PENDING → PROCESSING → DONE | FAILED) persisted to `DATA_DIR/ingest_status.json`.
//! Failed jobs retry with backoff, then FAILED with the reason.

use std::{collections::HashMap, fs, path::PathBuf, sync::Arc, time::Duration};

use aic_core::domain::{IngestState, IngestStatus};
use aic_rag::IndexOutcome;
use chrono::Utc;
use parking_lot::Mutex;
use tokio::sync::{mpsc, Mutex as AsyncMutex};
use tokio_util::sync::CancellationToken;
use tracing::{error, info, warn};

use crate::state::AppState;

const MAX_ATTEMPTS: u32 = 3;

pub struct IngestJob {
    pub media_id: String,
    pub tenant_id: String,
    pub file_name: String,
    pub path: Option<String>,
    pub bytes: Vec<u8>,
}

pub struct IngestQueue {
    tx: mpsc::Sender<IngestJob>,
    rx: AsyncMutex<Option<mpsc::Receiver<IngestJob>>>,
    statuses: Mutex<HashMap<String, IngestStatus>>,
    path: PathBuf,
}

impl IngestQueue {
    pub fn open(data_dir: &std::path::Path) -> anyhow::Result<Self> {
        let path = data_dir.join("ingest_status.json");
        let mut statuses: HashMap<String, IngestStatus> =
            if path.exists() { serde_json::from_slice(&fs::read(&path)?).unwrap_or_default() } else { HashMap::new() };
        // jobs interrupted by a restart cannot resume without their bytes
        for s in statuses.values_mut() {
            if matches!(s.state, IngestState::Pending | IngestState::Processing) {
                s.state = IngestState::Failed;
                s.error = Some("interrupted by service restart — please re-upload / retry".into());
            }
        }
        let (tx, rx) = mpsc::channel(256);
        Ok(Self { tx, rx: AsyncMutex::new(Some(rx)), statuses: Mutex::new(statuses), path })
    }

    fn persist(&self, map: &HashMap<String, IngestStatus>) {
        if let Ok(bytes) = serde_json::to_vec_pretty(map) {
            let tmp = self.path.with_extension("json.tmp");
            if fs::write(&tmp, bytes).and_then(|_| fs::rename(&tmp, &self.path)).is_err() {
                warn!("failed to persist ingest status");
            }
        }
    }

    fn set(&self, media_id: &str, f: impl FnOnce(&mut IngestStatus)) {
        let mut map = self.statuses.lock();
        if let Some(s) = map.get_mut(media_id) {
            f(s);
            s.updated_at = Utc::now();
        }
        self.persist(&map);
    }

    pub async fn enqueue(&self, job: IngestJob) -> anyhow::Result<IngestStatus> {
        let status = IngestStatus {
            media_id: job.media_id.clone(),
            tenant_id: job.tenant_id.clone(),
            file_name: job.file_name.clone(),
            state: IngestState::Pending,
            error: None,
            chunk_count: 0,
            attempts: 0,
            updated_at: Utc::now(),
        };
        {
            let mut map = self.statuses.lock();
            map.insert(job.media_id.clone(), status.clone());
            self.persist(&map);
        }
        self.tx.send(job).await.map_err(|_| anyhow::anyhow!("ingest queue closed"))?;
        Ok(status)
    }

    pub fn status(&self, media_id: &str) -> Option<IngestStatus> {
        self.statuses.lock().get(media_id).cloned()
    }

    pub fn remove(&self, media_id: &str) {
        let mut map = self.statuses.lock();
        map.remove(media_id);
        self.persist(&map);
    }
}

pub async fn run_worker(state: Arc<AppState>, shutdown: CancellationToken) {
    let Some(mut rx) = state.ingest.rx.lock().await.take() else { return };
    info!("ingest worker started");
    loop {
        let job = tokio::select! {
            j = rx.recv() => match j { Some(j) => j, None => break },
            _ = shutdown.cancelled() => break,
        };
        process(&state, job).await;
    }
    info!("ingest worker stopped");
}

async fn process(state: &AppState, job: IngestJob) {
    let q = &state.ingest;
    for attempt in 1..=MAX_ATTEMPTS {
        q.set(&job.media_id, |s| {
            s.state = IngestState::Processing;
            s.attempts = attempt;
        });
        let res = state
            .indexer
            .index_bytes(&job.media_id, &job.tenant_id, &job.file_name, job.path.clone(), job.bytes.clone())
            .await;
        match res {
            Ok(outcome) => {
                let chunks = match outcome {
                    IndexOutcome::Indexed { chunks, .. } => chunks,
                    IndexOutcome::Unchanged => state.store.get_document(&job.media_id).map(|d| d.chunk_count).unwrap_or(0),
                };
                q.set(&job.media_id, |s| {
                    s.state = IngestState::Done;
                    s.error = None;
                    s.chunk_count = chunks;
                });
                return;
            }
            Err(e) => {
                // parse/format errors are permanent; others may be transient
                let permanent = matches!(
                    e,
                    aic_core::AicError::UnsupportedFormat(_) | aic_core::AicError::Parse(_) | aic_core::AicError::TenantRequired
                );
                if permanent || attempt == MAX_ATTEMPTS {
                    error!(media_id = %job.media_id, error = %e, "ingest failed");
                    q.set(&job.media_id, |s| {
                        s.state = IngestState::Failed;
                        s.error = Some(e.to_string());
                    });
                    return;
                }
                warn!(media_id = %job.media_id, attempt, error = %e, "ingest attempt failed — retrying");
                tokio::time::sleep(Duration::from_secs(2u64.pow(attempt))).await;
            }
        }
    }
}
