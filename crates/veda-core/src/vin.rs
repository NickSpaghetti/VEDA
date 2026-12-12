//! Pure-Rust ISO 3779 / 49 CFR Part 565 VIN validation, offline decoding,
//! `.TC` / `.CSV` extraction, and privacy-safe keyed fingerprinting.
//!
//! All parsing and validation uses explicit byte scanning with zero `unsafe`
//! code and zero regular expressions.

use core::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::tc::{BLOCK_HEADER_MIN_LEN, BLOCK_TYPE_STRING_TABLE};

const VIN_WEIGHTS: [u32; 17] = [8, 7, 6, 5, 4, 3, 2, 10, 0, 9, 8, 7, 6, 5, 4, 3, 2];

/// Geographic manufacturing region derived from ISO 3779 VIN position 1.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VinRegion {
    /// United States (`1`, `4`, `5`, `7`).
    UnitedStates,
    /// Canada (`2`).
    Canada,
    /// Mexico (`3`).
    Mexico,
    /// Japan (`J`).
    Japan,
    /// South Korea (`K`).
    SouthKorea,
    /// China (`L`).
    China,
    /// United Kingdom (`S`).
    UnitedKingdom,
    /// Germany (`W`).
    Germany,
    /// France or Spain (`V`).
    FranceOrSpain,
    /// Sweden or Finland (`Y`).
    SwedenOrFinland,
    /// Italy (`Z`).
    Italy,
    /// Australia (`6`).
    Australia,
    /// South America (`8`, `9`).
    SouthAmerica,
    /// Other international manufacturing region.
    #[default]
    International,
}

impl VinRegion {
    /// Returns a human-readable display name for this manufacturing region.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnitedStates => "United States",
            Self::Canada => "Canada",
            Self::Mexico => "Mexico",
            Self::Japan => "Japan",
            Self::SouthKorea => "South Korea",
            Self::China => "China",
            Self::UnitedKingdom => "United Kingdom",
            Self::Germany => "Germany",
            Self::FranceOrSpain => "France / Spain",
            Self::SwedenOrFinland => "Sweden / Finland",
            Self::Italy => "Italy",
            Self::Australia => "Australia",
            Self::SouthAmerica => "South America",
            Self::International => "International",
        }
    }
}

impl fmt::Display for VinRegion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Decoded offline metadata from a valid 17-character ISO 3779 VIN.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecodedVin {
    /// 3-character World Manufacturer Identifier (positions 1..=3).
    pub wmi: String,
    /// Privacy-safe 11-character masked prefix (`vin[0..8] + "*" + vin[9..11]`).
    /// Strips both the check digit (pos 9) and 6-digit serial (pos 12..17).
    pub masked_prefix: String,
    /// Decoded manufacturer / make name from the offline WMI table, if known.
    pub make: Option<String>,
    /// Decoded model year (1980..=2039), if valid.
    pub model_year: Option<u16>,
    /// Geographic manufacturing region derived from position 1.
    pub region: VinRegion,
    /// Whether the North American weighted modulo-11 check digit at position 9 passed.
    pub check_digit_valid: bool,
}

impl DecodedVin {
    /// Builds a clean default vehicle display name such as `"2017 Ford"` or `"Ford (1FA)"`.
    #[must_use]
    pub fn default_display_name(&self) -> String {
        match (self.model_year, self.make.as_deref()) {
            (Some(yr), Some(mk)) => format!("{yr} {mk}"),
            (None, Some(mk)) => mk.to_owned(),
            (Some(yr), None) => format!("{yr} Vehicle ({})", self.wmi),
            (None, None) => format!("Vehicle ({})", self.wmi),
        }
    }
}

