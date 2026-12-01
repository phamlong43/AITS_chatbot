//! Email OTP: 6 digits, hashed at rest, TTL, max 5 attempts, 60 s resend cooldown.

use rand::Rng;
use sha2::{Digest, Sha256};

pub const MAX_ATTEMPTS: u32 = 5;
pub const RESEND_COOLDOWN_SECS: i64 = 60;

pub fn generate() -> String {
    format!("{:06}", rand::thread_rng().gen_range(0..1_000_000))
}

pub fn hash(email: &str, code: &str) -> String {
    hex::encode(Sha256::digest(format!("{email}:{code}").as_bytes()))
}
