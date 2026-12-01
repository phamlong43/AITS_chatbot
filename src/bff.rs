//! BFF handlers: auth (cookie issuance), session, generic streaming proxy
//! with refresh-on-401 (single-flight) and a CSRF header check.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    body::{Body, Bytes},
    extract::{Path, RawQuery, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use futures::StreamExt;
use serde_json::{json, Value};
use tokio::sync::Mutex;
use tracing::warn;

use crate::{config::Settings, cookies};

#[derive(Clone)]
struct Tokens {
    access: String,
    refresh: String,
    expires_in: i64,
}

pub struct Bff {
    http: reqwest::Client,
    cfg: Settings,
    /// Single-flight refresh: old refresh token → freshly issued pair (30 s).
    refresh_lock: Mutex<HashMap<String, (Instant, Tokens)>>,
}

type S = State<Arc<Bff>>;

const CSRF_HEADER: &str = "x-requested-with";
const CSRF_VALUE: &str = "aits-fe";
const REFRESH_TTL: i64 = 14 * 24 * 3600;

fn json_error(status: StatusCode, msg: &str) -> Response {
    (status, Json(json!({"error": msg, "status": status.as_u16()}))).into_response()
}

impl Bff {
    pub fn new(cfg: Settings) -> anyhow::Result<Self> {
        Ok(Self {
            // no global timeout: SSE responses are long-lived
            http: reqwest::Client::builder().connect_timeout(Duration::from_secs(5)).build()?,
            cfg,
            refresh_lock: Mutex::new(HashMap::new()),
        })
    }

    fn token_cookies(&self, headers: &mut HeaderMap, t: &Tokens) {
        headers.append(header::SET_COOKIE, cookies::set(cookies::ACCESS, &t.access, "/", t.expires_in, self.cfg.cookie_secure));
        headers.append(header::SET_COOKIE, cookies::set(cookies::REFRESH, &t.refresh, "/bff", REFRESH_TTL, self.cfg.cookie_secure));
    }

    /// Refresh with single-flight semantics so parallel 401s rotate only once.
    async fn refresh(&self, refresh_token: &str) -> Option<Tokens> {
        let mut cache = self.refresh_lock.lock().await;
        cache.retain(|_, (t, _)| t.elapsed() < Duration::from_secs(30));
        if let Some((_, t)) = cache.get(refresh_token) {
            return Some(t.clone());
        }
        let resp = self
            .http
            .post(format!("{}/api/v1/auth/refresh", self.cfg.api_core_url))
            .json(&json!({"refresh_token": refresh_token}))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let v: Value = resp.json().await.ok()?;
        let t = tokens_from(&v)?;
        cache.insert(refresh_token.to_string(), (Instant::now(), t.clone()));
        Some(t)
    }
}

fn tokens_from(v: &Value) -> Option<Tokens> {
    Some(Tokens {
        access: v["access_token"].as_str()?.to_string(),
        refresh: v["refresh_token"].as_str()?.to_string(),
        expires_in: v["expires_in"].as_i64().unwrap_or(3600),
    })
}

fn check_csrf(method: &Method, headers: &HeaderMap) -> Result<(), Response> {
    if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return Ok(());
    }
    if headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok()) == Some(CSRF_VALUE) {
        Ok(())
    } else {
        Err(json_error(StatusCode::FORBIDDEN, "missing CSRF header"))
    }
}

/// Forward an auth call to api-core; on success move tokens into cookies and
/// return only the user object to the browser.
async fn auth_call(bff: &Bff, path: &str, headers: &HeaderMap, body: Bytes) -> Response {
    if let Err(r) = check_csrf(&Method::POST, headers) {
        return r;
    }
    let resp = match bff
        .http
        .post(format!("{}/api/v1/auth/{path}", bff.cfg.api_core_url))
        .header(header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => return json_error(StatusCode::BAD_GATEWAY, &format!("api-core unreachable: {e}")),
    };
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        return (status, Json(v)).into_response();
    }
    match tokens_from(&v) {
        Some(t) => {
            let mut out = Json(json!({"user": v["user"]})).into_response();
            bff.token_cookies(out.headers_mut(), &t);
            out
        }
        // e.g. otp/request: no tokens, pass through
        None => (status, Json(v)).into_response(),
    }
}

pub async fn login(State(bff): S, headers: HeaderMap, body: Bytes) -> Response {
    auth_call(&bff, "login", &headers, body).await
}

pub async fn otp_request(State(bff): S, headers: HeaderMap, body: Bytes) -> Response {
    auth_call(&bff, "otp/request", &headers, body).await
}

pub async fn otp_verify(State(bff): S, headers: HeaderMap, body: Bytes) -> Response {
    auth_call(&bff, "otp/verify", &headers, body).await
}

