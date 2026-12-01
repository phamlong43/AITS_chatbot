use crate::{ai_core::AiCoreClient, config::Settings, store::Store};

pub struct AppState {
    pub settings: Settings,
    pub store: Store,
    pub ai_core: AiCoreClient,
}

impl AppState {
    pub fn build(settings: Settings) -> anyhow::Result<Self> {
        Ok(Self {
            store: Store::open(&settings.data_dir)?,
            ai_core: AiCoreClient::new(&settings.ai_core_grpc_url)?,
            settings,
        })
    }
}
