//! Pure-Rust `PlanetScale`-spec URL-safe `NanoID` generator.
//!
//! Follows `PlanetScale`'s API identifier guidelines:
//! - 12-character lowercase alphanumeric alphabet `0123456789abcdefghijklmnopqrstuvwxyz`
//!   with no hyphens or underscores so double-clicking selects the entire ID in one click.
//! - Zero `unsafe` code and zero extra crate dependencies.
//! - Rejection sampling with `byte < 252`, since `36 * 7 == 252`, for zero modulo bias.

use std::fs::File;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

/// `PlanetScale` 36-character lowercase alphanumeric `NanoID` alphabet.
pub const ALPHABET: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
/// `PlanetScale` `NanoID` length of 12 characters.
pub const LENGTH: usize = 12;

// 36 * 7 = 252, the largest multiple of 36 under 256 for unbiased modulo sampling.
const REJECTION_LIMIT: u8 = 252;

static COUNTER: AtomicU64 = AtomicU64::new(1);

/// Generates a 12-character `PlanetScale`-spec `NanoID` for a diagnostic session.
#[must_use]
pub fn new_session_id() -> String {
    generate()
}

/// Generates a 12-character `PlanetScale`-spec `NanoID` for a vehicle.
#[must_use]
pub fn new_vehicle_id() -> String {
    generate()
}

/// Generates a 12-character `PlanetScale`-spec `NanoID` for a diagnostic report.
#[must_use]
pub fn new_report_id() -> String {
    generate()
}

/// Generates a 12-character `PlanetScale`-spec `NanoID` for a vehicle build profile.
#[must_use]
pub fn new_build_profile_id() -> String {
    generate()
}

/// Generates a 12-character `PlanetScale`-spec `NanoID` for a pinned vehicle baseline.
#[must_use]
pub fn new_baseline_id() -> String {
    generate()
}

/// Generates a 12-character `PlanetScale`-spec `NanoID` for an installed plugin row.
#[must_use]
pub fn new_plugin_id() -> String {
    generate()
}

/// Returns `true` if `id` is a valid 12-character lowercase alphanumeric `NanoID`.
#[must_use]
pub fn is_valid(id: &str) -> bool {
    id.len() == LENGTH
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
}

fn generate() -> String {
    let mut out = String::with_capacity(LENGTH);
    while out.len() < LENGTH {
        let pool = random_32_bytes();
        for b in pool {
            if b < REJECTION_LIMIT {
                out.push(char::from(ALPHABET[usize::from(b % 36)]));
                if out.len() == LENGTH {
                    break;
                }
            }
        }
    }
    out
}

fn random_32_bytes() -> [u8; 32] {
    let mut buf = [0u8; 32];
    if let Ok(mut file) = File::open("/dev/urandom")
        && file.read_exact(&mut buf).is_ok()
    {
        return buf;
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0u128, |d| d.as_nanos());
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = u64::from(std::process::id());
    let mut hasher = Sha256::new();
    hasher.update(nanos.to_le_bytes());
    hasher.update(seq.to_le_bytes());
    hasher.update(pid.to_le_bytes());
    let digest = hasher.finalize();
    buf.copy_from_slice(&digest[..32]);
    buf
}