pub async fn logout(State(bff): S, headers: HeaderMap) -> Response {
    if let Some(rt) = cookies::get(&headers, cookies::REFRESH) {
        let _ = bff
            .http
            .post(format!("{}/api/v1/auth/logout", bff.cfg.api_core_url))
            .json(&json!({"refresh_token": rt}))
            .send()
            .await;
    }
    let mut out = Json(json!({"ok": true})).into_response();
    out.headers_mut().append(header::SET_COOKIE, cookies::clear(cookies::ACCESS, "/"));
    out.headers_mut().append(header::SET_COOKIE, cookies::clear(cookies::REFRESH, "/bff"));
    out
}

pub async fn session(State(bff): S, headers: HeaderMap) -> Response {
    forward(&bff, &bff.cfg.api_core_url, "users/me", None, Method::GET, &headers, Bytes::new()).await
}

pub async fn proxy_api(State(bff): S, Path(path): Path<String>, RawQuery(q): RawQuery, method: Method, headers: HeaderMap, body: Bytes) -> Response {
    if let Err(r) = check_csrf(&method, &headers) {
        return r;
    }
    forward(&bff, &bff.cfg.api_core_url, &path, q, method, &headers, body).await
}

pub async fn proxy_realtime(State(bff): S, Path(path): Path<String>, RawQuery(q): RawQuery, method: Method, headers: HeaderMap, body: Bytes) -> Response {
    if let Err(r) = check_csrf(&method, &headers) {
        return r;
    }
    forward(&bff, &bff.cfg.realtime_url, &path, q, method, &headers, body).await
}

async fn send(bff: &Bff, url: &str, method: &Method, headers: &HeaderMap, body: &Bytes, access: Option<&str>) -> Result<reqwest::Response, reqwest::Error> {
    let m = reqwest::Method::from_bytes(method.as_str().as_bytes()).unwrap_or(reqwest::Method::GET);
    let mut req = bff.http.request(m, url).body(body.clone());
    if let Some(ct) = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()) {
        req = req.header(reqwest::header::CONTENT_TYPE, ct);
    }
    if let Some(a) = headers.get(header::ACCEPT).and_then(|v| v.to_str().ok()) {
        req = req.header(reqwest::header::ACCEPT, a);
    }
    if let Some(t) = access {
        req = req.bearer_auth(t);
    }
    req.send().await
}

/// Proxy with Bearer injection, one refresh+retry on 401, streamed response.
async fn forward(bff: &Bff, base: &str, path: &str, query: Option<String>, method: Method, headers: &HeaderMap, body: Bytes) -> Response {
    if path.contains("..") {
        return json_error(StatusCode::BAD_REQUEST, "invalid path");
    }
    if body.len() > bff.cfg.max_body_mb * 1024 * 1024 {
        return json_error(StatusCode::PAYLOAD_TOO_LARGE, "body too large");
    }
    let url = match query {
        Some(q) if !q.is_empty() => format!("{base}/api/v1/{path}?{q}"),
        _ => format!("{base}/api/v1/{path}"),
    };
    let access = cookies::get(headers, cookies::ACCESS);
    let mut new_tokens: Option<Tokens> = None;

    let mut resp = match send(bff, &url, &method, headers, &body, access.as_deref()).await {
        Ok(r) => r,
        Err(e) => return json_error(StatusCode::BAD_GATEWAY, &format!("upstream unreachable: {e}")),
    };
    if resp.status().as_u16() == 401 {
        if let Some(rt) = cookies::get(headers, cookies::REFRESH) {
            if let Some(t) = bff.refresh(&rt).await {
                match send(bff, &url, &method, headers, &body, Some(&t.access)).await {
                    Ok(r) => resp = r,
                    Err(e) => return json_error(StatusCode::BAD_GATEWAY, &format!("upstream unreachable: {e}")),
                }
                new_tokens = Some(t);
            } else {
                warn!("refresh failed — session expired");
            }
        }
    }

    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut builder = Response::builder().status(status);
    for name in [header::CONTENT_TYPE, header::CACHE_CONTROL, header::CONTENT_DISPOSITION] {
        if let Some(v) = resp.headers().get(name.as_str()) {
            if let Ok(hv) = HeaderValue::from_bytes(v.as_bytes()) {
                builder = builder.header(name, hv);
            }
        }
    }
    for extra in ["x-vercel-ai-ui-message-stream", "x-accel-buffering"] {
        if let Some(v) = resp.headers().get(extra) {
            if let Ok(hv) = HeaderValue::from_bytes(v.as_bytes()) {
                builder = builder.header(extra, hv);
            }
        }
    }
    let stream = resp.bytes_stream().map(|r| r.map_err(std::io::Error::other));
    let mut out = builder.body(Body::from_stream(stream)).unwrap_or_else(|_| json_error(StatusCode::BAD_GATEWAY, "bad upstream response"));
    if let Some(t) = new_tokens {
        bff.token_cookies(out.headers_mut(), &t);
    } else if status == StatusCode::UNAUTHORIZED {
        out.headers_mut().append(header::SET_COOKIE, cookies::clear(cookies::ACCESS, "/"));
    }
    out
}
