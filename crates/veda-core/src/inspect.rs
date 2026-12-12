//! Binary structure inspector, live validator, and structured `.TC` builder.
//!
//! This module powers VEDA's interactive binary inspector and playground for
//! `ThinkCar` / Launch `.TC` (`LSX8` and `LSX9`) recordings and ASAM MDF4
//! (`.mf4`) files. It emits semantic [`ByteSpan`] trees with exact byte
//! offsets, actionable [`BinaryDiagnostic`] findings with optional byte-patch
//! [`QuickFix`]es, in-place sanitizer diffs, and a deterministic `.TC` draft
//! encoder ([`build_tc_draft`]).
//!
//! All parsing and encoding uses explicit byte slices with zero `unsafe` code
//! and zero regular expressions.

use serde::{Deserialize, Serialize};

use crate::channel::Channel;
use crate::channel::ChannelId;
use crate::export_mdf4::{Mdf4ExportError, export_mdf4};
use crate::session::{Session, SessionMetadata, SourceFormat, VehicleProtocol};
use crate::tc::{TcParseError, parse_tc};
use crate::tc_sanitize::{SanitizeOptions, sanitize_tc_in_place};
use crate::unit::Unit;

const TC_HEADER_LEN: usize = 0x34;
const TC_SERIAL_OFFSET: usize = 0x24;
const TC_SERIAL_LEN: usize = 16;
const TC_BLOCK_HEADER_LEN: usize = 16;
const TC_BLOCK_GROUP: u16 = 1;
const TC_BLOCK_STRING_TABLE: u16 = 2;
const TC_BLOCK_FRAMES: u16 = 4;
const TC_BLOCK_PID_DEFS: u16 = 5;
const MDF4_ID_LEN: usize = 64;
const MDF4_BLOCK_HEADER_LEN: usize = 24;
const MAX_TREE_STRINGS: usize = 32;
const MAX_TREE_MDF_BLOCKS: usize = 64;

/// Detected binary container format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BinaryFormat {
    /// `ThinkCar` / Launch `.TC` `LSX8`.
    TcLsx8,
    /// `ThinkCar` / Launch `.TC` `LSX9`.
    TcLsx9,
    /// ASAM MDF4 (`.mf4`).
    Mdf4,
    /// Unrecognized binary format.
    Unknown,
}

impl BinaryFormat {
    /// Human-readable label for display in the inspector header.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::TcLsx8 => "ThinkCar / Launch .TC (LSX8)",
            Self::TcLsx9 => "ThinkCar / Launch .TC (LSX9)",
            Self::Mdf4 => "ASAM MDF4 (.mf4)",
            Self::Unknown => "Unknown Binary",
        }
    }
}

/// Semantic category for a highlighted [`ByteSpan`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpanKind {
    /// File or block header.
    Header,
    /// Personally identifying field scrubbed by `veda sanitize`.
    Pii,
    /// String-table block or record.
    StringTable,
    /// Group container block.
    Group,
    /// Channel / PID definition table.
    ChannelTable,
    /// Frame-data payload.
    FrameData,
    /// ASAM MDF4 block.
    MdfBlock,
    /// Individual scalar field.
    Field,
    /// Malformed or out-of-bounds byte span.
    Error,
}

/// A semantic byte range (`start..end`) in the inspected binary file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ByteSpan {
    /// Stable identifier for linking sidebar regions, tree rows, and hex views.
    pub id: String,
    /// Inclusive start byte offset.
    pub start: usize,
    /// Exclusive end byte offset.
    pub end: usize,
    /// Semantic kind for styling.
    pub kind: SpanKind,
    /// Plain-language field or block label.
    pub label: String,
    /// Short decoded summary of the bytes in this span.
    pub value: String,
    /// Nested child spans inside this block.
    pub children: Vec<Self>,
}

/// Severity level for a [`BinaryDiagnostic`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity {
    /// Structural error that prevents valid parsing.
    Error,
    /// Recoverable issue or unsanitized PII warning.
    Warning,
    /// Informational note.
    Info,
}

/// Deterministic byte-patch fix offered by the Live Validator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickFix {
    /// Short action label shown on the Quick-Fix button.
    pub label: String,
    /// Byte offset where the replacement bytes should be written.
    pub offset: usize,
    /// Space-separated uppercase hex bytes to write at `offset`.
    pub hex_bytes: String,
}

/// A byte-anchored validation finding emitted by [`inspect_binary`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BinaryDiagnostic {
    /// Finding severity.
    pub severity: DiagnosticSeverity,
    /// Short stable diagnostic code (e.g. `TC_INVALID_MAGIC`).
    pub code: String,
    /// Byte offset where the issue begins.
    pub offset: usize,
    /// Number of bytes associated with the issue.
    pub length: usize,
    /// Plain-language explanation of the issue.
    pub message: String,
    /// Optional one-click byte patch to fix the issue in place.
    pub quick_fix: Option<QuickFix>,
}

/// Validation status for a [`RegionSummary`] in the Binary Inspector.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegionStatus {
    /// Region parsed cleanly with no warnings or errors.
    #[default]
    Ok,
    /// Region contains warnings (such as PII or non-fatal anomalies).
    Warn,
    /// Region contains structural or parse errors.
    Error,
}

/// Quick-jump region entry for the Inspector left sidebar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegionSummary {
    /// Identifier matching a [`ByteSpan::id`].
    pub id: String,
    /// Human-readable region label.
    pub label: String,
    /// Inclusive start byte offset.
    pub start: usize,
    /// Exclusive end byte offset.
    pub end: usize,
    /// Status indicator (`ok`, `warn`, or `error`).
    pub status: RegionStatus,
}

/// One byte-range difference produced by running the in-place `.TC` sanitizer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SanitizerDiffEntry {
    /// Inclusive start byte offset of the scrubbed field.
    pub offset: usize,
    /// Length in bytes of the scrubbed field.
    pub length: usize,
    /// Plain-language label of the PII slot.
    pub label: String,
    /// ASCII preview before sanitization.
    pub before_ascii: String,
    /// ASCII preview after sanitization.
    pub after_ascii: String,
    /// Space-separated hex bytes before sanitization.
    pub before_hex: String,
    /// Space-separated hex bytes after sanitization.
    pub after_hex: String,
}

