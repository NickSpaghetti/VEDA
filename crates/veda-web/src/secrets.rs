#![forbid(unsafe_code)]

//! Pure-Rust AEAD (`ChaCha20-Poly1305`) encrypted-at-rest secret vault for
//! plugin API keys and bearer tokens.
//!
//! Derives a dedicated 256-bit subkey from `APP_KEY` via `HKDF-SHA256` with
//! domain separation (`"veda-plugin-secret-v1"`), generates a fresh 96-bit
//! OS-random nonce per write, and binds Additional Authenticated Data (AAD) to
//! `"{plugin_id}:{config_key}"` so ciphertext can never be transplanted across
//! plugins or config rows.

use std::fmt;
use std::fs::File;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};

use crate::routes::env_keys;

const HKDF_SALT: &[u8] = b"veda-secret-vault-salt-v1";
const HKDF_INFO: &[u8] = b"veda-plugin-secret-v1";
const DEV_FALLBACK_KEY: &str = "veda-local-dev-plugin-secret-key";

static NONCE_FALLBACK_SEQ: AtomicU64 = AtomicU64::new(1);

/// Errors returned by [`encrypt_secret`] or [`decrypt_secret`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretError {
    /// Provided secret plaintext was empty after trimming.
    EmptySecret,
    /// Hex-encoded ciphertext or nonce was malformed.
    InvalidEncoding,
    /// AEAD authentication failed (wrong `APP_KEY`, tampered ciphertext, or mismatched AAD).
    AuthenticationFailed,
    /// Production runtime requires a non-default `APP_KEY` before encrypting secrets.
    InsecureProductionAppKey,
}

impl fmt::Display for SecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptySecret => write!(f, "API key cannot be empty."),
            Self::InvalidEncoding => write!(f, "Stored encrypted credential is malformed."),
            Self::AuthenticationFailed => {
                write!(
                    f,
                    "Failed to decrypt credential (key mismatch or tampered data)."
                )
            }
            Self::InsecureProductionAppKey => write!(
                f,
                "Set a unique APP_KEY environment variable before storing encrypted secrets in production."
            ),
        }
    }
}

impl std::error::Error for SecretError {}

/// Encrypted credential payload ready to persist in `plugin_config_values`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncryptedSecret {
    /// Hex-encoded AEAD ciphertext + 16-byte Poly1305 tag.
    pub ciphertext_hex: String,
    /// Hex-encoded 12-byte (96-bit) random nonce.
    pub nonce_hex: String,
    /// Non-sensitive masked display hint (last 4 characters when length >= 8).
    pub key_hint: String,
}

const ALL_ZERO_APP_KEY: &str = "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

fn ensure_safe_app_key() -> Result<(), SecretError> {
    let is_prod =
        std::env::var(env_keys::APP_ENV).is_ok_and(|v| v.trim().eq_ignore_ascii_case("production"));
    if !is_prod {
        return Ok(());
    }
    let key = std::env::var(env_keys::APP_KEY).unwrap_or_default();
    let trimmed = key.trim();
    if trimmed.is_empty() || trimmed == ALL_ZERO_APP_KEY || trimmed == DEV_FALLBACK_KEY {
        return Err(SecretError::InsecureProductionAppKey);
    }
    Ok(())
}

fn scrub_bytes(buf: &mut [u8]) {
    buf.fill(0);
    std::hint::black_box(buf);
}

fn derive_vault_key() -> [u8; 32] {
    let ikm = std::env::var(env_keys::APP_KEY)
        .ok()
        .filter(|k| !k.trim().is_empty())
        .unwrap_or_else(|| DEV_FALLBACK_KEY.to_owned());
    let hk = Hkdf::<Sha256>::new(Some(HKDF_SALT), ikm.as_bytes());
    let mut okm = [0u8; 32];
    // 32 bytes is always <= 255 * 32 for SHA-256 HKDF, so expand cannot fail.
    let _ = hk.expand(HKDF_INFO, &mut okm);
    okm
}