/// Validates and decodes a candidate 17-character VIN offline.
///
/// Returns `None` if `raw` is not 17 valid ISO 3779 characters, is a known
/// scanner placeholder (`00000000000000000`, `11111111111111111`,
/// `12345678976543210`), has low character entropy, or fails the North American
/// check digit without matching a known non-NA WMI.
#[must_use]
pub fn decode_vin(raw: &str) -> Option<DecodedVin> {
    let trimmed = raw.trim();
    if trimmed.len() != 17 {
        return None;
    }
    let bytes: Vec<u8> = trimmed.bytes().map(|b| b.to_ascii_uppercase()).collect();
    if bytes.len() != 17 {
        return None;
    }

    // 1. Validate ISO 3779 alphabet (0-9, A-Z excluding I, O, Q).
    for &b in &bytes {
        if !b.is_ascii_alphanumeric() || matches!(b, b'I' | b'O' | b'Q') {
            return None;
        }
    }

    // 2. Reject scanner placeholders & repeated-digit mod-11 bypasses.
    if is_placeholder_vin(&bytes) {
        return None;
    }

    let wmi = String::from_utf8(bytes[0..3].to_vec()).ok()?;
    let make = lookup_wmi_make(&wmi).map(ToOwned::to_owned);
    let region = lookup_region(bytes[0]);
    let check_digit_valid = verify_check_digit(&bytes);
    let model_year = decode_model_year(bytes[6], bytes[9]);

    // North American WMIs (1, 2, 3, 4, 5, 7) must pass the weighted mod-11 check digit.
    // Non-NA WMIs (e.g. EU WVWZZZ...) pass if check digit is valid OR (known WMI + valid model year).
    let is_na = matches!(bytes[0], b'1' | b'2' | b'3' | b'4' | b'5' | b'7');
    if is_na && !check_digit_valid {
        return None;
    }
    if !is_na && !check_digit_valid && (make.is_none() || model_year.is_none()) {
        return None;
    }

    // Masked 11-char prefix: pos 1..=8 + '*' + pos 10..=11 (strips check digit & 6-digit serial).
    let mut prefix_bytes = Vec::with_capacity(11);
    prefix_bytes.extend_from_slice(&bytes[0..8]);
    prefix_bytes.push(b'*');
    prefix_bytes.extend_from_slice(&bytes[9..11]);
    let masked_prefix = String::from_utf8(prefix_bytes).ok()?;

    Some(DecodedVin {
        wmi,
        masked_prefix,
        make,
        model_year,
        region,
        check_digit_valid,
    })
}