/// Complete binary inspection and live validation output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InspectionReport {
    /// Detected container format.
    pub format: BinaryFormat,
    /// Display label for the detected format.
    pub format_label: String,
    /// Total file size in bytes.
    pub byte_len: usize,
    /// `true` when zero `Error` diagnostics were emitted.
    pub valid: bool,
    /// Top-level semantic byte spans (with nested children).
    pub spans: Vec<ByteSpan>,
    /// Quick-jump region summaries for the sidebar.
    pub regions: Vec<RegionSummary>,
    /// Ordered list of byte-anchored validation diagnostics.
    pub diagnostics: Vec<BinaryDiagnostic>,
    /// Byte-level diff showing what `veda sanitize` scrubs in place.
    pub sanitizer_diff: Vec<SanitizerDiffEntry>,
}

/// One channel column in a [`TcDraftSpec`] for the Structured Builder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftChannel {
    /// Channel display name (stored in the `.TC` string table).
    pub name: String,
    /// Physical unit label (e.g. `"%"`, `"kPa"`, `"rpm"`).
    pub unit: String,
    /// Per-frame string values (numeric strings or categorical text).
    pub values: Vec<String>,
}

/// Structured, editable specification for building or forking a `.TC` binary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TcDraftSpec {
    /// 4-byte `.TC` magic (`"LSX9"` or `"LSX8"`).
    pub magic: String,
    /// Up to 16-byte hardware adapter serial stored at `0x24..0x34`.
    pub dongle_serial: String,
    /// Optional 17-character VIN stored in the string table.
    pub vin: String,
    /// Channels and per-frame values.
    pub channels: Vec<DraftChannel>,
}

impl TcDraftSpec {
    /// Returns a clean, valid starter `LSX9` draft for the `/inspector` playground.
    #[must_use]
    pub fn starter_valid() -> Self {
        Self {
            magic: "LSX9".to_owned(),
            dongle_serial: "0000000000000000".to_owned(),
            vin: "00000000000000000".to_owned(),
            channels: vec![
                DraftChannel {
                    name: "Engine RPM".to_owned(),
                    unit: "rpm".to_owned(),
                    values: vec!["0".into(), "720".into(), "680".into(), "2450".into()],
                },
                DraftChannel {
                    name: "Intake MAP".to_owned(),
                    unit: "kPa".to_owned(),
                    values: vec!["96.0".into(), "32.4".into(), "31.2".into(), "64.8".into()],
                },
                DraftChannel {
                    name: "Short Term Fuel Trim".to_owned(),
                    unit: "%".to_owned(),
                    values: vec!["0.0".into(), "8.4".into(), "8.8".into(), "1.2".into()],
                },
                DraftChannel {
                    name: "Long Term Fuel Trim".to_owned(),
                    unit: "%".to_owned(),
                    values: vec!["5.4".into(), "5.4".into(), "5.4".into(), "1.6".into()],
                },
            ],
        }
    }

    /// Returns a demo draft with an unsanitized serial and VIN to showcase PII detection and quick-fixes.
    #[must_use]
    pub fn starter_pii_demo() -> Self {
        let mut draft = Self::starter_valid();
        "9891400123456789".clone_into(&mut draft.dongle_serial);
        "1FA6P8CF1H5300123".clone_into(&mut draft.vin);
        draft
    }
}

/// Inspects any binary buffer (`.TC` or `.MF4`) and emits byte spans,
/// live validation diagnostics with quick-fixes, and sanitizer diffs.
#[must_use]
pub fn inspect_binary(bytes: &[u8]) -> InspectionReport {
    let format = detect_format(bytes);
    match format {
        BinaryFormat::TcLsx8 | BinaryFormat::TcLsx9 => inspect_tc(bytes, format),
        BinaryFormat::Mdf4 => inspect_mdf4(bytes),
        BinaryFormat::Unknown => inspect_unknown(bytes),
    }
}

