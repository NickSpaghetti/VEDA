//! In-place `.TC` `LSX8` and `LSX9` sanitizer and verification audit.
//!
//! Raw `.TC` scanner recordings can contain personally identifying metadata
//! such as a fixed-width hardware adapter serial at header offset `0x24`,
//! 17-character Vehicle Identification Numbers, and recording timestamps in
//! the string table.
//!
//! This module scrubs identifying fields **in place** without changing file
//! length or shifting any binary block offsets:
//!
//! - Header bytes `0x24..0x34` holding the hardware dongle serial are
//!   overwritten with ASCII `'0'` bytes over every non-NUL byte.
//! - Real 17-character VINs in the string table are overwritten with
//!   `00000000000000000` to preserve the exact 17-byte length.
//! - When [`SanitizeOptions::scrub_timestamps`] is enabled, 14-digit
//!   `YYYYMMDDHHMMSS` compact timestamps and 24-character ctime timestamps are
//!   overwritten in place with fixed-width Unix epoch placeholders.
//!
//! Use [`check_tc_sanitized`] for `--check` verification mode before
//! committing fixtures or sharing recordings.

use crate::tc::TcParseError;

const FILE_HEADER_MIN_LEN: usize = 0x34;
const DONGLE_SERIAL_OFFSET: usize = 0x24;
const DONGLE_SERIAL_LEN: usize = 16;
use crate::tc::{BLOCK_HEADER_MIN_LEN, BLOCK_TYPE_STRING_TABLE};

const SCRUBBED_VIN: &[u8; 17] = b"00000000000000000";
const DUMMY_SCANNER_VIN: &[u8; 17] = b"12345678976543210";
const EPOCH_COMPACT_TS: &[u8; 14] = b"19700101000000";
const EPOCH_CTIME_TS: &[u8; 24] = b"Thu Jan  1 00:00:00 1970";

/// Configuration controlling which identifying fields are scrubbed or audited.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SanitizeOptions {
    /// When `true`, also scrub or flag recording timestamps in the string table.
    pub scrub_timestamps: bool,
}

impl SanitizeOptions {
    /// Creates default sanitization options scrubbing serials and VINs only.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            scrub_timestamps: false,
        }
    }

    /// Creates strict options that also scrub or flag recording timestamps.
    #[must_use]
    pub const fn strict() -> Self {
        Self {
            scrub_timestamps: true,
        }
    }
}

/// Summary of unsanitized identifying fields detected or scrubbed in a `.TC` file.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SanitizeAudit {
    /// Whether an unsanitized hardware dongle serial was present at `0x24..0x34`.
    pub dongle_serial_present: bool,
    /// Count of unsanitized 17-character VIN entries found in the string table.
    pub unsanitized_vins: usize,
    /// Count of unsanitized timestamp entries found when `scrub_timestamps` is enabled.
    pub unsanitized_timestamps: usize,
}

impl SanitizeAudit {
    /// Returns `true` when no unsanitized identifying fields were found.
    #[must_use]
    pub const fn is_clean(&self) -> bool {
        !self.dongle_serial_present
            && self.unsanitized_vins == 0
            && self.unsanitized_timestamps == 0
    }
}

/// Audits a `.TC` buffer and reports any unsanitized serials, VINs, or timestamps.
///
/// # Errors
///
/// Returns [`TcParseError`] if `bytes` has an invalid `.TC` header or a
/// malformed string-table block.
pub fn check_tc_sanitized(
    bytes: &[u8],
    options: SanitizeOptions,
) -> Result<SanitizeAudit, TcParseError> {
    validate_tc_header(bytes)?;
    let mut audit = SanitizeAudit::default();

    let serial_slice = &bytes[DONGLE_SERIAL_OFFSET..DONGLE_SERIAL_OFFSET + DONGLE_SERIAL_LEN];
    if has_unsanitized_serial(serial_slice) {
        audit.dongle_serial_present = true;
    }

    let str_offset = read_u32_le(bytes, 0x0c, "string table offset")? as usize;
    let (payload_start, payload_end, count) = parse_string_table_bounds(bytes, str_offset)?;

    let mut pos = payload_start;
    let mut seen = 0usize;
    while pos < payload_end && seen < count {
        if pos + 2 > payload_end {
            return Err(TcParseError::InvalidStringRecord {
                index: seen + 1,
                offset: pos,
            });
        }
        let rec_len = usize::from(read_u16_le(bytes, pos, "string record length")?);
        if rec_len < 2 || pos + rec_len > payload_end {
            return Err(TcParseError::InvalidStringRecord {
                index: seen + 1,
                offset: pos,
            });
        }
        let text = trim_trailing_nuls(&bytes[pos + 2..pos + rec_len]);
        if is_unsanitized_vin(text) {
            audit.unsanitized_vins += 1;
        } else if options.scrub_timestamps
            && (is_unsanitized_compact_timestamp(text) || is_unsanitized_ctime_timestamp(text))
        {
            audit.unsanitized_timestamps += 1;
        }
        pos += rec_len;
        seen += 1;
    }

    if seen < count {
        return Err(TcParseError::Truncated {
            context: "string table entries",
        });
    }

    Ok(audit)
}

