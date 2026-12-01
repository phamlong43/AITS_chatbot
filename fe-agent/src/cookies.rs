//! Cookie helpers. Access token: `aits_at` (Path=/). Refresh token: `aits_rt`
//! (Path=/bff — never sent with static asset requests).

use axum::http::{header, HeaderMap, HeaderValue};

pub const ACCESS: &str = "aits_at";
pub const REFRESH: &str = "aits_rt";

pub fn get(headers: &HeaderMap, name: &str) -> Option<String> {
    headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).find_map(|kv| {
        let (k, v) = kv.trim().split_once('=')?;
        (k == name).then(|| v.to_string())
    })
}

pub fn set(name: &str, value: &str, path: &str, max_age: i64, secure: bool) -> HeaderValue {
    let s = format!(
        "{name}={value}; Path={path}; Max-Age={max_age}; HttpOnly; SameSite=Lax{}",
        if secure { "; Secure" } else { "" }
    );
    HeaderValue::from_str(&s).expect("valid cookie")
}

pub fn clear(name: &str, path: &str) -> HeaderValue {
    HeaderValue::from_str(&format!("{name}=; Path={path}; Max-Age=0; HttpOnly; SameSite=Lax")).expect("valid cookie")
}