/// Computes a post-quantum-safe keyed **HMAC-SHA256** hex fingerprint for exact
/// local vehicle matching without storing plaintext VINs.
#[must_use]
pub fn vin_fingerprint(key: &[u8], vin: &str) -> String {
    let canonical: Vec<u8> = vin.trim().bytes().map(|b| b.to_ascii_uppercase()).collect();
    let digest = hmac_sha256(key, &canonical);
    let mut hex = String::with_capacity(64);
    for b in digest {
        use core::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

/// Extracts the first valid non-placeholder VIN from a raw `.TC` (`LSX8` / `LSX9`) buffer.
///
/// Must be called **before** in-place sanitization scrubs VINs to zeros.
#[must_use]
pub fn extract_vin_from_tc(bytes: &[u8]) -> Option<(String, DecodedVin)> {
    if bytes.len() < 0x10 {
        return None;
    }
    if &bytes[0..4] != b"LSX8" && &bytes[0..4] != b"LSX9" {
        return None;
    }
    let str_offset =
        u32::from_le_bytes([bytes[0x0c], bytes[0x0d], bytes[0x0e], bytes[0x0f]]) as usize;
    if str_offset + BLOCK_HEADER_MIN_LEN > bytes.len() {
        return None;
    }
    let hdr_size = usize::from(u16::from_le_bytes([
        bytes[str_offset],
        bytes[str_offset + 1],
    ]));
    let blk_type = u16::from_le_bytes([bytes[str_offset + 2], bytes[str_offset + 3]]);
    let payload_len = u32::from_le_bytes([
        bytes[str_offset + 8],
        bytes[str_offset + 9],
        bytes[str_offset + 10],
        bytes[str_offset + 11],
    ]) as usize;
    let count = u32::from_le_bytes([
        bytes[str_offset + 12],
        bytes[str_offset + 13],
        bytes[str_offset + 14],
        bytes[str_offset + 15],
    ]) as usize;

    if blk_type != BLOCK_TYPE_STRING_TABLE || hdr_size < BLOCK_HEADER_MIN_LEN {
        return None;
    }
    let payload_start = str_offset.checked_add(hdr_size)?;
    let payload_end = if payload_len == 0 {
        bytes.len()
    } else {
        payload_start.checked_add(payload_len)?.min(bytes.len())
    };
    let max_records = if count == 0 { usize::MAX } else { count };

    let mut pos = payload_start;
    let mut seen = 0usize;
    while pos + 2 <= payload_end && seen < max_records {
        let rec_len = usize::from(u16::from_le_bytes([bytes[pos], bytes[pos + 1]]));
        if rec_len < 2 || pos + rec_len > payload_end {
            break;
        }
        let mut text_end = pos + rec_len;
        while text_end > pos + 2 && bytes[text_end - 1] == 0 {
            text_end -= 1;
        }
        if text_end - (pos + 2) == 17
            && let Ok(candidate) = core::str::from_utf8(&bytes[pos + 2..text_end])
            && let Some(decoded) = decode_vin(candidate)
        {
            return Some((candidate.to_ascii_uppercase(), decoded));
        }
        pos += rec_len;
        seen += 1;
    }
    None
}

/// Extracts the first valid non-placeholder VIN from an OBD-II `.CSV` recording.
///
/// Scans both preamble comment/metadata lines (`# VIN: ...`, `VIN,...`) and any
/// dedicated `VIN` column in the first data rows.
#[must_use]
pub fn extract_vin_from_csv(bytes: &[u8]) -> Option<(String, DecodedVin)> {
    let text = core::str::from_utf8(bytes).ok()?;
    let mut vin_col_idx: Option<usize> = None;

    for (line_idx, raw_line) in text.lines().take(60).enumerate() {
        let line = raw_line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() {
            continue;
        }

        // 1. Check preamble metadata lines containing "vin" (e.g. "# VIN: 1FA..." or "VIN,1FA...").
        let lower = line.to_ascii_lowercase();
        if lower.contains("vin") {
            for token in split_tokens(line) {
                if token.len() == 17
                    && let Some(decoded) = decode_vin(token)
                {
                    return Some((token.to_ascii_uppercase(), decoded));
                }
            }
        }

        // 2. Detect a dedicated VIN column header and inspect the first non-empty rows.
        if vin_col_idx.is_none() && !line.starts_with('#') && line.contains(',') {
            for (idx, col) in line.split(',').enumerate() {
                let norm = col.trim().trim_matches('"').to_ascii_lowercase();
                if norm == "vin" || norm == "vehicle identification number" {
                    vin_col_idx = Some(idx);
                    break;
                }
            }
            continue;
        }

        if let Some(col_idx) = vin_col_idx
            && line_idx > 0
            && let Some(cell) = line.split(',').nth(col_idx)
        {
            let cleaned = cell.trim().trim_matches('"');
            if let Some(decoded) = decode_vin(cleaned) {
                return Some((cleaned.to_ascii_uppercase(), decoded));
            }
        }
    }
    None
}

fn split_tokens(line: &str) -> impl Iterator<Item = &str> {
    line.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
}

fn is_placeholder_vin(bytes: &[u8]) -> bool {
    if bytes == b"00000000000000000"
        || bytes == b"12345678976543210"
        || bytes == b"12345678901234567"
    {
        return true;
    }
    // Reject low-entropy strings (including repeated-digit mod-11 bypasses like 111...1..999...9).
    let mut distinct = [0u8; 17];
    let mut count = 0usize;
    for &b in bytes {
        if !distinct[..count].contains(&b) {
            distinct[count] = b;
            count += 1;
        }
    }
    if count < 4 {
        return true;
    }
    // Require at least one letter and one digit.
    let has_alpha = bytes.iter().any(u8::is_ascii_alphabetic);
    let has_digit = bytes.iter().any(u8::is_ascii_digit);
    !(has_alpha && has_digit)
}

fn verify_check_digit(bytes: &[u8]) -> bool {
    let mut sum = 0u32;
    for (&b, &w) in bytes.iter().zip(VIN_WEIGHTS.iter()) {
        let Some(val) = transliterate(b) else {
            return false;
        };
        sum += val * w;
    }
    let expected = match sum % 11 {
        10 => b'X',
        n => u8::try_from(n).unwrap_or(0) + b'0',
    };
    bytes[8] == expected
}

const fn transliterate(b: u8) -> Option<u32> {
    match b {
        b'0'..=b'9' => Some((b - b'0') as u32),
        b'A' | b'J' => Some(1),
        b'B' | b'K' | b'S' => Some(2),
        b'C' | b'L' | b'T' => Some(3),
        b'D' | b'M' | b'U' => Some(4),
        b'E' | b'N' | b'V' => Some(5),
        b'F' | b'W' => Some(6),
        b'G' | b'P' | b'X' => Some(7),
        b'H' | b'Y' => Some(8),
        b'R' | b'Z' => Some(9),
        _ => None,
    }
}

const fn decode_model_year(pos7: u8, pos10: u8) -> Option<u16> {
    let offset: u16 = match pos10 {
        b'A' => 0,
        b'B' => 1,
        b'C' => 2,
        b'D' => 3,
        b'E' => 4,
        b'F' => 5,
        b'G' => 6,
        b'H' => 7,
        b'J' => 8,
        b'K' => 9,
        b'L' => 10,
        b'M' => 11,
        b'N' => 12,
        b'P' => 13,
        b'R' => 14,
        b'S' => 15,
        b'T' => 16,
        b'V' => 17,
        b'W' => 18,
        b'X' => 19,
        b'Y' => 20,
        b'1' => 21,
        b'2' => 22,
        b'3' => 23,
        b'4' => 24,
        b'5' => 25,
        b'6' => 26,
        b'7' => 27,
        b'8' => 28,
        b'9' => 29,
        _ => return None,
    };
    let base: u16 = if pos7.is_ascii_alphabetic() {
        2010
    } else {
        1980
    };
    Some(base + offset)
}

const fn lookup_region(pos1: u8) -> VinRegion {
    match pos1 {
        b'1' | b'4' | b'5' | b'7' => VinRegion::UnitedStates,
        b'2' => VinRegion::Canada,
        b'3' => VinRegion::Mexico,
        b'J' => VinRegion::Japan,
        b'K' => VinRegion::SouthKorea,
        b'L' => VinRegion::China,
        b'S' => VinRegion::UnitedKingdom,
        b'W' => VinRegion::Germany,
        b'V' => VinRegion::FranceOrSpain,
        b'Y' => VinRegion::SwedenOrFinland,
        b'Z' => VinRegion::Italy,
        b'6' => VinRegion::Australia,
        b'8' | b'9' => VinRegion::SouthAmerica,
        _ => VinRegion::International,
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "static ISO 3779 WMI-to-make lookup table for offline decoding"
)]
fn lookup_wmi_make(wmi: &str) -> Option<&'static str> {
    const WMI_TABLE: &[(&str, &str)] = &[
        ("19U", "Acura"),
        ("1C3", "Chrysler"),
        ("1C4", "Jeep"),
        ("1C6", "Ram"),
        ("1D4", "Dodge"),
        ("1D7", "Dodge"),
        ("1FA", "Ford"),
        ("1FB", "Ford"),
        ("1FC", "Ford"),
        ("1FD", "Ford"),
        ("1FM", "Ford"),
        ("1FT", "Ford"),
        ("1G1", "Chevrolet"),
        ("1G2", "Pontiac"),
        ("1G3", "Oldsmobile"),
        ("1G4", "Buick"),
        ("1G6", "Cadillac"),
        ("1GC", "Chevrolet"),
        ("1GN", "Chevrolet"),
        ("1GT", "GMC"),
        ("1GY", "Cadillac"),
        ("1HG", "Honda"),
        ("1J4", "Jeep"),
        ("1LN", "Lincoln"),
        ("1N4", "Nissan"),
        ("1N6", "Nissan"),
        ("1VW", "Volkswagen"),
        ("1YV", "Mazda"),
        ("2C3", "Chrysler"),
        ("2C4", "Chrysler"),
        ("2FA", "Ford"),
        ("2FM", "Ford"),
        ("2FT", "Ford"),
        ("2G1", "Chevrolet"),
        ("2G4", "Buick"),
        ("2HG", "Honda"),
        ("2HK", "Honda"),
        ("2T1", "Toyota"),
        ("2T2", "Lexus"),
        ("2T3", "Toyota"),
        ("3FA", "Ford"),
        ("3G1", "Chevrolet"),
        ("3GC", "Chevrolet"),
        ("3GT", "GMC"),
        ("3HG", "Honda"),
        ("3MZ", "Mazda"),
        ("3N1", "Nissan"),
        ("3TM", "Toyota"),
        ("3VW", "Volkswagen"),
        ("4F2", "Mazda"),
        ("4JG", "Mercedes-Benz"),
        ("4S3", "Subaru"),
        ("4S4", "Subaru"),
        ("4T1", "Toyota"),
        ("4T3", "Toyota"),
        ("5FN", "Honda"),
        ("5J6", "Honda"),
        ("5LM", "Lincoln"),
        ("5N1", "Nissan"),
        ("5NP", "Hyundai"),
        ("5TD", "Toyota"),
        ("5TF", "Toyota"),
        ("5UX", "BMW"),
        ("5XY", "Kia"),
        ("5YJ", "Tesla"),
        ("7FA", "Honda"),
        ("7FC", "Rivian"),
        ("7PD", "Rivian"),
        ("7SA", "Tesla"),
        ("JA3", "Mitsubishi"),
        ("JA4", "Mitsubishi"),
        ("JF1", "Subaru"),
        ("JF2", "Subaru"),
        ("JH4", "Acura"),
        ("JHM", "Honda"),
        ("JM1", "Mazda"),
        ("JM3", "Mazda"),
        ("JN1", "Nissan"),
        ("JN8", "Nissan"),
        ("JNK", "Infiniti"),
        ("JS2", "Suzuki"),
        ("JT2", "Toyota"),
        ("JT3", "Toyota"),
        ("JT4", "Toyota"),
        ("JTD", "Toyota"),
        ("JTE", "Toyota"),
        ("JTH", "Lexus"),
        ("JTJ", "Lexus"),
        ("JTM", "Toyota"),
        ("JTN", "Toyota"),
        ("KL1", "Chevrolet"),
        ("KM8", "Hyundai"),
        ("KMH", "Hyundai"),
        ("KMT", "Genesis"),
        ("KNA", "Kia"),
        ("KND", "Kia"),
        ("SAL", "Land Rover"),
        ("SAJ", "Jaguar"),
        ("SCC", "Lotus"),
        ("SHH", "Honda"),
        ("TRU", "Audi"),
        ("VF1", "Renault"),
        ("VF3", "Peugeot"),
        ("VSS", "SEAT"),
        ("W0L", "Opel"),
        ("W1K", "Mercedes-Benz"),
        ("W1N", "Mercedes-Benz"),
        ("WA1", "Audi"),
        ("WAU", "Audi"),
        ("WBA", "BMW"),
        ("WBS", "BMW"),
        ("WBY", "BMW"),
        ("WDB", "Mercedes-Benz"),
        ("WDC", "Mercedes-Benz"),
        ("WDD", "Mercedes-Benz"),
        ("WMW", "MINI"),
        ("WP0", "Porsche"),
        ("WP1", "Porsche"),
        ("WUA", "Audi"),
        ("WVG", "Volkswagen"),
        ("WVW", "Volkswagen"),
        ("YV1", "Volvo"),
        ("YV4", "Volvo"),
        ("ZAR", "Alfa Romeo"),
        ("ZFA", "Fiat"),
        ("ZFF", "Ferrari"),
    ];
    WMI_TABLE
        .iter()
        .find(|&&(code, _)| code == wmi)
        .map(|&(_, make)| make)
}

/// Pure-Rust RFC 2104 HMAC-SHA256 using `sha2::Sha256` (zero extra dependencies).
fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut k_block = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let hashed = Sha256::digest(key);
        k_block[..32].copy_from_slice(&hashed);
    } else {
        k_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5cu8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        ipad[i] ^= k_block[i];
        opad[i] ^= k_block[i];
    }

    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(msg);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    let out = outer.finalize();
    let mut result = [0u8; 32];
    result.copy_from_slice(&out);
    result
}