fn hmac_sha256(key: &[u8; 32], message: &[u8]) -> [u8; 32] {
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..32 {
        ipad[i] ^= key[i];
        opad[i] ^= key[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(message);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    let mut out = [0u8; 32];
    out.copy_from_slice(&outer.finalize());
    scrub_bytes(&mut ipad);
    scrub_bytes(&mut opad);
    out
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Signs opaque plugin panel state JSON with an HMAC-SHA256 bound to
/// `plugin_id` and `target_id` so tampered client form values are rejected.
#[must_use]
pub fn sign_panel_state(plugin_id: &str, target_id: &str, state_json: &str) -> String {
    if state_json.is_empty() || state_json.len() > veda_core::plugin_ui::MAX_PANEL_STATE_BYTES {
        return String::new();
    }
    let mut key = derive_vault_key();
    let msg = format!("veda-panel-state-v1:{plugin_id}:{target_id}:{state_json}");
    let tag = hmac_sha256(&key, msg.as_bytes());
    scrub_bytes(&mut key);
    format!("{}.{state_json}", encode_hex(&tag))
}

/// Verifies an HMAC-signed panel state token and returns the parsed JSON value.
#[must_use]
pub fn verify_panel_state(
    plugin_id: &str,
    target_id: &str,
    signed_token: &str,
) -> Option<serde_json::Value> {
    let (tag_hex, state_json) = signed_token.split_once('.')?;
    if state_json.is_empty() || state_json.len() > veda_core::plugin_ui::MAX_PANEL_STATE_BYTES {
        return None;
    }
    let provided = decode_hex(tag_hex).ok()?;
    let mut key = derive_vault_key();
    let msg = format!("veda-panel-state-v1:{plugin_id}:{target_id}:{state_json}");
    let expected = hmac_sha256(&key, msg.as_bytes());
    scrub_bytes(&mut key);
    if !ct_eq(&provided, &expected) {
        return None;
    }
    serde_json::from_str::<serde_json::Value>(state_json).ok()
}

fn random_nonce_12() -> [u8; 12] {
    let mut buf = [0u8; 12];
    if let Ok(mut file) = File::open("/dev/urandom")
        && file.read_exact(&mut buf).is_ok()
    {
        return buf;
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0u128, |d| d.as_nanos());
    let seq = NONCE_FALLBACK_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut hasher = Sha256::new();
    hasher.update(nanos.to_le_bytes());
    hasher.update(seq.to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    let digest = hasher.finalize();
    buf.copy_from_slice(&digest[..12]);
    buf
}

fn make_key_hint(plaintext: &str) -> String {
    let chars: Vec<char> = plaintext.chars().collect();
    if chars.len() >= 8 {
        let tail: String = chars[chars.len() - 4..].iter().collect();
        format!("••••{tail}")
    } else {
        "••••".to_owned()
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(char::from(HEX[usize::from(b >> 4)]));
        out.push(char::from(HEX[usize::from(b & 0x0f)]));
    }
    out
}

fn decode_hex(s: &str) -> Result<Vec<u8>, SecretError> {
    if !s.len().is_multiple_of(2) {
        return Err(SecretError::InvalidEncoding);
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.as_chunks::<2>().0 {
        let hi = hex_nibble(chunk[0]).ok_or(SecretError::InvalidEncoding)?;
        let lo = hex_nibble(chunk[1]).ok_or(SecretError::InvalidEncoding)?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Encrypts `plaintext` with `ChaCha20-Poly1305` using AAD bound to
/// `"{plugin_id}:{config_key}"`.
///
/// # Errors
///
/// Returns [`SecretError::EmptySecret`] if `plaintext` is blank.
pub fn encrypt_secret(
    plugin_id: &str,
    config_key: &str,
    plaintext: &str,
) -> Result<EncryptedSecret, SecretError> {
    let trimmed = plaintext.trim();
    if trimmed.is_empty() {
        return Err(SecretError::EmptySecret);
    }
    ensure_safe_app_key()?;
    let mut key_bytes = derive_vault_key();
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&key_bytes));
    scrub_bytes(&mut key_bytes);
    let nonce_bytes = random_nonce_12();
    let nonce = Nonce::from_slice(&nonce_bytes);
    let aad = format!("{plugin_id}:{config_key}");

    let ciphertext = cipher
        .encrypt(
            nonce,
            Payload {
                msg: trimmed.as_bytes(),
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| SecretError::AuthenticationFailed)?;

    Ok(EncryptedSecret {
        ciphertext_hex: encode_hex(&ciphertext),
        nonce_hex: encode_hex(&nonce_bytes),
        key_hint: make_key_hint(trimmed),
    })
}

/// Decrypts a stored `ChaCha20-Poly1305` secret, verifying AAD against
/// `"{plugin_id}:{config_key}"`.
///
/// # Errors
///
/// Returns [`SecretError::InvalidEncoding`] or [`SecretError::AuthenticationFailed`].
pub fn decrypt_secret(
    plugin_id: &str,
    config_key: &str,
    ciphertext_hex: &str,
    nonce_hex: &str,
) -> Result<String, SecretError> {
    let ct = decode_hex(ciphertext_hex)?;
    let nonce_vec = decode_hex(nonce_hex)?;
    if nonce_vec.len() != 12 {
        return Err(SecretError::InvalidEncoding);
    }
    let mut key_bytes = derive_vault_key();
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&key_bytes));
    scrub_bytes(&mut key_bytes);
    let nonce = Nonce::from_slice(&nonce_vec);
    let aad = format!("{plugin_id}:{config_key}");

    let plain = cipher
        .decrypt(
            nonce,
            Payload {
                msg: &ct,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| SecretError::AuthenticationFailed)?;

    String::from_utf8(plain).map_err(|_| SecretError::InvalidEncoding)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aead_round_trips_and_rejects_cross_plugin_aad_tampering()
    -> Result<(), Box<dyn std::error::Error>> {
        let enc = encrypt_secret("auto-dev-vin", "api_key", "demo-plugin-token-1234abcd")?;
        assert_eq!(enc.key_hint, "••••abcd");
        assert!(!enc.ciphertext_hex.contains("demo-plugin"));

        let dec = decrypt_secret(
            "auto-dev-vin",
            "api_key",
            &enc.ciphertext_hex,
            &enc.nonce_hex,
        )?;
        assert_eq!(dec, "demo-plugin-token-1234abcd");

        // Swapping the ciphertext to a different plugin ID must fail AEAD auth.
        let tampered = decrypt_secret(
            "other-plugin",
            "api_key",
            &enc.ciphertext_hex,
            &enc.nonce_hex,
        );
        assert_eq!(tampered, Err(SecretError::AuthenticationFailed));
        Ok(())
    }

    #[test]
    fn signed_panel_state_rejects_tampering_and_cross_plugin_replay() {
        let token = sign_panel_state("foobar-e85-blend", "e85-blend", r#"{"tank_gal":12.0}"#);
        assert!(token.contains('.'));

        let ok = verify_panel_state("foobar-e85-blend", "e85-blend", &token);
        assert_eq!(ok, Some(serde_json::json!({ "tank_gal": 12.0 })));

        let tampered = token.replace("12.0", "99.0");
        assert!(verify_panel_state("foobar-e85-blend", "e85-blend", &tampered).is_none());

        assert!(verify_panel_state("other-plugin", "e85-blend", &token).is_none());
    }
}
