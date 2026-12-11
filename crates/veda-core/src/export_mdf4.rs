//! Isolated ASAM MDF4 (`.mf4`) exporter adapter wrapping `mdf4-rs`.
//!
//! All `mdf4-rs` types and errors are confined to this module so the rest of
//! `veda-core` stays decoupled from third-party MDF4 internals:
//!
//! - Writes a master `time` channel (`f64`, seconds, `DataType::FloatLE`).
//! - Writes numeric channels as 32-bit IEEE floats (`NaN` for `None` gaps)
//!   with canonical unit metadata.
//! - Writes categorical channels as 16-bit unsigned dictionary indices paired
//!   with native ASAM MDF4 value-to-text conversion blocks (`0` = missing).

use core::fmt;
use std::io::{self, Write};

use mdf4_rs::{DataType, DecodedValue, MdfWriter};

use crate::channel::ChannelValues;
use crate::frame::FrameIndex;
use crate::session::Session;
use crate::unit::Unit;

/// Errors returned while exporting a [`Session`] to ASAM MDF4 (`.mf4`).
#[derive(Debug)]
pub enum Mdf4ExportError {
    /// Underlying `mdf4-rs` serialization failure.
    Mdf4(Box<str>),
    /// Output writer I/O failure.
    Io(io::Error),
}

impl From<mdf4_rs::Error> for Mdf4ExportError {
    fn from(value: mdf4_rs::Error) -> Self {
        Self::Mdf4(value.to_string().into_boxed_str())
    }
}

impl From<io::Error> for Mdf4ExportError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

impl fmt::Display for Mdf4ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Mdf4(msg) => write!(f, "MDF4 export error: {msg}"),
            Self::Io(err) => write!(f, "MDF4 I/O error: {err}"),
        }
    }
}

impl std::error::Error for Mdf4ExportError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Mdf4(_) => None,
            Self::Io(err) => Some(err),
        }
    }
}

/// Exports `session` to an in-memory ASAM MDF4 (`.mf4`) byte buffer.
///
/// # Errors
///
/// Returns [`Mdf4ExportError`] if MDF4 block serialization fails.
pub fn export_mdf4(session: &Session) -> Result<Vec<u8>, Mdf4ExportError> {
    let mut writer = MdfWriter::in_memory();
    writer.init_mdf_file()?;

    let group_id = writer.add_channel_group(None, |_| {})?;
    writer.set_channel_group_name(&group_id, "VEDA Telemetry")?;

    // Master time channel (f64 seconds).
    let time_cn = writer.add_channel(&group_id, None, |ch| {
        ch.data_type = DataType::FloatLE;
        ch.name = Some("time".into());
        ch.bit_count = 64;
    })?;
    writer.set_time_channel(&time_cn)?;
    writer.set_channel_unit(&time_cn, "s")?;

    let mut prev_cn = time_cn;
    for ch in session.channels() {
        let channel_id = match ch.values() {
            ChannelValues::Numeric(_) => {
                let id = writer.add_channel(&group_id, Some(&prev_cn), |c| {
                    c.data_type = DataType::FloatLE;
                    c.name = Some(ch.label().into());
                    c.bit_count = 32;
                })?;
                if *ch.unit() != Unit::Dimensionless {
                    writer.set_channel_unit(&id, ch.unit().as_str())?;
                }
                id
            }
            ChannelValues::Categorical(cat) => {
                let id = writer.add_channel(&group_id, Some(&prev_cn), |c| {
                    c.data_type = DataType::UnsignedIntegerLE;
                    c.name = Some(ch.label().into());
                    c.bit_count = 16;
                })?;
                if !cat.dictionary().is_empty() {
                    let mapping: Vec<(i64, &str)> = cat
                        .dictionary()
                        .iter()
                        .enumerate()
                        .map(|(idx, s)| {
                            let code = i64::try_from(idx + 1).unwrap_or(i64::MAX);
                            (code, s.as_ref())
                        })
                        .collect();
                    let _ = writer.add_value_to_text_conversion(&mapping, "", Some(&id))?;
                }
                id
            }
        };
        prev_cn = channel_id;
    }

    writer.start_data_block_for_cg(&group_id, 0)?;

    let mut record = Vec::with_capacity(1 + session.channels().len());
    for frame_idx in 0..session.frame_count() {
        record.clear();
        let frame = FrameIndex::new(frame_idx);
        let ts_s = f64::from(session.timestamp_ms(frame).unwrap_or(0)) / 1_000.0;
        record.push(DecodedValue::Float(ts_s));

        for ch in session.channels() {
            match ch.values() {
                ChannelValues::Numeric(vals) => {
                    let val = vals
                        .get(frame_idx)
                        .and_then(|opt| *opt)
                        .filter(|v| v.is_finite())
                        .map_or(f64::NAN, f64::from);
                    record.push(DecodedValue::Float(val));
                }
                ChannelValues::Categorical(cat) => {
                    let code = cat
                        .indices()
                        .get(frame_idx)
                        .and_then(|opt| *opt)
                        .map_or(0u64, |idx| u64::from(idx) + 1);
                    record.push(DecodedValue::UnsignedInteger(code));
                }
            }
        }
        writer.write_record(&group_id, &record)?;
    }

    writer.finish_data_block(&group_id)?;
    writer.finalize()?;

    Ok(writer.into_inner().into_inner())
}

/// Exports `session` as ASAM MDF4 (`.mf4`) bytes into `writer`.
///
/// # Errors
///
/// Returns [`Mdf4ExportError`] if MDF4 serialization or writing fails.
pub fn export_mdf4_to_writer<W: Write>(
    session: &Session,
    mut writer: W,
) -> Result<(), Mdf4ExportError> {
    let bytes = export_mdf4(session)?;
    writer.write_all(&bytes)?;
    Ok(())
}
