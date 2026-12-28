//! Zero-regex, streaming parser for eDiag `DiagnoseLog` files.
//!
//! Extracts a user's own static Layer 1 unlock TX frames (`21 18 02` auth token and
//! `21 17 00` software load) by matching service prefix + outer XOR checksum with
//! generous payload size bounds (`16..=4096` bytes) so it works across EOBD2 and
//! OEM packs of varying lengths.

use std::fmt;
use std::io::{BufRead, Read};

use serde::{Deserialize, Serialize};

use crate::error::ObdError;
use crate::kingpro::frame::{FrameDirection, KingProFrame};

/// Default hard byte cap when streaming an uploaded `DiagnoseLog` (16 MiB).
pub const DEFAULT_MAX_LOG_BYTES: usize = 16 * 1024 * 1024;
/// Minimum accepted Layer 1 unlock payload length in bytes.
pub const MIN_UNLOCK_PAYLOAD_LEN: usize = 16;
/// Maximum accepted Layer 1 unlock payload length in bytes.
pub const MAX_UNLOCK_PAYLOAD_LEN: usize = 4096;

/// Validated Layer 1 unlock payloads (`SEQ | 21 18 02 ...` and `SEQ | 21 17 00 ...`).
///
/// Custom [`fmt::Debug`] implementation redacts raw bytes so secrets never leak into logs.
#[derive(Clone, PartialEq, Eq)]
pub struct UnlockBlobs {
    /// Full validated payload for `21 18 02` (starting with its `SEQ` byte).
    auth_token_payload: Vec<u8>,
    /// Full validated payload for `21 17 00` (starting with its `SEQ` byte).
    sw_load_payload: Vec<u8>,
}

impl UnlockBlobs {
    /// Constructs [`UnlockBlobs`] after validating service prefixes and payload bounds.
    ///
    /// # Errors
    /// Returns [`ObdError::InvalidLog`] if either payload fails prefix or length validation.
    pub fn new(auth_token_payload: Vec<u8>, sw_load_payload: Vec<u8>) -> Result<Self, ObdError> {
        validate_unlock_payload(&auth_token_payload, [0x21, 0x18, 0x02], "21 18 02")?;
        validate_unlock_payload(&sw_load_payload, [0x21, 0x17, 0x00], "21 17 00")?;
        Ok(Self {
            auth_token_payload,
            sw_load_payload,
        })
    }

    /// Reconstructs [`UnlockBlobs`] from a pair of lowercase/uppercase hex strings
    /// (such as decrypted secrets stored in `plugin_config_values`).
    ///
    /// # Errors
    /// Returns [`ObdError::InvalidLog`] if either hex string is malformed or fails validation.
    pub fn from_hex_pair(auth_hex: &str, sw_hex: &str) -> Result<Self, ObdError> {
        let auth = decode_hex_str(auth_hex)?;
        let sw = decode_hex_str(sw_hex)?;
        Self::new(auth, sw)
    }

    /// Encodes both payloads as lowercase hex strings for encrypted-at-rest storage.
    #[must_use]
    pub fn to_hex_pair(&self) -> (String, String) {
        (
            encode_hex(&self.auth_token_payload),
            encode_hex(&self.sw_load_payload),
        )
    }

    /// Returns the `21 18 02` auth token payload slice.
    #[must_use]
    pub fn auth_token_payload(&self) -> &[u8] {
        &self.auth_token_payload
    }

    /// Returns the `21 17 00` software load payload slice.
    #[must_use]
    pub fn sw_load_payload(&self) -> &[u8] {
        &self.sw_load_payload
    }

    /// Returns safe, non-secret summary metadata suitable for UI display and JSON responses.
    #[must_use]
    pub fn summary(&self, pack_name: Option<String>) -> UnlockBlobSummary {
        UnlockBlobSummary {
            auth_token_bytes: self.auth_token_payload.len(),
            sw_load_bytes: self.sw_load_payload.len(),
            pack_name,
        }
    }
}

impl fmt::Debug for UnlockBlobs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UnlockBlobs")
            .field("auth_token_bytes", &self.auth_token_payload.len())
            .field("sw_load_bytes", &self.sw_load_payload.len())
            .finish()
    }
}

/// Non-secret metadata describing extracted Layer 1 unlock blobs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnlockBlobSummary {
    /// Byte length of the validated `21 18 02` payload.
    pub auth_token_bytes: usize,
    /// Byte length of the validated `21 17 00` payload.
    pub sw_load_bytes: usize,
    /// Optional sanitized diagnostic pack label (for example `EOBD2V10.28`), if found in log headers.
    pub pack_name: Option<String>,
}

