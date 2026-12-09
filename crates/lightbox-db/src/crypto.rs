//! Password and token formats used by Immich v3.4.2.
//!
//! Passwords are bcrypt with cost 10. Session tokens and API keys are random
//! base64 text with non-word characters stripped, then stored as the SHA-256
//! of that UTF-8 string (bytea). Shared-link keys are the raw bytes.

use base64::Engine;
use sha2::{Digest, Sha256};

/// Same dummy hash Immich compares when the email does not exist, so login
/// timing does not reveal whether the account is real.
pub const DUMMY_PASSWORD_HASH: &str =
    "$2b$10$abcdefghijklmnopqrstuuABCDEFGHIJKLMNOPQRSTUVWXYZabcde";

pub fn hash_password(password: &str) -> Result<String, bcrypt::BcryptError> {
    bcrypt::hash(password, 10)
}

pub fn verify_password(password: &str, hash: Option<&str>) -> bool {
    bcrypt::verify(password, hash.unwrap_or(DUMMY_PASSWORD_HASH)).unwrap_or(false)
}

/// `randomBytes(32).toString('base64').replace(/\W/g, '')`
pub fn random_token() -> String {
    let bytes: [u8; 32] = rand::random();
    base64::engine::general_purpose::STANDARD
        .encode(bytes)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect()
}

pub fn random_bytes(len: usize) -> Vec<u8> {
    (0..len).map(|_| rand::random::<u8>()).collect()
}

pub fn sha256_bytes(value: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(value.as_bytes());
    hasher.finalize().into()
}

pub fn sha1_bytes(bytes: &[u8]) -> [u8; 20] {
    let mut hasher = sha1::Sha1::new();
    hasher.update(bytes);
    hasher.finalize().into()
}

pub fn b64_standard(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub fn b64url(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// Shared-link keys are hex when 100 characters, otherwise base64url.
pub fn share_cookie(password_hash: &str, key: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(password_hash.as_bytes());
    hasher.update(key);
    hex::encode(hasher.finalize())
}

pub fn decode_share_key(value: &str) -> Option<Vec<u8>> {
    if value.len() == 100 && value.chars().all(|c| c.is_ascii_hexdigit()) {
        return hex::decode(value).ok();
    }
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(value)
        .ok()
        .or_else(|| base64::engine::general_purpose::URL_SAFE.decode(value).ok())
        .or_else(|| base64::engine::general_purpose::STANDARD.decode(value).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_round_trip_and_dummy_hash_does_not_panic() {
        let hash = hash_password("correct horse").unwrap();
        assert!(verify_password("correct horse", Some(&hash)));
        assert!(!verify_password("wrong", Some(&hash)));
        assert!(!verify_password("anything", None));
    }

    #[test]
    fn token_is_word_characters() {
        let token = random_token();
        assert!(!token.is_empty());
        assert!(token.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
        assert_eq!(sha256_bytes(&token).len(), 32);
    }
}
