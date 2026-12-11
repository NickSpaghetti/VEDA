//! Streaming RFC 8259 JSON exporter for VEDA [`Session`] data.
//!
//! [`export_json`] streams structured session metadata, timestamps, columnar
//! channels, diagnostic fault codes, and discrete point measurements directly
//! to any [`std::io::Write`] sink without building an intermediate JSON DOM.
//!
//! # Examples
//!
//! ```
//! use veda_core::{
//!     Channel, ChannelId, Session, SessionMetadata, SourceFormat, Unit, VehicleProtocol,
//!     export_json_string,
//! };
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let meta = SessionMetadata::new(SourceFormat::Csv, VehicleProtocol::Obd2);
//!     let mut session = Session::new(meta, vec![0, 1_000]);
//!     session.add_channel(Channel::numeric(
//!         ChannelId::new("rpm")?,
//!         "Engine RPM",
//!         Unit::Rpm,
//!         vec![None, Some(800.0)],
//!     ))?;
//!
//!     let json = export_json_string(&session)?;
//!     assert!(json.contains("\"frame_count\":2"));
//!     assert!(json.contains("\"values\":[null,800]"));
//!     Ok(())
//! }
//! ```

use std::io::{self, Write};

use crate::channel::ChannelValues;
use crate::frame::FrameIndex;
use crate::session::Session;

/// Streams `session` as structured RFC 8259 JSON to `writer`.
///
/// # Errors
///
/// Returns [`io::Error`] if writing to `writer` fails.
pub fn export_json<W: Write>(session: &Session, mut writer: W) -> io::Result<()> {
    let meta = session.metadata();
    writer.write_all(b"{\"metadata\":{\"source_format\":")?;
    write_json_str(&mut writer, &meta.source_format.to_string())?;
    writer.write_all(b",\"protocol\":")?;
    write_json_str(&mut writer, &meta.protocol.to_string())?;
    write!(
        writer,
        ",\"sanitized\":{},\"recorded_at_unix_s\":",
        meta.sanitized
    )?;
    match meta.recorded_at_unix_s {
        Some(ts) => write!(writer, "{ts}")?,
        None => writer.write_all(b"null")?,
    }
    writer.write_all(b",\"sample_rate_hz\":")?;
    match meta.sample_rate_hz.filter(|v| v.is_finite()) {
        Some(hz) => write!(writer, "{hz}")?,
        None => writer.write_all(b"null")?,
    }
    writer.write_all(b",\"notes\":")?;
    match meta.notes.as_deref() {
        Some(notes) => write_json_str(&mut writer, notes)?,
        None => writer.write_all(b"null")?,
    }
    write!(
        writer,
        "}},\"frame_count\":{},\"timestamps_ms\":[",
        session.frame_count()
    )?;

    for (idx, ts) in session.timestamps_ms().iter().enumerate() {
        if idx > 0 {
            writer.write_all(b",")?;
        }
        write!(writer, "{ts}")?;
    }

    writer.write_all(b"],\"channels\":[")?;
    write_channels_json(&mut writer, session)?;
    writer.write_all(b"],\"faults\":[")?;
    write_faults_json(&mut writer, session)?;
    writer.write_all(b"],\"point_measurements\":[")?;
    write_point_measurements_json(&mut writer, session)?;
    writer.write_all(b"]}")
}