/// Result of extracting unlock blobs from a `DiagnoseLog`.
#[derive(Debug, Clone)]
pub struct ExtractedLogBlobs {
    /// Secret unlock payloads (keep server-side / encrypted at rest).
    pub blobs: UnlockBlobs,
    /// Safe summary metadata (safe to pass to UI / WASM plugins).
    pub summary: UnlockBlobSummary,
}

/// Extracts and checksum-verifies `21 18 02` and `21 17 00` TX frames from an in-memory log slice.
///
/// # Errors
/// Returns [`ObdError::InvalidLog`] if either frame is missing or fails checksum verification.
pub fn extract_unlock_blobs(input: &[u8]) -> Result<ExtractedLogBlobs, ObdError> {
    extract_unlock_blobs_from_reader(std::io::Cursor::new(input), DEFAULT_MAX_LOG_BYTES)
}

/// Incremental line-by-line `DiagnoseLog` scanner with early stop.
///
/// Shared by synchronous [`extract_unlock_blobs_from_reader`] and async HTTP multipart
/// upload handlers so multi-megabyte logs are never buffered in RAM.
#[derive(Debug, Default)]
pub struct DiagnoseLogScanner {
    auth_payload: Option<Vec<u8>>,
    sw_payload: Option<Vec<u8>>,
    pack_name: Option<String>,
    total_read: usize,
    max_bytes: usize,
}

impl DiagnoseLogScanner {
    /// Creates a new streaming scanner enforcing `max_bytes` total scanned bytes.
    #[must_use]
    pub const fn new(max_bytes: usize) -> Self {
        Self {
            auth_payload: None,
            sw_payload: None,
            pack_name: None,
            total_read: 0,
            max_bytes,
        }
    }

    /// Returns `true` once both `21 18 02` and `21 17 00` frames have been found and verified.
    #[must_use]
    pub const fn is_complete(&self) -> bool {
        self.auth_payload.is_some() && self.sw_payload.is_some()
    }

    /// Feeds one line of text into the scanner; returns `Ok(true)` when early stop is reached.
    ///
    /// # Errors
    /// Returns [`ObdError::InvalidLog`] if `max_bytes` is exceeded, or [`ObdError::ChecksumMismatch`]
    /// if a candidate `55 AA F0 F8` TX frame has a corrupted outer checksum.
    pub fn feed_line(&mut self, line: &str) -> Result<bool, ObdError> {
        if self.is_complete() {
            return Ok(true);
        }
        self.total_read = self.total_read.saturating_add(line.len());
        if self.total_read > self.max_bytes {
            return Err(ObdError::InvalidLog(format!(
                "DiagnoseLog exceeded maximum scan limit of {} bytes before unlock frames were found",
                self.max_bytes
            )));
        }

        if self.pack_name.is_none() {
            self.pack_name = detect_pack_name(line);
        }

        if let Some(frame) = scan_line_for_tx_frame(line)?
            && frame.payload.len() >= 4
        {
            let svc = [frame.payload[1], frame.payload[2], frame.payload[3]];
            if svc == [0x21, 0x18, 0x02]
                && self.auth_payload.is_none()
                && (MIN_UNLOCK_PAYLOAD_LEN..=MAX_UNLOCK_PAYLOAD_LEN).contains(&frame.payload.len())
            {
                self.auth_payload = Some(frame.payload);
            } else if svc == [0x21, 0x17, 0x00]
                && self.sw_payload.is_none()
                && (MIN_UNLOCK_PAYLOAD_LEN..=MAX_UNLOCK_PAYLOAD_LEN).contains(&frame.payload.len())
            {
                self.sw_payload = Some(frame.payload);
            }
        }

        Ok(self.is_complete())
    }

    /// Finalizes extraction and validates both unlock blobs.
    ///
    /// # Errors
    /// Returns [`ObdError::InvalidLog`] if either required frame was not found.
    pub fn finish(self) -> Result<ExtractedLogBlobs, ObdError> {
        let Some(auth) = self.auth_payload else {
            return Err(ObdError::InvalidLog(
                "missing valid 21 18 02 auth token TX frame in DiagnoseLog".to_owned(),
            ));
        };
        let Some(sw) = self.sw_payload else {
            return Err(ObdError::InvalidLog(
                "missing valid 21 17 00 software load TX frame in DiagnoseLog".to_owned(),
            ));
        };

        let blobs = UnlockBlobs::new(auth, sw)?;
        let summary = blobs.summary(self.pack_name);
        Ok(ExtractedLogBlobs { blobs, summary })
    }
}

