//! Streaming CSV exporter compatible with Datazap and `MegaLogViewer`.
//!
//! [`export_csv`] writes a [`Session`] row by row to any [`std::io::Write`]
//! sink without allocating a duplicate copy of the dataset in RAM:
//!
//! - Column 0 is `Time (s)` formatted to millisecond precision (`0.000`).
//! - Remaining columns use `Label (unit)` headers when a physical unit is
//!   present, or `Label` for dimensionless channels.
//! - Missing (`None`) samples serialize as empty cells so null gaps remain
//!   honest across round trips.
//!
//! # Examples
//!
//! ```
//! use veda_core::{
//!     Channel, ChannelId, Session, SessionMetadata, SourceFormat, Unit, VehicleProtocol,
//!     export_csv_string,
//! };
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let meta = SessionMetadata::new(SourceFormat::Tc, VehicleProtocol::Obd2);
//!     let mut session = Session::new(meta, vec![0, 1_500]);
//!     session.add_channel(Channel::numeric(
//!         ChannelId::new("map_kpa")?,
//!         "Intake MAP",
//!         Unit::Kpa,
//!         vec![Some(96.0), Some(28.5)],
//!     ))?;
//!
//!     let csv = export_csv_string(&session)?;
//!     assert!(csv.starts_with("Time (s),Intake MAP (kPa)\n0.000,96\n1.500,28.5\n"));
//!     Ok(())
//! }
//! ```

use std::io::{self, Write};

use crate::channel::ChannelValues;
use crate::frame::FrameIndex;
use crate::session::Session;
use crate::unit::Unit;

/// Streams `session` as RFC 4180 CSV to `writer`.
///
/// # Errors
///
/// Returns [`io::Error`] if writing to `writer` fails.
pub fn export_csv<W: Write>(session: &Session, mut writer: W) -> io::Result<()> {
    writer.write_all(b"Time (s)")?;
    for ch in session.channels() {
        writer.write_all(b",")?;
        if *ch.unit() == Unit::Dimensionless {
            write_csv_field(&mut writer, ch.label())?;
        } else {
            let header = format!("{} ({})", ch.label(), ch.unit());
            write_csv_field(&mut writer, &header)?;
        }
    }
    writer.write_all(b"\n")?;

    for frame_idx in 0..session.frame_count() {
        let frame = FrameIndex::new(frame_idx);
        let ts_ms = session.timestamp_ms(frame).unwrap_or(0);
        write!(writer, "{}.{:03}", ts_ms / 1_000, ts_ms % 1_000)?;

        for ch in session.channels() {
            writer.write_all(b",")?;
            match ch.values() {
                ChannelValues::Numeric(vals) => {
                    if let Some(Some(v)) = vals.get(frame_idx)
                        && v.is_finite()
                    {
                        write!(writer, "{v}")?;
                    }
                }
                ChannelValues::Categorical(cat) => {
                    if let Some(label) = cat.get(frame) {
                        write_csv_field(&mut writer, label)?;
                    }
                }
            }
        }
        writer.write_all(b"\n")?;
    }

    Ok(())
}

/// Serializes `session` into an in-memory CSV string.
///
/// # Errors
///
/// Returns [`io::Error`] if writing to the buffer fails.
pub fn export_csv_string(session: &Session) -> io::Result<String> {
    let mut out = Vec::new();
    export_csv(session, &mut out)?;
    String::from_utf8(out).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

fn write_csv_field<W: Write>(writer: &mut W, text: &str) -> io::Result<()> {
    let needs_quotes = text
        .bytes()
        .any(|b| matches!(b, b',' | b'"' | b'\n' | b'\r'));
    if !needs_quotes {
        return writer.write_all(text.as_bytes());
    }
    writer.write_all(b"\"")?;
    for ch in text.chars() {
        if ch == '"' {
            writer.write_all(b"\"\"")?;
        } else {
            let mut buf = [0u8; 4];
            writer.write_all(ch.encode_utf8(&mut buf).as_bytes())?;
        }
    }
    writer.write_all(b"\"")
}