/// Encodes a [`TcDraftSpec`] into a valid binary `.TC` buffer.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "sequential .TC binary layout computes offsets and writes header, string table, group, PID table, and frames in one pass"
)]
pub fn build_tc_draft(spec: &TcDraftSpec) -> Vec<u8> {
    // 1. Build 1-based string table (deduplicated).
    let mut strings: Vec<String> = Vec::new();
    let mut intern = |s: &str| -> u32 {
        if let Some(pos) = strings.iter().position(|x| x == s) {
            return u32::try_from(pos + 1).unwrap_or(u32::MAX);
        }
        strings.push(s.to_owned());
        u32::try_from(strings.len()).unwrap_or(u32::MAX)
    };

    if !spec.vin.trim().is_empty() {
        let _ = intern(spec.vin.trim());
    }

    let channel_count = spec.channels.len().max(1);
    let mut name_indices = Vec::with_capacity(channel_count);
    let mut unit_indices = Vec::with_capacity(channel_count);
    for ch in &spec.channels {
        name_indices.push(intern(&ch.name));
        unit_indices.push(intern(&ch.unit));
    }
    if spec.channels.is_empty() {
        name_indices.push(intern("Channel 1"));
        unit_indices.push(intern(""));
    }

    let frame_count = spec
        .channels
        .iter()
        .map(|c| c.values.len())
        .max()
        .unwrap_or(1)
        .max(1);
    let mut frame_rows: Vec<Vec<u32>> = Vec::with_capacity(frame_count);
    for row_idx in 0..frame_count {
        let mut row = Vec::with_capacity(channel_count);
        for ch_idx in 0..channel_count {
            let val = spec
                .channels
                .get(ch_idx)
                .and_then(|c| c.values.get(row_idx))
                .map_or("", String::as_str);
            if val.is_empty() {
                row.push(0);
            } else {
                row.push(intern(val));
            }
        }
        frame_rows.push(row);
    }

    // 2. Serialize string table payload.
    let mut str_payload = Vec::new();
    for s in &strings {
        let raw = s.as_bytes();
        let rec_len = 2 + raw.len() + 1;
        let rec_u16 = u16::try_from(rec_len).unwrap_or(u16::MAX);
        str_payload.extend_from_slice(&rec_u16.to_le_bytes());
        str_payload.extend_from_slice(raw);
        str_payload.push(0);
    }

    // 3. Serialize PID-definition payload (row 0 = names, row 1 = units).
    let row_bytes = channel_count * 4;
    let mut pid_payload = Vec::with_capacity(row_bytes * 2);
    for idx in &name_indices {
        pid_payload.extend_from_slice(&idx.to_le_bytes());
    }
    for idx in &unit_indices {
        pid_payload.extend_from_slice(&idx.to_le_bytes());
    }

    // 4. Serialize frame payload.
    let mut frame_payload = Vec::with_capacity(row_bytes * frame_rows.len());
    for row in &frame_rows {
        for idx in row {
            frame_payload.extend_from_slice(&idx.to_le_bytes());
        }
    }

    // 5. Compute block offsets:
    //    0x0000: File header (0x34 bytes)
    //    0x0034: String table block (16-byte header + str_payload)
    //    group_offset: Group block (16-byte header)
    //      +0x10: PID-definition sub-block (16-byte header + pid_payload)
    //      frame_offset: Frame-data sub-block (16-byte header + frame_payload)
    let str_offset = TC_HEADER_LEN;
    let str_block_len = TC_BLOCK_HEADER_LEN + str_payload.len();
    let group_offset = str_offset + str_block_len;
    let pid_offset = group_offset + TC_BLOCK_HEADER_LEN;
    let pid_block_len = TC_BLOCK_HEADER_LEN + pid_payload.len();
    let frame_offset = pid_offset + pid_block_len;
    let frame_block_len = TC_BLOCK_HEADER_LEN + frame_payload.len();
    let group_total_len = TC_BLOCK_HEADER_LEN + pid_block_len + frame_block_len;

    let mut out = vec![0u8; frame_offset + frame_block_len];

    // File header
    let magic_bytes = spec.magic.as_bytes();
    for (i, slot) in out.iter_mut().enumerate().take(4) {
        *slot = magic_bytes.get(i).copied().unwrap_or(b' ');
    }
    write_u32_le(&mut out, 0x08, group_offset);
    write_u32_le(&mut out, 0x0c, str_offset);

    let serial_bytes = spec.dongle_serial.as_bytes();
    for i in 0..TC_SERIAL_LEN {
        if let Some(&b) = serial_bytes.get(i) {
            out[TC_SERIAL_OFFSET + i] = b;
        }
    }

    // String table block header (type 2): [header_size:u16, type:u16, next:u32, payload_len:u32, count:u32]
    write_u16_le(&mut out, str_offset, TC_BLOCK_HEADER_LEN);
    write_u16_le(&mut out, str_offset + 2, usize::from(TC_BLOCK_STRING_TABLE));
    write_u32_le(&mut out, str_offset + 4, 0);
    write_u32_le(&mut out, str_offset + 8, str_payload.len());
    write_u32_le(&mut out, str_offset + 12, strings.len());
    out[str_offset + TC_BLOCK_HEADER_LEN..str_offset + str_block_len].copy_from_slice(&str_payload);

    // Group block header (type 1): payload wraps PID + Frame sub-blocks
    write_u16_le(&mut out, group_offset, TC_BLOCK_HEADER_LEN);
    write_u16_le(&mut out, group_offset + 2, usize::from(TC_BLOCK_GROUP));
    write_u32_le(&mut out, group_offset + 4, 0);
    write_u32_le(
        &mut out,
        group_offset + 8,
        group_total_len.saturating_sub(TC_BLOCK_HEADER_LEN),
    );
    write_u32_le(&mut out, group_offset + 12, 1);

    // PID-definition sub-block header (type 5): next=frame_offset, aux=row_bytes
    write_u16_le(&mut out, pid_offset, TC_BLOCK_HEADER_LEN);
    write_u16_le(&mut out, pid_offset + 2, usize::from(TC_BLOCK_PID_DEFS));
    write_u32_le(&mut out, pid_offset + 4, frame_offset);
    write_u32_le(&mut out, pid_offset + 8, pid_payload.len());
    write_u32_le(&mut out, pid_offset + 12, row_bytes);
    out[pid_offset + TC_BLOCK_HEADER_LEN..pid_offset + pid_block_len].copy_from_slice(&pid_payload);

    // Frame-data sub-block header (type 4): next=0, aux=row_bytes
    write_u16_le(&mut out, frame_offset, TC_BLOCK_HEADER_LEN);
    write_u16_le(&mut out, frame_offset + 2, usize::from(TC_BLOCK_FRAMES));
    write_u32_le(&mut out, frame_offset + 4, 0);
    write_u32_le(&mut out, frame_offset + 8, frame_payload.len());
    write_u32_le(&mut out, frame_offset + 12, row_bytes);
    out[frame_offset + TC_BLOCK_HEADER_LEN..frame_offset + frame_block_len]
        .copy_from_slice(&frame_payload);

    out
}

/// Extracts an editable [`TcDraftSpec`] from an existing `.TC` binary buffer
/// (capped to the first 16 channels and 12 frames so the Structured Builder
/// stays responsive in the browser).
///
/// # Errors
///
/// Returns [`TcParseError`] if `bytes` cannot be parsed as a valid `.TC` file.
pub fn extract_tc_draft(bytes: &[u8]) -> Result<TcDraftSpec, TcParseError> {
    let session = parse_tc(bytes)?;
    let magic = String::from_utf8_lossy(&bytes[0..4]).into_owned();
    let dongle_serial = if bytes.len() >= TC_HEADER_LEN {
        let raw = &bytes[TC_SERIAL_OFFSET..TC_SERIAL_OFFSET + TC_SERIAL_LEN];
        let trimmed = trim_trailing_nuls(raw);
        String::from_utf8_lossy(trimmed).into_owned()
    } else {
        String::new()
    };

    let frame_cap = session.frame_count().min(12);
    let mut channels = Vec::new();
    for ch in session.channels().iter().take(16) {
        let mut values = Vec::with_capacity(frame_cap);
        for idx in 0..frame_cap {
            let fi = crate::FrameIndex::new(idx);
            let cell = if let Some(v) = ch.numeric_at(fi) {
                if (v - v.round()).abs() < 1e-6 {
                    format!("{v:.0}")
                } else {
                    format!("{v:.2}")
                }
            } else if let Some(cat) = ch.category_at(fi) {
                cat.to_owned()
            } else {
                String::new()
            };
            values.push(cell);
        }
        channels.push(DraftChannel {
            name: ch.label().to_owned(),
            unit: ch.unit().to_string(),
            values,
        });
    }

    Ok(TcDraftSpec {
        magic,
        dongle_serial,
        vin: "00000000000000000".to_owned(),
        channels,
    })
}