/// Scrubs identifying fields in a `.TC` buffer in place without shifting offsets.
///
/// Returns a [`SanitizeAudit`] describing every field that was scrubbed.
///
/// # Errors
///
/// Returns [`TcParseError`] if `bytes` has an invalid `.TC` header or a
/// malformed string-table block.
pub fn sanitize_tc_in_place(
    bytes: &mut [u8],
    options: SanitizeOptions,
) -> Result<SanitizeAudit, TcParseError> {
    validate_tc_header(bytes)?;
    let mut audit = SanitizeAudit::default();

    let serial_slice = &mut bytes[DONGLE_SERIAL_OFFSET..DONGLE_SERIAL_OFFSET + DONGLE_SERIAL_LEN];
    if has_unsanitized_serial(serial_slice) {
        audit.dongle_serial_present = true;
        for byte in serial_slice.iter_mut() {
            if *byte != 0 {
                *byte = b'0';
            }
        }
    }

    let str_offset = read_u32_le(bytes, 0x0c, "string table offset")? as usize;
    let (payload_start, payload_end, count) = parse_string_table_bounds(bytes, str_offset)?;

    let mut pos = payload_start;
    let mut seen = 0usize;
    while pos < payload_end && seen < count {
        if pos + 2 > payload_end {
            return Err(TcParseError::InvalidStringRecord {
                index: seen + 1,
                offset: pos,
            });
        }
        let rec_len = usize::from(read_u16_le(bytes, pos, "string record length")?);
        if rec_len < 2 || pos + rec_len > payload_end {
            return Err(TcParseError::InvalidStringRecord {
                index: seen + 1,
                offset: pos,
            });
        }
        let text_len = trim_trailing_nuls(&bytes[pos + 2..pos + rec_len]).len();
        let text_mut = &mut bytes[pos + 2..pos + 2 + text_len];
        if is_unsanitized_vin(text_mut) {
            text_mut.copy_from_slice(SCRUBBED_VIN);
            audit.unsanitized_vins += 1;
        } else if options.scrub_timestamps && is_unsanitized_compact_timestamp(text_mut) {
            text_mut.copy_from_slice(EPOCH_COMPACT_TS);
            audit.unsanitized_timestamps += 1;
        } else if options.scrub_timestamps && is_unsanitized_ctime_timestamp(text_mut) {
            text_mut.copy_from_slice(EPOCH_CTIME_TS);
            audit.unsanitized_timestamps += 1;
        }
        pos += rec_len;
        seen += 1;
    }

    if seen < count {
        return Err(TcParseError::Truncated {
            context: "string table entries",
        });
    }

    Ok(audit)
}

/// Returns a sanitized copy of `bytes` with identical length and block offsets.
///
/// # Errors
///
/// Returns [`TcParseError`] if `bytes` has an invalid `.TC` header or a
/// malformed string-table block.
pub fn sanitize_tc(bytes: &[u8], options: SanitizeOptions) -> Result<Vec<u8>, TcParseError> {
    let mut copy = bytes.to_vec();
    let _audit = sanitize_tc_in_place(&mut copy, options)?;
    Ok(copy)
}

fn validate_tc_header(bytes: &[u8]) -> Result<(), TcParseError> {
    if bytes.len() < FILE_HEADER_MIN_LEN {
        return Err(TcParseError::Truncated {
            context: "file header",
        });
    }
    let magic: [u8; 4] = [bytes[0], bytes[1], bytes[2], bytes[3]];
    if &magic != b"LSX8" && &magic != b"LSX9" {
        return Err(TcParseError::InvalidMagic { found: magic });
    }
    Ok(())
}

