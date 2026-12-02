use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use aic_agent::{Agent, ConversationStore};
use aic_core::Settings;
use aic_llm::{EmbeddingClient, LlmClient};
use aic_rag::{Indexer, KnowledgeStore, RagPipeline, RemoteKnowledge, Retriever};
use parking_lot::Mutex;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::{access::AccessResolver, ingest::IngestQueue, pb};

const IDEMPOTENCY_TTL: Duration = Duration::from_secs(600);

pub struct AppState {
    pub settings: Settings,
    pub store: Arc<KnowledgeStore>,
    /// Local store, or the remote knowledge service when `KNOWLEDGE_URL` is set.
    pub retriever: Retriever,
    pub indexer: Indexer,
    pub agent: Agent,
    pub pipeline: RagPipeline,
    pub access: AccessResolver,
    pub ingest: IngestQueue,
    /// conversation_id → cancel token of the in-flight turn (1 turn / conversation).
    pub inflight: Mutex<HashMap<String, CancellationToken>>,
    /// Global RPC ceiling (timeline B7.4).
    pub rpc_sem: Arc<Semaphore>,
    /// idempotency_key → replayable chunks.
    pub idempotency: Mutex<HashMap<String, (Instant, Vec<pb::InferChunk>)>>,
}

impl AppState {
    pub async fn build(settings: Settings) -> anyhow::Result<Self> {
        std::fs::create_dir_all(&settings.data_dir)?;
        let store = Arc::new(KnowledgeStore::open(&settings.data_dir)?);
        let llm = LlmClient::new(settings.llm.clone())?;
        let embedder = EmbeddingClient::new(settings.embedding.clone())?;
        let retriever = match &settings.rag.knowledge_url {
            Some(url) => {
                tracing::info!(%url, "retrieval: remote knowledge service");
                let client = RemoteKnowledge::new(url, &settings.rag.knowledge_api_key, Duration::from_secs(settings.rag.knowledge_timeout_secs))?;
                Retriever::remote(client, settings.rag.clone())
            }
            None => Retriever::new(store.clone(), embedder.clone(), settings.rag.clone()),
        };
        let mut indexer = Indexer::new(store.clone(), embedder, &settings.rag);
        let retriever = match aic_rag::QdrantSettings::from_rag(&settings.rag) {
            Some(qs) if settings.rag.knowledge_url.is_none() => {
                tracing::info!(url = %qs.url, collection = %qs.collection, "dense vectors: qdrant");
                let q = aic_rag::QdrantIndex::new(qs)?;
                indexer = indexer.with_qdrant(q.clone());
                retriever.with_qdrant(q)
            }
            _ => retriever,
        };
        let conversations = ConversationStore::open(&settings.data_dir)?;
        let agent = Agent::new(llm.clone(), retriever.clone(), conversations, settings.agent.clone());
        let pipeline = RagPipeline::new(retriever.clone(), llm);
        let access = AccessResolver::new(settings.access.clone())?;
        let ingest = IngestQueue::open(&settings.data_dir)?;
        Ok(Self {
            rpc_sem: Arc::new(Semaphore::new(settings.max_concurrent_rpc)),
            settings,
            store,
            retriever,
            indexer,
            agent,
            pipeline,
            access,
            ingest,
            inflight: Mutex::new(HashMap::new()),
            idempotency: Mutex::new(HashMap::new()),
        })
    }

    /// Register a turn; `None` if the conversation already has one running.
    pub fn begin_turn(&self, conversation_id: &str) -> Option<CancellationToken> {
        let mut map = self.inflight.lock();
        if map.contains_key(conversation_id) {
            return None;
        }
        let token = CancellationToken::new();
        map.insert(conversation_id.to_string(), token.clone());
        Some(token)
    }

    pub fn end_turn(&self, conversation_id: &str) {
        self.inflight.lock().remove(conversation_id);
    }

    pub fn cancel(&self, conversation_id: &str) -> bool {
        match self.inflight.lock().get(conversation_id) {
            Some(t) => {
                t.cancel();
                true
            }
            None => false,
        }
    }

    pub fn cancel_all(&self) {
        for t in self.inflight.lock().values() {
            t.cancel();
        }
    }

    pub fn idem_get(&self, key: &str) -> Option<Vec<pb::InferChunk>> {
        let mut map = self.idempotency.lock();
        map.retain(|_, (t, _)| t.elapsed() < IDEMPOTENCY_TTL);
        map.get(key).map(|(_, v)| v.clone())
    }

    pub fn idem_put(&self, key: String, chunks: Vec<pb::InferChunk>) {
        self.idempotency.lock().insert(key, (Instant::now(), chunks));
    }
}