/// Converts a [`TcDraftSpec`] into an ASAM MDF4 (`.mf4`) byte buffer.
///
/// # Errors
///
/// Returns [`Mdf4ExportError`] if MDF4 serialization fails.
pub fn build_mdf4_draft(spec: &TcDraftSpec) -> Result<Vec<u8>, Mdf4ExportError> {
    let tc_bytes = build_tc_draft(spec);
    if let Ok(session) = parse_tc(&tc_bytes) {
        return export_mdf4(&session);
    }
    // Fallback minimal valid session if user set an invalid magic in the draft.
    let meta = SessionMetadata::new(SourceFormat::Tc, VehicleProtocol::Obd2);
    let mut session = Session::new(meta, vec![0]);
    if let Ok(id) = ChannelId::new("channel_1") {
        let _ = session.add_channel(Channel::numeric(
            id,
            "Channel 1",
            Unit::Percent,
            vec![Some(0.0)],
        ));
    }
    export_mdf4(&session)
}

/// Detects the binary container format from the leading magic bytes.
#[must_use]
pub fn detect_format(bytes: &[u8]) -> BinaryFormat {
    if bytes.len() >= 4 && &bytes[0..4] == b"LSX8" {
        return BinaryFormat::TcLsx8;
    }
    if bytes.len() >= 4 && &bytes[0..4] == b"LSX9" {
        return BinaryFormat::TcLsx9;
    }
    if bytes.len() >= 8 && &bytes[0..8] == b"MDF     " {
        return BinaryFormat::Mdf4;
    }
    BinaryFormat::Unknown
}

