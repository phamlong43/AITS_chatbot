//! gRPC client for ai-core's `InferenceService`. The channel connects lazily
//! and reconnects automatically, so realtime can start before ai-core.

use std::time::Duration;

use tonic::transport::{Channel, Endpoint};

use crate::pb::{inference_service_client::InferenceServiceClient, CancelRequest, GenerateTitleRequest, InferChunk, InferRequest};

#[derive(Clone)]
pub struct AiCoreClient {
    inner: InferenceServiceClient<Channel>,
}

impl AiCoreClient {
    pub fn new(url: &str) -> anyhow::Result<Self> {
        let channel = Endpoint::from_shared(url.to_string())?
            .connect_timeout(Duration::from_secs(5))
            .tcp_keepalive(Some(Duration::from_secs(30)))
            .connect_lazy();
        Ok(Self { inner: InferenceServiceClient::new(channel) })
    }

    pub async fn infer(&self, req: InferRequest) -> Result<tonic::Streaming<InferChunk>, tonic::Status> {
        Ok(self.inner.clone().infer_chat(req).await?.into_inner())
    }

    pub async fn cancel(&self, conversation_id: &str) -> Result<bool, tonic::Status> {
        Ok(self.inner.clone().cancel_infer(CancelRequest { conversation_id: conversation_id.into() }).await?.into_inner().accepted)
    }

    pub async fn title(&self, text: &str, conversation_id: &str) -> Result<String, tonic::Status> {
        let req = GenerateTitleRequest { message_text: text.into(), conversation_id: Some(conversation_id.into()) };
        Ok(self.inner.clone().generate_title(req).await?.into_inner().title)
    }
}
