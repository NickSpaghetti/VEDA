//! Binary parser for `ThinkCar` and Launch `.TC` (`LSX8` and `LSX9`) logs.
//!
//! `.TC` files store OBD-II recordings as a small linked set of binary blocks:
//!
//! 1. **File header** (`0x0000`): 4-byte magic (`LSX8` or `LSX9`), group block
//!    offset (`u32` at `0x08`), and string-table offset (`u32` at `0x0c`).
//! 2. **String table block** (type `0x0002`): length-prefixed NUL-terminated
//!    UTF-8 records addressed by 1-based indices (index `0` means unset).
//! 3. **Group block** (type `0x0001`): contains the PID-definition sub-block
//!    immediately after its header (`group_offset + header_size`).
//! 4. **PID-definition sub-block** (type `0x0005`): fixed-width rows of channel
//!    names (row 0) and units (row 1), plus a `next` pointer to the frame block.
//! 5. **Frame-data sub-block** (type `0x0004`): fixed-width rows of `u32`
//!    little-endian 1-based string indices.
//!
//! Parsing uses explicit byte slicing with zero `unsafe` code and zero regular
//! expressions. Corrupt or truncated inputs always return [`TcParseError`].

use core::fmt;

use crate::channel::{CategoricalColumn, Channel, ChannelId};
use crate::error::ModelError;
use crate::session::{Session, SessionMetadata, SourceFormat, VehicleProtocol};
use crate::unit::Unit;

const FILE_HEADER_MIN_LEN: usize = 16;
pub(crate) const BLOCK_HEADER_MIN_LEN: usize = 16;
const BLOCK_TYPE_GROUP: u16 = 1;
pub(crate) const BLOCK_TYPE_STRING_TABLE: u16 = 2;
const BLOCK_TYPE_FRAMES: u16 = 4;
const BLOCK_TYPE_PID_DEFS: u16 = 5;
const DEFAULT_FRAME_STEP_MS: u32 = 1_000;

/// Errors returned while parsing a binary `.TC` (`LSX8` or `LSX9`) recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TcParseError {
    /// Input ended before a required header or payload could be read.
    Truncated {
        /// Human-readable location that was truncated.
        context: &'static str,
    },
    /// File magic was neither `LSX8` nor `LSX9`.
    InvalidMagic {
        /// The 4 magic bytes found at offset `0`.
        found: [u8; 4],
    },
    /// A binary block did not carry the expected block type tag.
    InvalidBlockType {
        /// Expected block type tag.
        expected: u16,
        /// Actual block type tag found.
        found: u16,
        /// Byte offset of the block.
        offset: usize,
    },
    /// A block header size was smaller than the 16-byte minimum or exceeded bounds.
    InvalidBlockHeader {
        /// Byte offset of the malformed block.
        offset: usize,
    },
    /// A block or sub-block pointer fell outside the input buffer.
    InvalidOffset {
        /// Description of the invalid pointer.
        context: &'static str,
        /// Out-of-bounds byte offset.
        offset: usize,
    },
    /// A string-table entry had an invalid record length.
    InvalidStringRecord {
        /// 1-based string record index.
        index: usize,
        /// Byte offset of the record.
        offset: usize,
    },
    /// A 1-based string index exceeded the parsed string table length.
    StringIndexOutOfBounds {
        /// Out-of-bounds 1-based index.
        index: u32,
        /// Number of strings in the table.
        table_len: usize,
    },
    /// A PID-definition or frame row stride was zero or not a multiple of 4 bytes.
    InvalidRowStride {
        /// The invalid row stride in bytes.
        row_bytes: usize,
    },
    /// Frame payload byte length was not an exact multiple of the row stride.
    UnalignedFramePayload {
        /// Frame payload length in bytes.
        payload_len: usize,
        /// Row stride in bytes.
        row_bytes: usize,
    },
    /// Domain model validation failed while constructing the [`Session`].
    Model(ModelError),
}

impl From<ModelError> for TcParseError {
    fn from(value: ModelError) -> Self {
        Self::Model(value)
    }
}