#[expect(
    clippy::too_many_lines,
    reason = "sequential .TC block traversal builds header, PII, string table, group, PID table, and frame spans in one pass"
)]
fn inspect_tc(bytes: &[u8], format: BinaryFormat) -> InspectionReport {
    let mut spans = Vec::new();
    let mut regions = Vec::new();
    let mut diagnostics = Vec::new();

    // 1. File Header
    let header_end = bytes.len().min(TC_HEADER_LEN);
    let mut header_children = Vec::new();
    let mut header_status = RegionStatus::Ok;

    if bytes.len() >= 4 {
        let magic = String::from_utf8_lossy(&bytes[0..4]).into_owned();
        header_children.push(ByteSpan {
            id: "tc-magic".to_owned(),
            start: 0,
            end: 4,
            kind: SpanKind::Field,
            label: "File Magic".to_owned(),
            value: magic,
            children: Vec::new(),
        });
    }

    let group_offset = read_u32_opt(bytes, 0x08).map(|v| v as usize);
    if let Some(off) = group_offset {
        let in_bounds = off + TC_BLOCK_HEADER_LEN <= bytes.len();
        header_children.push(ByteSpan {
            id: "tc-group-ptr".to_owned(),
            start: 0x08,
            end: 0x0c,
            kind: if in_bounds {
                SpanKind::Field
            } else {
                SpanKind::Error
            },
            label: "Group Block Offset".to_owned(),
            value: format!("0x{off:04x}"),
            children: Vec::new(),
        });
        if !in_bounds {
            header_status = RegionStatus::Error;
            diagnostics.push(BinaryDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: "TC_GROUP_OFFSET_OOB".to_owned(),
                offset: 0x08,
                length: 4,
                message: format!(
                    "Group block offset 0x{off:04x} points outside the {}-byte file.",
                    bytes.len()
                ),
                quick_fix: None,
            });
        }
    }

    let str_offset = read_u32_opt(bytes, 0x0c).map(|v| v as usize);
    if let Some(off) = str_offset {
        let in_bounds = off + TC_BLOCK_HEADER_LEN <= bytes.len();
        header_children.push(ByteSpan {
            id: "tc-str-ptr".to_owned(),
            start: 0x0c,
            end: 0x10,
            kind: if in_bounds {
                SpanKind::Field
            } else {
                SpanKind::Error
            },
            label: "String Table Offset".to_owned(),
            value: format!("0x{off:04x}"),
            children: Vec::new(),
        });
        if !in_bounds {
            header_status = RegionStatus::Error;
            diagnostics.push(BinaryDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: "TC_STRING_OFFSET_OOB".to_owned(),
                offset: 0x0c,
                length: 4,
                message: format!(
                    "String table offset 0x{off:04x} points outside the {}-byte file.",
                    bytes.len()
                ),
                quick_fix: None,
            });
        }
    }

    if bytes.len() >= TC_HEADER_LEN {
        let serial_slice = &bytes[TC_SERIAL_OFFSET..TC_SERIAL_OFFSET + TC_SERIAL_LEN];
        let trimmed = trim_trailing_nuls(serial_slice);
        let serial_text = String::from_utf8_lossy(trimmed).into_owned();
        let unsanitized = !trimmed.is_empty() && trimmed.iter().any(|&b| b != b'0');
        header_children.push(ByteSpan {
            id: "tc-dongle-serial".to_owned(),
            start: TC_SERIAL_OFFSET,
            end: TC_SERIAL_OFFSET + TC_SERIAL_LEN,
            kind: SpanKind::Pii,
            label: "Hardware Dongle Serial (PII)".to_owned(),
            value: if serial_text.is_empty() {
                "(empty)".to_owned()
            } else if unsanitized {
                format!("{serial_text} [unsanitized]")
            } else {
                format!("{serial_text} [scrubbed]")
            },
            children: Vec::new(),
        });
        if unsanitized {
            if header_status == RegionStatus::Ok {
                header_status = RegionStatus::Warn;
            }
            let scrubbed: Vec<u8> = serial_slice
                .iter()
                .map(|&b| if b == 0 { 0 } else { b'0' })
                .collect();
            diagnostics.push(BinaryDiagnostic {
                severity: DiagnosticSeverity::Warning,
                code: "TC_PII_DONGLE_SERIAL".to_owned(),
                offset: TC_SERIAL_OFFSET,
                length: TC_SERIAL_LEN,
                message: "Hardware adapter serial at 0x0024..0x0034 is not scrubbed. Scrub before sharing.".to_owned(),
                quick_fix: Some(QuickFix {
                    label: "Scrub Serial".to_owned(),
                    offset: TC_SERIAL_OFFSET,
                    hex_bytes: format_hex(&scrubbed),
                }),
            });
        }
    } else {
        header_status = RegionStatus::Error;
        diagnostics.push(BinaryDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: "TC_HEADER_TRUNCATED".to_owned(),
            offset: 0,
            length: bytes.len(),
            message: format!(
                "File header is only {} bytes (expected at least {TC_HEADER_LEN} bytes).",
                bytes.len()
            ),
            quick_fix: None,
        });
    }

    spans.push(ByteSpan {
        id: "region-header".to_owned(),
        start: 0,
        end: header_end,
        kind: SpanKind::Header,
        label: "File Header".to_owned(),
        value: format!("{header_end} bytes"),
        children: header_children,
    });
    regions.push(RegionSummary {
        id: "region-header".to_owned(),
        label: "File Header".to_owned(),
        start: 0,
        end: header_end,
        status: header_status,
    });

    // 2. String Table Block (type 0x0002)
    if let Some(off) = str_offset
        && off + TC_BLOCK_HEADER_LEN <= bytes.len()
    {
        let hdr_len = usize::from(read_u16_opt(bytes, off).unwrap_or(0));
        let block_type = read_u16_opt(bytes, off + 2).unwrap_or(0);
        let payload_len = read_u32_opt(bytes, off + 8).unwrap_or(0) as usize;
        let count = read_u32_opt(bytes, off + 12).unwrap_or(0) as usize;
        let block_end = off
            .saturating_add(hdr_len)
            .saturating_add(payload_len)
            .min(bytes.len());
        let mut status = RegionStatus::Ok;
        let mut children = Vec::new();

        if block_type != TC_BLOCK_STRING_TABLE {
            status = RegionStatus::Error;
            diagnostics.push(BinaryDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: "TC_BAD_STRING_BLOCK_TYPE".to_owned(),
                offset: off + 2,
                length: 2,
                message: format!(
                    "Expected string-table block type 0x0002 at 0x{:04x}, found 0x{block_type:04x}.",
                    off + 2
                ),
                quick_fix: Some(QuickFix {
                    label: "Set Type 0x0002".to_owned(),
                    offset: off + 2,
                    hex_bytes: "02 00".to_owned(),
                }),
            });
        } else if hdr_len >= TC_BLOCK_HEADER_LEN && off + hdr_len <= block_end {
            let mut pos = off + hdr_len;
            let mut idx = 0usize;
            while pos + 2 <= block_end && idx < count {
                let rec_len = usize::from(read_u16_opt(bytes, pos).unwrap_or(0));
                if rec_len < 2 || pos + rec_len > block_end {
                    status = RegionStatus::Error;
                    diagnostics.push(BinaryDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: "TC_INVALID_STRING_RECORD".to_owned(),
                        offset: pos,
                        length: 2,
                        message: format!(
                            "String record #{} at 0x{pos:04x} has invalid length {rec_len}.",
                            idx + 1
                        ),
                        quick_fix: None,
                    });
                    break;
                }
                let text_slice = trim_trailing_nuls(&bytes[pos + 2..pos + rec_len]);
                let text = String::from_utf8_lossy(text_slice).into_owned();
                let is_vin = is_unsanitized_vin_bytes(text_slice);
                if is_vin {
                    if status == RegionStatus::Ok {
                        status = RegionStatus::Warn;
                    }
                    diagnostics.push(BinaryDiagnostic {
                        severity: DiagnosticSeverity::Warning,
                        code: "TC_PII_VIN".to_owned(),
                        offset: pos + 2,
                        length: 17,
                        message: format!(
                            "Unsanitized 17-character VIN in string record #{} at 0x{:04x}.",
                            idx + 1,
                            pos + 2
                        ),
                        quick_fix: Some(QuickFix {
                            label: "Scrub VIN".to_owned(),
                            offset: pos + 2,
                            hex_bytes: format_hex(b"00000000000000000"),
                        }),
                    });
                }
                if children.len() < MAX_TREE_STRINGS || is_vin {
                    children.push(ByteSpan {
                        id: format!("tc-str-{}", idx + 1),
                        start: pos,
                        end: pos + rec_len,
                        kind: if is_vin {
                            SpanKind::Pii
                        } else {
                            SpanKind::StringTable
                        },
                        label: format!("String #{}", idx + 1),
                        value: text,
                        children: Vec::new(),
                    });
                }
                pos += rec_len;
                idx += 1;
            }
        }

        spans.push(ByteSpan {
            id: "region-strings".to_owned(),
            start: off,
            end: block_end,
            kind: SpanKind::StringTable,
            label: "String Table".to_owned(),
            value: format!("{count} entries"),
            children,
        });
        regions.push(RegionSummary {
            id: "region-strings".to_owned(),
            label: "String Table".to_owned(),
            start: off,
            end: block_end,
            status,
        });
    }

    // 3. Group, PID Definitions (0x0005), and Frame Data (0x0004)
    if let Some(off) = group_offset
        && off + TC_BLOCK_HEADER_LEN <= bytes.len()
    {
        let hdr_len = usize::from(read_u16_opt(bytes, off).unwrap_or(0));
        let block_type = read_u16_opt(bytes, off + 2).unwrap_or(0);
        let group_payload = read_u32_opt(bytes, off + 8).unwrap_or(0) as usize;
        let group_end = off
            .saturating_add(hdr_len)
            .saturating_add(group_payload)
            .min(bytes.len());

        if block_type != TC_BLOCK_GROUP {
            diagnostics.push(BinaryDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: "TC_BAD_GROUP_BLOCK_TYPE".to_owned(),
                offset: off + 2,
                length: 2,
                message: format!(
                    "Expected group block type 0x0001 at 0x{:04x}, found 0x{block_type:04x}.",
                    off + 2
                ),
                quick_fix: Some(QuickFix {
                    label: "Set Type 0x0001".to_owned(),
                    offset: off + 2,
                    hex_bytes: "01 00".to_owned(),
                }),
            });
        }

        spans.push(ByteSpan {
            id: "region-group".to_owned(),
            start: off,
            end: off
                .saturating_add(hdr_len.max(TC_BLOCK_HEADER_LEN))
                .min(bytes.len()),
            kind: SpanKind::Group,
            label: "Group Block Header".to_owned(),
            value: format!("{} bytes total", hdr_len.saturating_add(group_payload)),
            children: Vec::new(),
        });

        let pid_off = off.saturating_add(hdr_len);
        if hdr_len >= TC_BLOCK_HEADER_LEN && pid_off + TC_BLOCK_HEADER_LEN <= bytes.len() {
            let pid_hdr = usize::from(read_u16_opt(bytes, pid_off).unwrap_or(0));
            let pid_type = read_u16_opt(bytes, pid_off + 2).unwrap_or(0);
            let next_off = read_u32_opt(bytes, pid_off + 4).unwrap_or(0) as usize;
            let pid_payload_len = read_u32_opt(bytes, pid_off + 8).unwrap_or(0) as usize;
            let row_bytes = read_u32_opt(bytes, pid_off + 12).unwrap_or(0) as usize;
            let pid_end = pid_off
                .saturating_add(pid_hdr)
                .saturating_add(pid_payload_len)
                .min(bytes.len());
            let mut pid_status = RegionStatus::Ok;

            if pid_type != TC_BLOCK_PID_DEFS {
                pid_status = RegionStatus::Error;
                diagnostics.push(BinaryDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    code: "TC_BAD_PID_BLOCK_TYPE".to_owned(),
                    offset: pid_off + 2,
                    length: 2,
                    message: format!(
                        "Expected channel-definition block type 0x0005 at 0x{:04x}, found 0x{pid_type:04x}.",
                        pid_off + 2
                    ),
                    quick_fix: Some(QuickFix {
                        label: "Set Type 0x0005".to_owned(),
                        offset: pid_off + 2,
                        hex_bytes: "05 00".to_owned(),
                    }),
                });
            }

            let channel_count = row_bytes / 4;
            spans.push(ByteSpan {
                id: "region-channels".to_owned(),
                start: pid_off,
                end: pid_end,
                kind: SpanKind::ChannelTable,
                label: "Channel Definitions".to_owned(),
                value: format!("{channel_count} channels ({row_bytes} B/row)"),
                children: Vec::new(),
            });
            regions.push(RegionSummary {
                id: "region-channels".to_owned(),
                label: "Channel Table".to_owned(),
                start: pid_off,
                end: pid_end,
                status: pid_status,
            });

            if next_off > 0 && next_off + TC_BLOCK_HEADER_LEN <= bytes.len() {
                let fr_hdr = usize::from(read_u16_opt(bytes, next_off).unwrap_or(0));
                let fr_type = read_u16_opt(bytes, next_off + 2).unwrap_or(0);
                let fr_payload_len = read_u32_opt(bytes, next_off + 8).unwrap_or(0) as usize;
                let fr_stride = read_u32_opt(bytes, next_off + 12).unwrap_or(0) as usize;
                let fr_end = next_off
                    .saturating_add(fr_hdr)
                    .saturating_add(fr_payload_len)
                    .min(bytes.len());
                let payload_len = fr_end.saturating_sub(next_off + fr_hdr);
                let frame_count = payload_len.checked_div(fr_stride).unwrap_or(0);
                let mut fr_status = RegionStatus::Ok;

                if fr_type != TC_BLOCK_FRAMES {
                    fr_status = RegionStatus::Error;
                    diagnostics.push(BinaryDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: "TC_BAD_FRAME_BLOCK_TYPE".to_owned(),
                        offset: next_off + 2,
                        length: 2,
                        message: format!(
                            "Expected frame-data block type 0x0004 at 0x{:04x}, found 0x{fr_type:04x}.",
                            next_off + 2
                        ),
                        quick_fix: Some(QuickFix {
                            label: "Set Type 0x0004".to_owned(),
                            offset: next_off + 2,
                            hex_bytes: "04 00".to_owned(),
                        }),
                    });
                } else if fr_stride == 0 || !payload_len.is_multiple_of(fr_stride) {
                    fr_status = RegionStatus::Error;
                    diagnostics.push(BinaryDiagnostic {
                        severity: DiagnosticSeverity::Error,
                        code: "TC_UNALIGNED_FRAMES".to_owned(),
                        offset: next_off + 12,
                        length: 4,
                        message: format!(
                            "Frame payload ({payload_len} bytes) is not aligned to row stride ({fr_stride} bytes)."
                        ),
                        quick_fix: None,
                    });
                }

                spans.push(ByteSpan {
                    id: "region-frames".to_owned(),
                    start: next_off,
                    end: fr_end,
                    kind: SpanKind::FrameData,
                    label: "Frame Data".to_owned(),
                    value: format!("{frame_count} frames ({fr_stride} B/frame)"),
                    children: Vec::new(),
                });
                regions.push(RegionSummary {
                    id: "region-frames".to_owned(),
                    label: "Frame Data".to_owned(),
                    start: next_off,
                    end: fr_end,
                    status: fr_status,
                });
            } else if group_end > pid_end {
                diagnostics.push(BinaryDiagnostic {
                    severity: DiagnosticSeverity::Error,
                    code: "TC_FRAME_OFFSET_OOB".to_owned(),
                    offset: pid_off + 4,
                    length: 4,
                    message: format!(
                        "Frame-data pointer 0x{next_off:04x} falls outside the {}-byte file.",
                        bytes.len()
                    ),
                    quick_fix: None,
                });
            }
        }
    }

    // Authoritative parse_tc check so no parser failure goes unreported.
    if let Err(err) = parse_tc(bytes)
        && !diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Error)
    {
        diagnostics.push(BinaryDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: "TC_PARSE_ERROR".to_owned(),
            offset: 0,
            length: bytes.len().min(16),
            message: err.to_string(),
            quick_fix: None,
        });
    }

    let sanitizer_diff = compute_tc_sanitizer_diff(bytes);
    let valid = !diagnostics
        .iter()
        .any(|d| d.severity == DiagnosticSeverity::Error);

    InspectionReport {
        format,
        format_label: format.label().to_owned(),
        byte_len: bytes.len(),
        valid,
        spans,
        regions,
        diagnostics,
        sanitizer_diff,
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "linear MDF4 IDBLOCK and aligned block-chain traversal builds spans and diagnostics in one pass"
)]
fn inspect_mdf4(bytes: &[u8]) -> InspectionReport {
    let mut spans = Vec::new();
    let mut regions = Vec::new();
    let mut diagnostics = Vec::new();

    // 1. 64-byte Identification Block (IDBLOCK)
    let id_end = bytes.len().min(MDF4_ID_LEN);
    let mut id_children = Vec::new();
    let mut id_status = RegionStatus::Ok;

    if bytes.len() < MDF4_ID_LEN {
        id_status = RegionStatus::Error;
        diagnostics.push(BinaryDiagnostic {
            severity: DiagnosticSeverity::Error,
            code: "MDF4_ID_TRUNCATED".to_owned(),
            offset: 0,
            length: bytes.len(),
            message: format!(
                "MDF4 identification block is {} bytes (expected 64 bytes).",
                bytes.len()
            ),
            quick_fix: None,
        });
    } else {
        let format_id = String::from_utf8_lossy(trim_trailing_nuls(&bytes[8..16]))
            .trim()
            .to_owned();
        let prog_id = String::from_utf8_lossy(trim_trailing_nuls(&bytes[16..24]))
            .trim()
            .to_owned();
        let version = read_u16_opt(bytes, 28).unwrap_or(0);
        id_children.push(ByteSpan {
            id: "mdf-id-file".to_owned(),
            start: 0,
            end: 8,
            kind: SpanKind::Field,
            label: "File Identifier".to_owned(),
            value: "MDF     ".to_owned(),
            children: Vec::new(),
        });
        id_children.push(ByteSpan {
            id: "mdf-id-format".to_owned(),
            start: 8,
            end: 16,
            kind: SpanKind::Field,
            label: "Format Version".to_owned(),
            value: format_id,
            children: Vec::new(),
        });
        id_children.push(ByteSpan {
            id: "mdf-id-program".to_owned(),
            start: 16,
            end: 24,
            kind: SpanKind::Field,
            label: "Program Identifier".to_owned(),
            value: prog_id,
            children: Vec::new(),
        });
        id_children.push(ByteSpan {
            id: "mdf-id-vernum".to_owned(),
            start: 28,
            end: 30,
            kind: SpanKind::Field,
            label: "Version Number".to_owned(),
            value: format!("{version}"),
            children: Vec::new(),
        });
    }

    spans.push(ByteSpan {
        id: "mdf-idblock".to_owned(),
        start: 0,
        end: id_end,
        kind: SpanKind::Header,
        label: "ID Block (64 B)".to_owned(),
        value: "ASAM MDF 4.x".to_owned(),
        children: id_children,
    });
    regions.push(RegionSummary {
        id: "mdf-idblock".to_owned(),
        label: "ID Block".to_owned(),
        start: 0,
        end: id_end,
        status: id_status,
    });

    // 2. Walk 8-byte-aligned MDF4 blocks starting at offset 0x40.
    let mut pos = MDF4_ID_LEN;
    let mut block_idx = 0usize;
    while pos + MDF4_BLOCK_HEADER_LEN <= bytes.len() && block_idx < MAX_TREE_MDF_BLOCKS {
        if &bytes[pos..pos + 2] != b"##" {
            diagnostics.push(BinaryDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: "MDF4_BAD_BLOCK_PREFIX".to_owned(),
                offset: pos,
                length: 4,
                message: format!(
                    "Expected MDF4 block header '##' at 0x{pos:04x}, found {:?}.",
                    &bytes[pos..pos + 4]
                ),
                quick_fix: None,
            });
            break;
        }
        let tag = String::from_utf8_lossy(&bytes[pos..pos + 4]).into_owned();
        let len_u64 = read_u64_opt(bytes, pos + 8).unwrap_or(0);
        let links = read_u64_opt(bytes, pos + 16).unwrap_or(0);
        let Ok(block_len) = usize::try_from(len_u64) else {
            break;
        };
        if block_len < MDF4_BLOCK_HEADER_LEN || pos + block_len > bytes.len() {
            diagnostics.push(BinaryDiagnostic {
                severity: DiagnosticSeverity::Error,
                code: "MDF4_BLOCK_TRUNCATED".to_owned(),
                offset: pos + 8,
                length: 8,
                message: format!(
                    "MDF4 block {tag} at 0x{pos:04x} declares length {block_len}, exceeding file size {}.",
                    bytes.len()
                ),
                quick_fix: None,
            });
            break;
        }

        let block_id = format!("mdf-blk-{block_idx}");
        let label = format!("{tag} ({})", mdf4_block_name(&tag));
        spans.push(ByteSpan {
            id: block_id.clone(),
            start: pos,
            end: pos + block_len,
            kind: SpanKind::MdfBlock,
            label: label.clone(),
            value: format!("{block_len} B, {links} links"),
            children: Vec::new(),
        });
        if block_idx < 10 {
            regions.push(RegionSummary {
                id: block_id,
                label: tag,
                start: pos,
                end: pos + block_len,
                status: RegionStatus::Ok,
            });
        }

        // MDF4 blocks are padded to 8-byte boundaries.
        let step = (block_len + 7) & !7;
        pos = pos.saturating_add(step);
        block_idx += 1;
    }

    let valid = !diagnostics
        .iter()
        .any(|d| d.severity == DiagnosticSeverity::Error);

    InspectionReport {
        format: BinaryFormat::Mdf4,
        format_label: BinaryFormat::Mdf4.label().to_owned(),
        byte_len: bytes.len(),
        valid,
        spans,
        regions,
        diagnostics,
        sanitizer_diff: Vec::new(),
    }
}

