use chrono::Utc;
use tracing::info;

use crate::{
    auth::{
        ldap::{DirectoryAuth, UnconfiguredDirectory},
        password,
    },
    config::Settings,
    domain::{AuthProvider, Department, MemberRole, Membership, SystemRole, User},
    infra::{ai_core::AiCoreClient, store::Store},
};

pub struct AppState {
    pub settings: Settings,
    pub store: Store,
    pub ai_core: AiCoreClient,
    pub directory: Box<dyn DirectoryAuth>,
}

impl AppState {
    pub async fn build(settings: Settings) -> anyhow::Result<Self> {
        let store = Store::open(&settings.data_dir)?;
        std::fs::create_dir_all(settings.data_dir.join("files"))?;
        let ai_core = AiCoreClient::new(settings.ai_core_http_url.clone(), settings.internal_api_key.clone())?;
        let directory = Box::new(UnconfiguredDirectory { url: settings.ldap_url.clone(), domain: settings.ldap_domain.clone() });
        let state = Self { settings, store, ai_core, directory };
        state.seed()?;
        Ok(state)
    }

    /// First boot: company-wide department + break-glass local admin.
    fn seed(&self) -> anyhow::Result<()> {
        let s = &self.settings;
        let need_admin = self.store.read(|db| !db.users.iter().any(|u| u.username.as_deref() == Some(s.admin_username.as_str())));
        let admin_hash = if need_admin { Some(password::hash(&s.admin_password)?) } else { None };
        self.store.write(|db| {
            if !db.departments.iter().any(|d| d.id == s.public_tenant) {
                db.departments.push(Department {
                    id: s.public_tenant.clone(),
                    name: "Toàn công ty".into(),
                    description: "Kho tài liệu chung — mọi nhân viên đều đọc được".into(),
                    created_by: "system".into(),
                    created_at: Utc::now(),
                });
            }
            if let Some(hash) = admin_hash {
                let id = uuid::Uuid::new_v4().to_string();
                db.users.push(User {
                    id: id.clone(),
                    username: Some(s.admin_username.clone()),
                    email: format!("{}@local", s.admin_username),
                    name: "Quản trị viên".into(),
                    role: SystemRole::Admin,
                    provider: AuthProvider::Local,
                    active: true,
                    created_at: Utc::now(),
                });
                db.credentials.insert(id.clone(), hash);
                db.memberships.push(Membership {
                    department_id: s.public_tenant.clone(),
                    user_id: id,
                    role: MemberRole::Owner,
                    joined_at: Utc::now(),
                });
                info!(username = %s.admin_username, "seeded local admin account");
            }
        })?;
        Ok(())
    }
}
