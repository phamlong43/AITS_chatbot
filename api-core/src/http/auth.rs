//! Login flows (timeline B10.1 / B10.2): local + LDAP username/password,
//! email OTP, refresh rotation, logout.

use std::sync::Arc;

use axum::{extract::State, Json};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tracing::info;

use crate::{
    auth::{
        jwt::{self, Claims, TokenKind},
        otp, password,
    },
    domain::{normalize_email, normalize_username, is_valid_email, AuthProvider, MemberRole, Membership, OtpChallenge, SystemRole, User},
    error::{ApiError, ApiResult},
    state::AppState,
};

type S = State<Arc<AppState>>;

#[derive(Serialize)]
pub struct TokenPair {
    pub access_token: String,
    pub refresh_token: String,
    pub token_type: &'static str,
    pub expires_in: i64,
    pub user: User,
}

fn issue(st: &AppState, user: &User) -> ApiResult<TokenPair> {
    let now = Utc::now().timestamp();
    let role = match user.role {
        SystemRole::Admin => "admin",
        SystemRole::User => "user",
    };
    let mk = |typ, ttl: i64| Claims {
        sub: user.id.clone(),
        email: user.email.clone(),
        name: user.name.clone(),
        role: role.into(),
        typ,
        iat: now,
        exp: now + ttl,
        jti: uuid::Uuid::new_v4().to_string(),
    };
    let access = mk(TokenKind::Access, st.settings.access_ttl_secs);
    let refresh = mk(TokenKind::Refresh, st.settings.refresh_ttl_secs);
    st.store.write(|db| {
        db.refresh_tokens.insert(refresh.jti.clone());
    })?;
    Ok(TokenPair {
        access_token: jwt::sign(&access, &st.settings.jwt_secret),
        refresh_token: jwt::sign(&refresh, &st.settings.jwt_secret),
        token_type: "Bearer",
        expires_in: st.settings.access_ttl_secs,
        user: user.clone(),
    })
}

/// Create a user and auto-join the company-wide department.
fn create_user(st: &AppState, username: Option<String>, email: String, name: String, provider: AuthProvider) -> ApiResult<User> {
    let user = User {
        id: uuid::Uuid::new_v4().to_string(),
        username,
        email,
        name,
        role: SystemRole::User,
        provider,
        active: true,
        created_at: Utc::now(),
    };
    let u = user.clone();
    let public = st.settings.public_tenant.clone();
    st.store.write(move |db| {
        db.memberships.push(Membership { department_id: public, user_id: u.id.clone(), role: MemberRole::Member, joined_at: Utc::now() });
        db.users.push(u);
    })?;
    info!(user = %user.id, ?provider, "user created");
    Ok(user)
}

#[derive(Deserialize)]
pub struct LoginBody {
    username: String,
    password: String,
    /// "local" (default) | "ldap"
    #[serde(default)]
    provider: Option<String>,
}

pub async fn login(State(st): S, Json(b): Json<LoginBody>) -> ApiResult<Json<TokenPair>> {
    let username = normalize_username(&b.username);
    if username.is_empty() || b.password.is_empty() {
        return Err(ApiError::BadRequest("username and password are required".into()));
    }
    let local = st.store.read(|db| {
        db.users
            .iter()
            .find(|u| u.username.as_deref() == Some(username.as_str()) && u.provider == AuthProvider::Local)
            .map(|u| (u.clone(), db.credentials.get(&u.id).cloned()))
    });
    // Break-glass local accounts first (admin works even if LDAP is down).
    if b.provider.as_deref() != Some("ldap") {
        if let Some((user, Some(hash))) = local {
            if user.active && password::verify(&b.password, &hash) {
                return Ok(Json(issue(&st, &user)?));
            }
            return Err(ApiError::Unauthorized("sai tên đăng nhập hoặc mật khẩu".into()));
        }
        if b.provider.as_deref() == Some("local") {
            return Err(ApiError::Unauthorized("sai tên đăng nhập hoặc mật khẩu".into()));
        }
    }
    // Company directory account
    let ident = st.directory.authenticate(&username, &b.password).await?;
    let existing = st.store.read(|db| db.users.iter().find(|u| u.username.as_deref() == Some(ident.username.as_str())).cloned());
    let user = match existing {
        Some(u) => u,
        None => create_user(&st, Some(ident.username.clone()), ident.email.clone(), ident.display_name.clone(), AuthProvider::Ldap)?,
    };
    if !user.active {
        return Err(ApiError::Unauthorized("tài khoản đã bị khoá".into()));
    }
    // refresh AD group membership at every login (drives source-ACL filtering)
    let (uid, sids) = (user.id.clone(), ident.sids);
    st.store.write(|db| {
        db.principals.insert(uid, sids);
    })?;
    Ok(Json(issue(&st, &user)?))
}