/// Maximum bytes buffered for a single line in [`extract_unlock_blobs_from_reader`] (64 KiB).
const MAX_LINE_BYTES: usize = 64 * 1024;

/// Streams a `DiagnoseLog` line-by-line with a hard byte cap and stops immediately once
/// both `21 18 02` and `21 17 00` TX frames have been extracted and verified.
///
/// Wraps `reader` with [`Read::take`] and caps per-line buffering at 64 KiB so newline-less
/// or oversized binary files never allocate unbounded heap memory.
///
/// # Errors
/// Returns [`ObdError::InvalidLog`] if the stream exceeds `max_bytes`, contains a corrupted
/// candidate frame, or finishes without both required frames.
pub fn extract_unlock_blobs_from_reader<R: BufRead>(
    reader: R,
    max_bytes: usize,
) -> Result<ExtractedLogBlobs, ObdError> {
    let mut scanner = DiagnoseLogScanner::new(max_bytes);
    let mut limited = reader.take(max_bytes.saturating_add(1) as u64);
    let mut line_buf: Vec<u8> = Vec::with_capacity(2048);

    loop {
        line_buf.clear();
        let mut line_reader = (&mut limited).take(MAX_LINE_BYTES as u64);
        let n = line_reader.read_until(b'\n', &mut line_buf)?;
        if n == 0 {
            break;
        }
        let line = String::from_utf8_lossy(&line_buf);
        if scanner.feed_line(&line)? {
            break;
        }
    }

    scanner.finish()
}

fn validate_unlock_payload(
    payload: &[u8],
    expected_svc: [u8; 3],
    label: &str,
) -> Result<(), ObdError> {
    if !(MIN_UNLOCK_PAYLOAD_LEN..=MAX_UNLOCK_PAYLOAD_LEN).contains(&payload.len()) {
        return Err(ObdError::InvalidLog(format!(
            "{label} payload length {} is outside allowed bounds ({MIN_UNLOCK_PAYLOAD_LEN}..={MAX_UNLOCK_PAYLOAD_LEN})",
            payload.len()
        )));
    }
    if payload.len() < 4 || payload[1..4] != expected_svc {
        return Err(ObdError::InvalidLog(format!(
            "{label} payload does not start with expected service prefix"
        )));
    }
    Ok(())
}

/// Scans a single log line for a `55 AA F0 F8 ... CS` TX frame (spaced or compact hex).
fn scan_line_for_tx_frame(line: &str) -> Result<Option<KingProFrame>, ObdError> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i + 7 < bytes.len() {
        // Quick ASCII check for '5' followed by '5' before parsing hex.
        if bytes[i] == b'5' && bytes[i + 1] == b'5' {
            let mut extracted = collect_hex_bytes_from(&bytes[i..]);
            if extracted.len() >= 7
                && extracted[0] == 0x55
                && extracted[1] == 0xAA
                && extracted[2] == 0xF0
                && extracted[3] == 0xF8
            {
                let frame = KingProFrame::decode_next(&mut extracted)?;
                if let Some(f) = frame
                    && f.direction == FrameDirection::HostToDongle
                {
                    return Ok(Some(f));
                }
            }
        }
        i += 1;
    }
    Ok(None)
}

/// Collects contiguous hex byte pairs (allowing ASCII spaces, tabs, or colons between bytes).
fn collect_hex_bytes_from(slice: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < slice.len() {
        let b = slice[i];
        if b == b' ' || b == b'\t' || b == b':' || b == b'-' {
            i += 1;
            continue;
        }
        if i + 1 >= slice.len() {
            break;
        }
        let Some(hi) = hex_nibble(b) else {
            break;
        };
        let Some(lo) = hex_nibble(slice[i + 1]) else {
            break;
        };
        out.push((hi << 4) | lo);
        i += 2;
        if out.len() > MAX_UNLOCK_PAYLOAD_LEN + 16 {
            break;
        }
    }
    out
}