impl fmt::Display for TcParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated { context } => write!(f, "truncated .TC input while reading {context}"),
            Self::InvalidMagic { found } => {
                write!(f, "unsupported .TC magic {found:?}, expected LSX8 or LSX9")
            }
            Self::InvalidBlockType {
                expected,
                found,
                offset,
            } => write!(
                f,
                "unexpected .TC block type {found} at offset 0x{offset:x} (expected {expected})"
            ),
            Self::InvalidBlockHeader { offset } => {
                write!(f, "invalid .TC block header size at offset 0x{offset:x}")
            }
            Self::InvalidOffset { context, offset } => {
                write!(f, "out-of-bounds .TC {context} offset 0x{offset:x}")
            }
            Self::InvalidStringRecord { index, offset } => {
                write!(
                    f,
                    "invalid .TC string record #{index} at offset 0x{offset:x}"
                )
            }
            Self::StringIndexOutOfBounds { index, table_len } => {
                write!(
                    f,
                    ".TC string index {index} out of bounds (table has {table_len} entries)"
                )
            }
            Self::InvalidRowStride { row_bytes } => {
                write!(f, "invalid .TC row stride: {row_bytes} bytes")
            }
            Self::UnalignedFramePayload {
                payload_len,
                row_bytes,
            } => write!(
                f,
                ".TC frame payload ({payload_len} bytes) is not a multiple of row stride ({row_bytes} bytes)"
            ),
            Self::Model(err) => write!(f, "session model error: {err}"),
        }
    }
}

impl std::error::Error for TcParseError {}

#[derive(Debug, Clone, Copy)]
struct BlockHeader {
    header_size: usize,
    next_offset: usize,
    payload_len: usize,
    aux: u32,
    payload_start: usize,
    payload_end: usize,
}

