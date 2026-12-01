//! Minimal HS256 JWT (RFC 7519) — no C dependencies.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::Utc;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TokenKind {
    Access,
    Refresh,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    pub sub: String,
    pub email: String,
    pub name: String,
    pub role: String,
    pub typ: TokenKind,
    pub iat: i64,
    pub exp: i64,
    pub jti: String,
}

#[derive(Debug, thiserror::Error)]
pub enum JwtError {
    #[error("malformed token")]
    Malformed,
    #[error("bad signature")]
    Signature,
    #[error("token expired")]
    Expired,
    #[error("wrong token type")]
    WrongType,
}

pub fn sign(claims: &Claims, secret: &str) -> String {
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
    let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).expect("claims serialise"));
    let signing_input = format!("{header}.{payload}");
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("hmac key");
    mac.update(signing_input.as_bytes());
    let sig = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    format!("{signing_input}.{sig}")
}

pub fn verify(token: &str, secret: &str, expected: TokenKind) -> Result<Claims, JwtError> {
    let mut parts = token.split('.');
    let (Some(h), Some(p), Some(s), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return Err(JwtError::Malformed);
    };
    let header: serde_json::Value =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(h).map_err(|_| JwtError::Malformed)?).map_err(|_| JwtError::Malformed)?;
    if header["alg"] != "HS256" {
        return Err(JwtError::Malformed);
    }
    let sig = URL_SAFE_NO_PAD.decode(s).map_err(|_| JwtError::Malformed)?;
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("hmac key");
    mac.update(format!("{h}.{p}").as_bytes());
    mac.verify_slice(&sig).map_err(|_| JwtError::Signature)?; // constant-time
    let claims: Claims =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(p).map_err(|_| JwtError::Malformed)?).map_err(|_| JwtError::Malformed)?;
    if claims.exp < Utc::now().timestamp() {
        return Err(JwtError::Expired);
    }
    if claims.typ != expected {
        return Err(JwtError::WrongType);
    }
    Ok(claims)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claims(typ: TokenKind, exp_in: i64) -> Claims {
        let now = Utc::now().timestamp();
        Claims { sub: "u1".into(), email: "a@b.c".into(), name: "A".into(), role: "user".into(), typ, iat: now, exp: now + exp_in, jti: "j".into() }
    }

    #[test]
    fn roundtrip() {
        let t = sign(&claims(TokenKind::Access, 60), "secret");
        assert_eq!(verify(&t, "secret", TokenKind::Access).unwrap().sub, "u1");
    }

    #[test]
    fn rejects_tampering_expiry_and_type() {
        let t = sign(&claims(TokenKind::Access, 60), "secret");
        assert!(matches!(verify(&t, "other", TokenKind::Access), Err(JwtError::Signature)));
        assert!(matches!(verify(&t, "secret", TokenKind::Refresh), Err(JwtError::WrongType)));
        let old = sign(&claims(TokenKind::Access, -10), "secret");
        assert!(matches!(verify(&old, "secret", TokenKind::Access), Err(JwtError::Expired)));
    }
}
