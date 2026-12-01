//! Authentication building blocks.
//! * [`jwt`]       — HS256 access/refresh tokens (pure Rust, shared secret with realtime)
//! * [`password`]  — Argon2id hashing
//! * [`otp`]       — 6-digit email OTP challenges
//! * [`ldap`]      — directory login adapter (company AD account)
//! * [`google`]    — Google OAuth/OIDC login (scaffold, B10.1)
//! * [`extractor`] — `AuthUser` axum extractor (Bearer token)

pub mod extractor;
pub mod google;
pub mod jwt;
pub mod ldap;
pub mod otp;
pub mod password;

pub use extractor::AuthUser;