/// Parses a `ThinkCar` or Launch `.TC` (`LSX8` or `LSX9`) binary recording.
///
/// Separates numeric signals into `Vec<Option<f32>>` columns and non-numeric
/// status signals into dictionary-interned [`CategoricalColumn`] columns,
/// preserving `None` for unset (`0`) string indices.
///
/// # Errors
///
/// Returns [`TcParseError`] if `bytes` has an unsupported magic header,
/// truncated or malformed blocks, out-of-bounds offsets or string indices,
/// or unaligned frame rows.
pub fn parse_tc(bytes: &[u8]) -> Result<Session, TcParseError> {
    if bytes.len() < FILE_HEADER_MIN_LEN {
        return Err(TcParseError::Truncated {
            context: "file header",
        });
    }

    let magic: [u8; 4] = [bytes[0], bytes[1], bytes[2], bytes[3]];
    if &magic != b"LSX8" && &magic != b"LSX9" {
        return Err(TcParseError::InvalidMagic { found: magic });
    }

    let group_offset = read_u32_le(bytes, 0x08, "group offset")? as usize;
    let string_table_offset = read_u32_le(bytes, 0x0c, "string table offset")? as usize;

    let strings = parse_string_table(bytes, string_table_offset)?;

    let group_hdr = parse_block_header(bytes, group_offset, BLOCK_TYPE_GROUP, "group block")?;
    let pid_def_offset =
        group_offset
            .checked_add(group_hdr.header_size)
            .ok_or(TcParseError::InvalidOffset {
                context: "PID definition block",
                offset: group_offset,
            })?;

    let pid_hdr = parse_block_header(
        bytes,
        pid_def_offset,
        BLOCK_TYPE_PID_DEFS,
        "PID definition block",
    )?;
    let row_bytes = pid_hdr.aux as usize;
    if row_bytes == 0 || !row_bytes.is_multiple_of(4) {
        return Err(TcParseError::InvalidRowStride { row_bytes });
    }
    let channel_count = row_bytes / 4;
    if pid_hdr.payload_len < row_bytes.saturating_mul(2) {
        return Err(TcParseError::Truncated {
            context: "PID definition rows",
        });
    }

    let (labels, units) = parse_pid_definitions(
        &bytes[pid_hdr.payload_start..pid_hdr.payload_end],
        channel_count,
        row_bytes,
        &strings,
    )?;

    if pid_hdr.next_offset == 0 {
        return Err(TcParseError::InvalidOffset {
            context: "frame data block",
            offset: 0,
        });
    }
    let frame_hdr = parse_block_header(
        bytes,
        pid_hdr.next_offset,
        BLOCK_TYPE_FRAMES,
        "frame data block",
    )?;
    let frame_row_bytes = frame_hdr.aux as usize;
    if frame_row_bytes == 0 || frame_row_bytes != row_bytes {
        return Err(TcParseError::InvalidRowStride {
            row_bytes: frame_row_bytes,
        });
    }
    if !frame_hdr.payload_len.is_multiple_of(frame_row_bytes) {
        return Err(TcParseError::UnalignedFramePayload {
            payload_len: frame_hdr.payload_len,
            row_bytes: frame_row_bytes,
        });
    }

    let frame_count = frame_hdr.payload_len / frame_row_bytes;
    let frame_payload = &bytes[frame_hdr.payload_start..frame_hdr.payload_end];

    let mut built_channels = Vec::with_capacity(channel_count);
    let mut used_ids: Vec<String> = Vec::with_capacity(channel_count);
    for ch_idx in 0..channel_count {
        let id = unique_channel_id_in(&used_ids, &labels[ch_idx], ch_idx)?;
        used_ids.push(id.as_str().to_owned());
        let channel = build_channel(
            id,
            &labels[ch_idx],
            units[ch_idx].clone(),
            frame_payload,
            frame_count,
            frame_row_bytes,
            ch_idx,
            &strings,
        )?;
        built_channels.push(channel);
    }

    let (timestamps_ms, sample_rate_hz) =
        calibrate_timestamps_from_runtime(&built_channels, frame_count);

    let mut metadata = SessionMetadata::new(SourceFormat::Tc, VehicleProtocol::Obd2);
    metadata.sample_rate_hz = Some(sample_rate_hz);
    let mut session = Session::with_channel_capacity(metadata, timestamps_ms, channel_count);
    for channel in built_channels {
        session.add_channel(channel)?;
    }

    Ok(session)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "bounded positive millisecond timestamps and sample rate calibrated from OBD-II runtime seconds"
)]
fn calibrate_timestamps_from_runtime(channels: &[Channel], frame_count: usize) -> (Vec<u32>, f32) {
    let default_timestamps = || {
        let mut out = Vec::with_capacity(frame_count);
        for frame in 0..frame_count {
            let ts = u32::try_from(frame.saturating_mul(DEFAULT_FRAME_STEP_MS as usize))
                .unwrap_or(u32::MAX);
            out.push(ts);
        }
        (out, 1.0_f32)
    };

    if frame_count < 2 {
        return default_timestamps();
    }

    // Look for OBD-II PID 0x1F ("Time Since Engine Start" / "Run Time Since Engine Start").
    let runtime_vals = channels.iter().find_map(|ch| {
        let low = ch.label().to_ascii_lowercase();
        let is_runtime = low.contains("time since engine start")
            || low.contains("run time since engine start")
            || low.contains("engine run time");
        if !is_runtime {
            return None;
        }
        match ch.values() {
            crate::channel::ChannelValues::Numeric(vals) => Some(vals.as_slice()),
            crate::channel::ChannelValues::Categorical(_) => None,
        }
    });

    let Some(vals) = runtime_vals else {
        return default_timestamps();
    };

    let mut anchors: Vec<(usize, f64)> = Vec::new();
    for (idx, opt) in vals.iter().enumerate() {
        if let Some(v) = opt.map(f64::from)
            && v.is_finite()
            && v >= 0.0
        {
            if let Some(&(_, prev_s)) = anchors.last()
                && v < prev_s
            {
                // Ignore engine-off reset to 0 near the end of a recording.
                continue;
            }
            anchors.push((idx, v));
        }
    }

    if anchors.len() < 2 {
        return default_timestamps();
    }
    let (first_idx, first_s) = anchors[0];
    let (last_idx, last_s) = anchors[anchors.len() - 1];
    let span_frames = last_idx.saturating_sub(first_idx);
    let span_s = last_s - first_s;
    if span_frames == 0 || span_s <= 0.0 {
        return default_timestamps();
    }

    let mean_step_ms = (span_s * 1_000.0) / (span_frames as f64);
    // Compute median positive per-frame step so multi-minute app pauses do not skew
    // `sample_rate_hz` or leading/trailing extrapolation.
    let mut step_samples: Vec<f64> = Vec::new();
    for pair in anchors.windows(2) {
        let df = pair[1].0.saturating_sub(pair[0].0);
        let dt_ms = (pair[1].1 - pair[0].1) * 1_000.0;
        if df > 0 && dt_ms > 0.0 {
            step_samples.push(dt_ms / (df as f64));
        }
    }
    step_samples.sort_by(f64::total_cmp);
    let nominal_step_ms = if step_samples.is_empty() {
        mean_step_ms
    } else {
        step_samples[step_samples.len() / 2]
    };
    if !(50.0..=30_000.0).contains(&nominal_step_ms) {
        return default_timestamps();
    }

    let origin_ms = (first_s * 1_000.0) - (first_idx as f64 * nominal_step_ms);
    let mut timestamps_ms = Vec::with_capacity(frame_count);
    let mut seg = 0usize;
    let mut prev_ts = 0u32;

    for i in 0..frame_count {
        let raw_ms = if i <= first_idx {
            i as f64 * nominal_step_ms
        } else if i >= last_idx {
            ((last_s * 1_000.0) - origin_ms) + ((i - last_idx) as f64 * nominal_step_ms)
        } else {
            while seg + 1 < anchors.len() && anchors[seg + 1].0 < i {
                seg += 1;
            }
            let (a_idx, a_s) = anchors[seg];
            let (b_idx, b_s) = anchors[seg + 1];
            let frac = if b_idx > a_idx {
                (i - a_idx) as f64 / (b_idx - a_idx) as f64
            } else {
                0.0
            };
            let interp_s = a_s + (b_s - a_s) * frac;
            (interp_s * 1_000.0) - origin_ms
        };
        let clamped = raw_ms.max(0.0).min(f64::from(u32::MAX)).round() as u32;
        let mono = clamped.max(prev_ts);
        prev_ts = mono;
        timestamps_ms.push(mono);
    }

    let hz = (1_000.0 / nominal_step_ms) as f32;
    (timestamps_ms, hz)
}