#[derive(Deserialize)]
pub struct OtpRequestBody {
    email: String,
}

pub async fn otp_request(State(st): S, Json(b): Json<OtpRequestBody>) -> ApiResult<Json<Value>> {
    let email = normalize_email(&b.email);
    if !is_valid_email(&email) {
        return Err(ApiError::BadRequest("email không hợp lệ".into()));
    }
    let now = Utc::now();
    let recent = st.store.read(|db| {
        db.otps.iter().find(|o| o.email == email).map(|o| (now - o.last_sent_at).num_seconds() < otp::RESEND_COOLDOWN_SECS)
    });
    if recent == Some(true) {
        return Err(ApiError::TooManyRequests(format!("vui lòng đợi {} giây trước khi gửi lại mã", otp::RESEND_COOLDOWN_SECS)));
    }
    let code = otp::generate();
    let challenge = OtpChallenge {
        email: email.clone(),
        code_hash: otp::hash(&email, &code),
        expires_at: now + Duration::seconds(st.settings.otp_ttl_secs),
        attempts: 0,
        last_sent_at: now,
    };
    st.store.write(|db| {
        db.otps.retain(|o| o.email != email && o.expires_at > now);
        db.otps.push(challenge);
    })?;
    // Email delivery (SMTP) is out of scope for dev; the code is logged / echoed.
    info!(%email, "OTP issued (dev: code logged) code={code}");
    let mut resp = json!({"sent": true, "expires_in": st.settings.otp_ttl_secs, "resend_after": otp::RESEND_COOLDOWN_SECS});
    if st.settings.otp_dev_echo {
        resp["dev_code"] = json!(code);
    }
    Ok(Json(resp))
}

#[derive(Deserialize)]
pub struct OtpVerifyBody {
    email: String,
    code: String,
}

pub async fn otp_verify(State(st): S, Json(b): Json<OtpVerifyBody>) -> ApiResult<Json<TokenPair>> {
    let email = normalize_email(&b.email);
    let code = b.code.trim().to_string();
    let now = Utc::now();
    let outcome: Result<(), ApiError> = st.store.write(|db| {
        let Some(ch) = db.otps.iter_mut().find(|o| o.email == email) else {
            return Err(ApiError::Unauthorized("mã không đúng hoặc đã hết hạn".into()));
        };
        if ch.expires_at < now {
            return Err(ApiError::Unauthorized("mã đã hết hạn".into()));
        }
        if ch.attempts >= otp::MAX_ATTEMPTS {
            return Err(ApiError::TooManyRequests("nhập sai quá nhiều lần, hãy yêu cầu mã mới".into()));
        }
        if ch.code_hash != otp::hash(&email, &code) {
            ch.attempts += 1;
            return Err(ApiError::Unauthorized("mã không đúng".into()));
        }
        db.otps.retain(|o| o.email != email);
        Ok(())
    })?;
    outcome?;
    let existing = st.store.read(|db| db.users.iter().find(|u| u.email == email).cloned());
    let user = match existing {
        Some(u) if !u.active => return Err(ApiError::Unauthorized("tài khoản đã bị khoá".into())),
        Some(u) => u,
        None => {
            let name = email.split('@').next().unwrap_or(&email).to_string();
            create_user(&st, None, email.clone(), name, AuthProvider::Otp)?
        }
    };
    Ok(Json(issue(&st, &user)?))
}

#[derive(Deserialize)]
pub struct RefreshBody {
    refresh_token: String,
}

/// Rotation: the old refresh token is revoked when a new pair is issued.
pub async fn refresh(State(st): S, Json(b): Json<RefreshBody>) -> ApiResult<Json<TokenPair>> {
    let claims = jwt::verify(&b.refresh_token, &st.settings.jwt_secret, TokenKind::Refresh)
        .map_err(|e| ApiError::Unauthorized(e.to_string()))?;
    let was_active = st.store.write(|db| db.refresh_tokens.remove(&claims.jti))?;
    if !was_active {
        return Err(ApiError::Unauthorized("refresh token revoked".into()));
    }
    let user = st
        .store
        .read(|db| db.users.iter().find(|u| u.id == claims.sub).cloned())
        .filter(|u| u.active)
        .ok_or_else(|| ApiError::Unauthorized("user disabled".into()))?;
    Ok(Json(issue(&st, &user)?))
}

pub async fn logout(State(st): S, Json(b): Json<RefreshBody>) -> ApiResult<Json<Value>> {
    if let Ok(claims) = jwt::verify(&b.refresh_token, &st.settings.jwt_secret, TokenKind::Refresh) {
        st.store.write(|db| {
            db.refresh_tokens.remove(&claims.jti);
        })?;
    }
    Ok(Json(json!({"ok": true})))
}