fn inspect_unknown(bytes: &[u8]) -> InspectionReport {
    let magic_preview = if bytes.len() >= 4 {
        format_hex(&bytes[0..4])
    } else {
        format_hex(bytes)
    };
    let diagnostics = vec![BinaryDiagnostic {
        severity: DiagnosticSeverity::Error,
        code: "UNKNOWN_MAGIC".to_owned(),
        offset: 0,
        length: bytes.len().min(4),
        message: format!(
            "Unrecognized file magic ({magic_preview}). Expected LSX8/LSX9 (.TC) or MDF (.mf4)."
        ),
        quick_fix: (bytes.len() >= 4).then(|| QuickFix {
            label: "Set LSX9 Magic".to_owned(),
            offset: 0,
            hex_bytes: "4C 53 58 39".to_owned(),
        }),
    }];
    let end = bytes.len().min(64);
    InspectionReport {
        format: BinaryFormat::Unknown,
        format_label: BinaryFormat::Unknown.label().to_owned(),
        byte_len: bytes.len(),
        valid: false,
        spans: vec![ByteSpan {
            id: "region-raw".to_owned(),
            start: 0,
            end,
            kind: SpanKind::Error,
            label: "Unrecognized Header".to_owned(),
            value: magic_preview,
            children: Vec::new(),
        }],
        regions: vec![RegionSummary {
            id: "region-raw".to_owned(),
            label: "Raw Bytes".to_owned(),
            start: 0,
            end: bytes.len(),
            status: RegionStatus::Error,
        }],
        diagnostics,
        sanitizer_diff: Vec::new(),
    }
}