fn parse_block_header(
    bytes: &[u8],
    offset: usize,
    expected_type: u16,
    context: &'static str,
) -> Result<BlockHeader, TcParseError> {
    if offset >= bytes.len() {
        return Err(TcParseError::InvalidOffset { context, offset });
    }
    let header_end = offset
        .checked_add(BLOCK_HEADER_MIN_LEN)
        .ok_or(TcParseError::InvalidOffset { context, offset })?;
    if header_end > bytes.len() {
        return Err(TcParseError::Truncated { context });
    }

    let header_size = usize::from(read_u16_le(bytes, offset, context)?);
    let block_type = read_u16_le(bytes, offset + 2, context)?;
    let next_offset = read_u32_le(bytes, offset + 4, context)? as usize;
    let payload_len = read_u32_le(bytes, offset + 8, context)? as usize;
    let aux = read_u32_le(bytes, offset + 12, context)?;

    if block_type != expected_type {
        return Err(TcParseError::InvalidBlockType {
            expected: expected_type,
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
        .ok_or(TcParseError::Truncated { context })?;
    if payload_end > bytes.len() {
        return Err(TcParseError::Truncated { context });
    }

    Ok(BlockHeader {
        header_size,
        next_offset,
        payload_len,
        aux,
        payload_start,
        payload_end,
    })
}

fn parse_string_table(bytes: &[u8], offset: usize) -> Result<Vec<Box<str>>, TcParseError> {
    let hdr = parse_block_header(bytes, offset, BLOCK_TYPE_STRING_TABLE, "string table")?;
    let expected_count = hdr.aux as usize;
    let mut table = Vec::with_capacity(expected_count);

    let mut pos = hdr.payload_start;
    let mut idx = 1usize;
    while pos < hdr.payload_end && table.len() < expected_count {
        if pos + 2 > hdr.payload_end {
            return Err(TcParseError::InvalidStringRecord {
                index: idx,
                offset: pos,
            });
        }
        let rec_len = usize::from(read_u16_le(bytes, pos, "string record length")?);
        if rec_len < 2 || pos + rec_len > hdr.payload_end {
            return Err(TcParseError::InvalidStringRecord {
                index: idx,
                offset: pos,
            });
        }
        let raw = &bytes[pos + 2..pos + rec_len];
        let trimmed = trim_trailing_nuls(raw);
        let text = String::from_utf8_lossy(trimmed)
            .into_owned()
            .into_boxed_str();
        table.push(text);
        pos += rec_len;
        idx += 1;
    }

    if table.len() < expected_count {
        return Err(TcParseError::Truncated {
            context: "string table entries",
        });
    }

    Ok(table)
}

fn parse_pid_definitions(
    payload: &[u8],
    channel_count: usize,
    row_bytes: usize,
    strings: &[Box<str>],
) -> Result<(Vec<String>, Vec<Unit>), TcParseError> {
    let mut labels = Vec::with_capacity(channel_count);
    let mut units = Vec::with_capacity(channel_count);

    for ch in 0..channel_count {
        let name_off = ch * 4;
        let name_primary = read_u16_le(payload, name_off, "PID name")?;
        let name_fallback = read_u16_le(payload, name_off + 2, "PID name fallback")?;
        let name_idx = if name_primary != 0 {
            u32::from(name_primary)
        } else {
            u32::from(name_fallback)
        };
        let label = resolve_string(strings, name_idx)?
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(|| format!("channel_{ch}"), ToOwned::to_owned);
        labels.push(label);

        let unit_off = row_bytes + ch * 4;
        let unit_primary = read_u16_le(payload, unit_off, "PID unit")?;
        let unit_fallback = read_u16_le(payload, unit_off + 2, "PID unit fallback")?;
        let unit_idx = if unit_primary != 0 {
            u32::from(unit_primary)
        } else {
            u32::from(unit_fallback)
        };
        let unit = resolve_string(strings, unit_idx)?.map_or(Unit::Dimensionless, Unit::parse);
        units.push(unit);
    }

    Ok((labels, units))
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal columnar builder keeps frame slice, stride, and channel metadata explicit without allocating an intermediate struct"
)]
fn build_channel(
    id: ChannelId,
    label: &str,
    unit: Unit,
    frame_payload: &[u8],
    frame_count: usize,
    row_bytes: usize,
    ch_idx: usize,
    strings: &[Box<str>],
) -> Result<Channel, TcParseError> {
    let mut is_numeric = true;
    for frame in 0..frame_count {
        let cell_off = frame * row_bytes + ch_idx * 4;
        let str_idx = read_u32_le(frame_payload, cell_off, "frame cell")?;
        if let Some(raw) = resolve_string(strings, str_idx)? {
            let trimmed = raw.trim();
            if !trimmed.is_empty() && parse_finite_f32(trimmed).is_none() {
                is_numeric = false;
                break;
            }
        }
    }

    if is_numeric {
        let mut values = Vec::with_capacity(frame_count);
        for frame in 0..frame_count {
            let cell_off = frame * row_bytes + ch_idx * 4;
            let str_idx = read_u32_le(frame_payload, cell_off, "frame cell")?;
            let sample = match resolve_string(strings, str_idx)? {
                Some(raw) => {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        None
                    } else {
                        parse_finite_f32(trimmed)
                    }
                }
                None => None,
            };
            values.push(sample);
        }
        Ok(Channel::numeric(id, label, unit, values))
    } else {
        let mut col = CategoricalColumn::with_capacity(frame_count);
        for frame in 0..frame_count {
            let cell_off = frame * row_bytes + ch_idx * 4;
            let str_idx = read_u32_le(frame_payload, cell_off, "frame cell")?;
            let sample = resolve_string(strings, str_idx)?
                .map(str::trim)
                .filter(|s| !s.is_empty());
            col.push(sample)?;
        }
        Ok(Channel::categorical(id, label, col))
    }
}

fn resolve_string(strings: &[Box<str>], index: u32) -> Result<Option<&str>, TcParseError> {
    if index == 0 {
        return Ok(None);
    }
    let zero_based = (index as usize) - 1;
    strings
        .get(zero_based)
        .map(|s| Some(s.as_ref()))
        .ok_or(TcParseError::StringIndexOutOfBounds {
            index,
            table_len: strings.len(),
        })
}

fn unique_channel_id_in(
    used_ids: &[String],
    label: &str,
    fallback_idx: usize,
) -> Result<ChannelId, ModelError> {
    let mut base = String::with_capacity(label.len());
    for byte in label.bytes() {
        if byte.is_ascii_graphic() || byte == b' ' {
            base.push(char::from(byte));
        }
    }
    let trimmed = base.trim();
    let candidate = if trimmed.is_empty() {
        format!("channel_{fallback_idx}")
    } else {
        trimmed.to_owned()
    };

    if !used_ids.iter().any(|existing| existing == &candidate) {
        return ChannelId::new(&candidate);
    }
    let mut suffix = 2usize;
    loop {
        let disambiguated = format!("{candidate}_{suffix}");
        if !used_ids.iter().any(|existing| existing == &disambiguated) {
            return ChannelId::new(&disambiguated);
        }
        suffix += 1;
    }
}

fn parse_finite_f32(text: &str) -> Option<f32> {
    text.parse::<f32>().ok().filter(|v| v.is_finite())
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