fn write_channels_json<W: Write>(writer: &mut W, session: &Session) -> io::Result<()> {
    for (ch_idx, ch) in session.channels().iter().enumerate() {
        if ch_idx > 0 {
            writer.write_all(b",")?;
        }
        writer.write_all(b"{\"id\":")?;
        write_json_str(writer, ch.id().as_str())?;
        writer.write_all(b",\"label\":")?;
        write_json_str(writer, ch.label())?;
        writer.write_all(b",\"unit\":")?;
        write_json_str(writer, ch.unit().as_str())?;
        match ch.values() {
            ChannelValues::Numeric(vals) => {
                writer.write_all(b",\"kind\":\"numeric\",\"values\":[")?;
                for (i, sample) in vals.iter().enumerate() {
                    if i > 0 {
                        writer.write_all(b",")?;
                    }
                    match sample.filter(|v| v.is_finite()) {
                        Some(v) => write!(writer, "{v}")?,
                        None => writer.write_all(b"null")?,
                    }
                }
                writer.write_all(b"]}")?;
            }
            ChannelValues::Categorical(cat) => {
                writer.write_all(b",\"kind\":\"categorical\",\"values\":[")?;
                for i in 0..cat.len() {
                    if i > 0 {
                        writer.write_all(b",")?;
                    }
                    match cat.get(FrameIndex::new(i)) {
                        Some(label) => write_json_str(writer, label)?,
                        None => writer.write_all(b"null")?,
                    }
                }
                writer.write_all(b"]}")?;
            }
        }
    }
    Ok(())
}

fn write_faults_json<W: Write>(writer: &mut W, session: &Session) -> io::Result<()> {
    for (idx, fault) in session.faults().iter().enumerate() {
        if idx > 0 {
            writer.write_all(b",")?;
        }
        writer.write_all(b"{\"system\":")?;
        write_json_str(writer, &fault.system().to_string())?;
        writer.write_all(b",\"code\":")?;
        write_json_str(writer, fault.code())?;
        writer.write_all(b",\"status\":")?;
        write_json_str(writer, &fault.status().to_string())?;
        writer.write_all(b",\"description\":")?;
        match fault.description() {
            Some(desc) => write_json_str(writer, desc)?,
            None => writer.write_all(b"null")?,
        }
        writer.write_all(b"}")?;
    }
    Ok(())
}

fn write_point_measurements_json<W: Write>(writer: &mut W, session: &Session) -> io::Result<()> {
    for (idx, pm) in session.point_measurements().iter().enumerate() {
        if idx > 0 {
            writer.write_all(b",")?;
        }
        writer.write_all(b"{\"label\":")?;
        write_json_str(writer, pm.label())?;
        writer.write_all(b",\"value\":")?;
        if pm.value().is_finite() {
            write!(writer, "{}", pm.value())?;
        } else {
            writer.write_all(b"null")?;
        }
        writer.write_all(b",\"unit\":")?;
        write_json_str(writer, pm.unit().as_str())?;
        writer.write_all(b",\"note\":")?;
        match pm.note() {
            Some(note) => write_json_str(writer, note)?,
            None => writer.write_all(b"null")?,
        }
        writer.write_all(b"}")?;
    }
    Ok(())
}

/// Serializes `session` into an in-memory JSON string.
///
/// # Errors
///
/// Returns [`io::Error`] if writing to the buffer fails.
pub fn export_json_string(session: &Session) -> io::Result<String> {
    let mut out = Vec::new();
    export_json(session, &mut out)?;
    String::from_utf8(out).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

fn write_json_str<W: Write>(writer: &mut W, text: &str) -> io::Result<()> {
    writer.write_all(b"\"")?;
    for ch in text.chars() {
        match ch {
            '"' => writer.write_all(b"\\\"")?,
            '\\' => writer.write_all(b"\\\\")?,
            '\u{08}' => writer.write_all(b"\\b")?,
            '\u{0c}' => writer.write_all(b"\\f")?,
            '\n' => writer.write_all(b"\\n")?,
            '\r' => writer.write_all(b"\\r")?,
            '\t' => writer.write_all(b"\\t")?,
            c if (c as u32) < 0x20 => write!(writer, "\\u{:04x}", c as u32)?,
            c => {
                let mut buf = [0u8; 4];
                writer.write_all(c.encode_utf8(&mut buf).as_bytes())?;
            }
        }
    }
    writer.write_all(b"\"")
}