fn detect_pack_name(line: &str) -> Option<String> {
    for token in line.split(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '_') {
        if token.len() >= 6
            && token.len() <= 32
            && (token.starts_with("EOBD2") || token.starts_with("USAFORD"))
        {
            return Some(token.to_owned());
        }
    }
    None
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_hex_str(raw: &str) -> Result<Vec<u8>, ObdError> {
    let clean: Vec<u8> = raw
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b':')
        .collect();
    if !clean.len().is_multiple_of(2) {
        return Err(ObdError::InvalidLog("odd-length hex string".to_owned()));
    }
    let mut out = Vec::with_capacity(clean.len() / 2);
    for pair in clean.as_chunks::<2>().0 {
        let (Some(hi), Some(lo)) = (hex_nibble(pair[0]), hex_nibble(pair[1])) else {
            return Err(ObdError::InvalidLog(
                "non-hex character in unlock blob".to_owned(),
            ));
        };
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(char::from(HEX[usize::from(b >> 4)]));
        out.push(char::from(HEX[usize::from(b & 0x0F)]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{extract_unlock_blobs, extract_unlock_blobs_from_reader};
    use crate::error::ObdError;
    use crate::kingpro::frame::KingProFrame;

    fn spaced_hex(bytes: &[u8]) -> String {
        bytes
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn synthetic_payload(seq: u8, svc: [u8; 3], total_len: usize) -> Vec<u8> {
        let mut p = Vec::with_capacity(total_len);
        p.push(seq);
        p.extend_from_slice(&svc);
        while p.len() < total_len {
            #[allow(clippy::cast_possible_truncation)]
            p.push((p.len() as u8).wrapping_mul(7));
        }
        p
    }

    #[test]
    fn extracts_variable_length_unlock_blobs_from_synthetic_log() {
        // Intentionally use non-EOBD2V10.28 lengths (64B and 48B) to verify no hardcoded sizes.
        let auth_wire = KingProFrame::tx(synthetic_payload(0x00, [0x21, 0x18, 0x02], 64))
            .encode()
            .unwrap_or_default();
        let sw_wire = KingProFrame::tx(synthetic_payload(0x01, [0x21, 0x17, 0x00], 48))
            .encode()
            .unwrap_or_default();

        let log = format!(
            "2026-01-01 12:00:00 Pack=EOBD2V10.28\n\
             TX: {}\n\
             RX: 55 AA F8 F0 00 09 00 61 18 02 00 01 02 03 04 05 00\n\
             TX: {}\n\
             TRAILING UNREAD NOISE\n",
            spaced_hex(&auth_wire),
            spaced_hex(&sw_wire),
        );

        let extracted = extract_unlock_blobs(log.as_bytes()).ok();
        assert!(extracted.is_some());
        if let Some(ext) = extracted {
            assert_eq!(ext.summary.auth_token_bytes, 64);
            assert_eq!(ext.summary.sw_load_bytes, 48);
            assert_eq!(ext.summary.pack_name.as_deref(), Some("EOBD2V10.28"));
            let dbg = format!("{:?}", ext.blobs);
            assert!(dbg.contains("auth_token_bytes: 64"));
            assert!(!dbg.contains("211802"));
        }
    }

    #[test]
    fn rejects_corrupted_checksum_and_missing_blobs() {
        let mut auth_wire = KingProFrame::tx(synthetic_payload(0x00, [0x21, 0x18, 0x02], 32))
            .encode()
            .unwrap_or_default();
        if let Some(cs) = auth_wire.last_mut() {
            *cs ^= 0xFF;
        }
        let bad_log = format!("TX: {}\n", spaced_hex(&auth_wire));
        let err = extract_unlock_blobs(bad_log.as_bytes());
        assert!(matches!(err, Err(ObdError::ChecksumMismatch { .. })));

        let missing = extract_unlock_blobs(b"hello world\nno frames here\n");
        assert!(matches!(missing, Err(ObdError::InvalidLog(_))));
    }

    #[test]
    fn early_stops_before_reading_excess_trailing_bytes() {
        let auth_wire = KingProFrame::tx(synthetic_payload(0x00, [0x21, 0x18, 0x02], 32))
            .encode()
            .unwrap_or_default();
        let sw_wire = KingProFrame::tx(synthetic_payload(0x01, [0x21, 0x17, 0x00], 32))
            .encode()
            .unwrap_or_default();
        let mut log = format!(
            "TX: {}\nTX: {}\n",
            spaced_hex(&auth_wire),
            spaced_hex(&sw_wire)
        );
        // Append 4096 bytes of trailing log data, while passing a max_bytes cap of 512 bytes.
        log.push_str(&"X".repeat(4096));
        let res = extract_unlock_blobs_from_reader(std::io::Cursor::new(log.as_bytes()), 512);
        assert!(res.is_ok());
    }
}