fn compute_tc_sanitizer_diff(bytes: &[u8]) -> Vec<SanitizerDiffEntry> {
    let mut scrubbed = bytes.to_vec();
    if sanitize_tc_in_place(&mut scrubbed, SanitizeOptions::strict()).is_err() {
        return Vec::new();
    }

    let mut entries = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() && i < scrubbed.len() {
        if bytes[i] == scrubbed[i] {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && i < scrubbed.len() {
            if bytes[i] != scrubbed[i] {
                i += 1;
                continue;
            }
            // Bridge short unchanged runs (like '0' digits inside a VIN or serial).
            let mut look = i;
            while look < bytes.len()
                && look < scrubbed.len()
                && look - i < 4
                && bytes[look] == scrubbed[look]
            {
                look += 1;
            }
            if look < bytes.len() && look < scrubbed.len() && bytes[look] != scrubbed[look] {
                i = look;
            } else {
                break;
            }
        }
        // Extend slightly if part of the 16-byte dongle serial slot.
        let (span_start, span_end, label) =
            if (TC_SERIAL_OFFSET..TC_SERIAL_OFFSET + TC_SERIAL_LEN).contains(&start) {
                (
                    TC_SERIAL_OFFSET,
                    (TC_SERIAL_OFFSET + TC_SERIAL_LEN).min(bytes.len()),
                    "Hardware Dongle Serial (0x0024..0x0034)".to_owned(),
                )
            } else if i - start == 17 || (start >= 2 && i - start >= 12) {
                (start, i, format!("String Table PII (0x{start:04x})"))
            } else {
                (start, i, format!("Sanitized Field (0x{start:04x})"))
            };
        if !entries
            .iter()
            .any(|e: &SanitizerDiffEntry| e.offset == span_start)
        {
            let before = &bytes[span_start..span_end];
            let after = &scrubbed[span_start..span_end];
            entries.push(SanitizerDiffEntry {
                offset: span_start,
                length: span_end - span_start,
                label,
                before_ascii: printable_ascii(before),
                after_ascii: printable_ascii(after),
                before_hex: format_hex(before),
                after_hex: format_hex(after),
            });
        }
        i = span_end;
    }
    entries
}

fn mdf4_block_name(tag: &str) -> &'static str {
    match tag {
        "##HD" => "Header",
        "##DG" => "Data Group",
        "##CG" => "Channel Group",
        "##CN" => "Channel",
        "##DT" => "Data",
        "##TX" => "Text",
        "##MD" => "Metadata XML",
        "##CC" => "Channel Conversion",
        "##FH" => "File History",
        "##SI" => "Source Information",
        _ => "Block",
    }
}

