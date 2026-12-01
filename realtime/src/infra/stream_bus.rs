//! Cross-instance stream bus (Redis pub/sub or streams). Status: scaffold.
//!
//! Needed when realtime runs with more than one replica: a client that reconnects to another pod can
//! resume an in-flight answer, and `POST /chat/{id}/stop` reaches the pod that owns the turn.
//! Single-instance mode (today) keeps everything in process memory.
#![allow(dead_code)]

/// One UI-stream chunk (already-encoded SSE `data:` JSON) for a session.
pub struct BusMessage {
    pub session_id: String,
    pub seq: u64,
    pub payload: String,
}

pub trait StreamBus: Send + Sync {
    fn publish(&self, msg: BusMessage) -> anyhow::Result<()>;
    /// Replay chunks after `from_seq`, then follow live ones.
    fn subscribe(&self, session_id: &str, from_seq: u64) -> anyhow::Result<Vec<BusMessage>>;
}