fn parse_string_table_bounds(
    bytes: &[u8],
    offset: usize,
) -> Result<(usize, usize, usize), TcParseError> {
    if offset >= bytes.len() {
        return Err(TcParseError::InvalidOffset {
            context: "string table",
            offset,
        });
    }
    let hdr_end = offset
        .checked_add(BLOCK_HEADER_MIN_LEN)
        .ok_or(TcParseError::InvalidOffset {
            context: "string table",
            offset,
        })?;
    if hdr_end > bytes.len() {
        return Err(TcParseError::Truncated {
            context: "string table",
        });
    }
    let header_size = usize::from(read_u16_le(bytes, offset, "string table")?);
    let block_type = read_u16_le(bytes, offset + 2, "string table")?;
    let payload_len = read_u32_le(bytes, offset + 8, "string table")? as usize;
    let count = read_u32_le(bytes, offset + 12, "string table")? as usize;

    if block_type != BLOCK_TYPE_STRING_TABLE {
        return Err(TcParseError::InvalidBlockType {
            expected: BLOCK_TYPE_STRING_TABLE,
            found: block_type,
            offset,
        });
    }
    if header_size < BLOCK_HEADER_MIN_LEN {
        return Err(TcParseError::InvalidBlockHeader { offset });
    }
    let payload_start = offset
        .checked_add(header_size)
        .ok_or(TcParseError::InvalidBlockHeader { offset })?;
    let payload_end = payload_start
        .checked_add(payload_len)
        .ok_or(TcParseError::Truncated {
            context: "string table",
        })?;
    if payload_end > bytes.len() {
        return Err(TcParseError::Truncated {
            context: "string table",
        });
    }
    Ok((payload_start, payload_end, count))
}

fn has_unsanitized_serial(serial_field: &[u8]) -> bool {
    let trimmed = trim_trailing_nuls(serial_field);
    !trimmed.is_empty() && !trimmed.iter().all(|&b| b == b'0')
}

/// Detects an unsanitized ISO 3779 17-character VIN.
///
/// Requires alphanumeric characters excluding `I`, `O`, and `Q`, with at least
/// one letter and one digit, while ignoring already scrubbed placeholders.
fn is_unsanitized_vin(text: &[u8]) -> bool {
    if text.len() != 17 || text == SCRUBBED_VIN || text == DUMMY_SCANNER_VIN {
        return false;
    }
    let mut has_letter = false;
    let mut has_digit = false;
    for &b in text {
        if b.is_ascii_digit() {
            has_digit = true;
        } else if b.is_ascii_alphabetic() {
            let upper = b.to_ascii_uppercase();
            if matches!(upper, b'I' | b'O' | b'Q') {
                return false;
            }
            has_letter = true;
        } else {
            return false;
        }
    }
    has_letter && has_digit
}

/// Detects an unsanitized 14-digit `YYYYMMDDHHMMSS` compact timestamp.
fn is_unsanitized_compact_timestamp(text: &[u8]) -> bool {
    if text.len() != 14 || text == EPOCH_COMPACT_TS || !text.iter().all(u8::is_ascii_digit) {
        return false;
    }
    matches!(&text[0..2], b"19" | b"20")
}

/// Detects an unsanitized 24-character ASCII ctime timestamp.
///
/// Matches `Www Mmm dd hh:mm:ss yyyy` values other than the Unix epoch placeholder.
fn is_unsanitized_ctime_timestamp(text: &[u8]) -> bool {
    if text.len() != 24 || text == EPOCH_CTIME_TS {
        return false;
    }
    text[3] == b' '
        && text[7] == b' '
        && text[10] == b' '
        && text[13] == b':'
        && text[16] == b':'
        && text[19] == b' '
        && text[20..24].iter().all(u8::is_ascii_digit)
}

fn trim_trailing_nuls(mut raw: &[u8]) -> &[u8] {
    while let Some((&0, rest)) = raw.split_last() {
        raw = rest;
    }
    raw
}

fn read_u16_le(bytes: &[u8], offset: usize, context: &'static str) -> Result<u16, TcParseError> {
    let slice = bytes
        .get(offset..offset + 2)
        .ok_or(TcParseError::Truncated { context })?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], offset: usize, context: &'static str) -> Result<u32, TcParseError> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or(TcParseError::Truncated { context })?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}