fn is_unsanitized_vin_bytes(text: &[u8]) -> bool {
    if text.len() != 17 || text == b"00000000000000000" || text == b"12345678976543210" {
        return false;
    }
    let mut has_alpha = false;
    let mut has_digit = false;
    for &b in text {
        if !b.is_ascii_alphanumeric() {
            return false;
        }
        if matches!(b, b'I' | b'O' | b'Q' | b'i' | b'o' | b'q') {
            return false;
        }
        if b.is_ascii_alphabetic() {
            has_alpha = true;
        }
        if b.is_ascii_digit() {
            has_digit = true;
        }
    }
    has_alpha && has_digit
}

fn trim_trailing_nuls(bytes: &[u8]) -> &[u8] {
    let mut end = bytes.len();
    while end > 0 && bytes[end - 1] == 0 {
        end -= 1;
    }
    &bytes[..end]
}

fn printable_ascii(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| {
            if (0x20..=0x7e).contains(&b) {
                char::from(b)
            } else {
                '.'
            }
        })
        .collect()
}

fn format_hex(bytes: &[u8]) -> String {
    use core::fmt::Write;
    let mut s = String::with_capacity(bytes.len().saturating_mul(3));
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        let _ = write!(&mut s, "{b:02X}");
    }
    s
}

fn read_u16_opt(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_opt(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_u64_opt(bytes: &[u8], offset: usize) -> Option<u64> {
    let slice = bytes.get(offset..offset + 8)?;
    Some(u64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

fn write_u16_le(buf: &mut [u8], offset: usize, val: usize) {
    let v = u16::try_from(val).unwrap_or(u16::MAX);
    buf[offset..offset + 2].copy_from_slice(&v.to_le_bytes());
}

fn write_u32_le(buf: &mut [u8], offset: usize, val: usize) {
    let v = u32::try_from(val).unwrap_or(u32::MAX);
    buf[offset..offset + 4].copy_from_slice(&v.to_le_bytes());
}
