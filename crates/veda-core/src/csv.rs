//! Streaming CSV parser for generic OBD-II telemetry logs.
//!
//! [`parse_csv`] streams any [`std::io::BufRead`] source line by line into a
//! columnar [`Session`] without buffering a second copy of the file in RAM:
//!
//! - Detects channel labels and canonical [`Unit`] suffixes in `Name (unit)`
//!   and `Name [unit]` header formats using direct string slicing (zero regex).
//! - Recognizes optional elapsed-time columns (such as `Time (s)`, `Time (ms)`,
//!   or `elapsed_ms`) and maps them into `Session::timestamps_ms()`.
//! - Streams each channel into `Vec<Option<f32>>` and promotes a column to an
//!   interned [`CategoricalColumn`] automatically if a non-numeric value appears.
//! - Treats empty cells, `-`, `N/A`, `null`, `NaN`, and ragged short rows as
//!   honest `None` null gaps without panicking.
//!
//! # Examples
//!
//! ```
//! use veda_core::{FrameIndex, Unit, parse_csv_str};
//!
//! fn main() -> Result<(), veda_core::CsvParseError> {
//!     let input = "Time (s),Intake MAP (kPa),Fuel System\n0.0,96.0,OL\n1.5,28.5,CL\n";
//!     let session = parse_csv_str(input)?;
//!     assert_eq!(session.frame_count(), 2);
//!     assert_eq!(session.timestamp_ms(FrameIndex::new(1)), Some(1_500));
//!
//!     let map = session.channel_by_str("Intake MAP");
//!     assert!(map.is_some());
//!     if let Some(ch) = map {
//!         assert_eq!(ch.unit(), &Unit::Kpa);
//!         assert_eq!(ch.numeric_at(FrameIndex::new(1)), Some(28.5));
//!     }
//!     Ok(())
//! }
//! ```

use core::fmt;
use std::io::{self, BufRead, Cursor};

use crate::channel::{CategoricalColumn, Channel, ChannelId};
use crate::error::ModelError;
use crate::session::{Session, SessionMetadata, SourceFormat, VehicleProtocol};
use crate::unit::Unit;

const DEFAULT_FRAME_STEP_MS: u32 = 1_000;

/// Errors returned while streaming or parsing an OBD-II CSV log.
#[derive(Debug)]
pub enum CsvParseError {
    /// Underlying reader I/O failure.
    Io(io::Error),
    /// Input contained no header row.
    EmptyInput,
    /// Header row had no non-timestamp channel columns.
    NoChannels,
    /// A quoted CSV field was never closed before end of line.
    UnterminatedQuote {
        /// 1-based CSV line number.
        line: usize,
    },
    /// A data row contained more columns than the header row.
    TooManyColumns {
        /// 1-based CSV line number.
        line: usize,
        /// Number of columns declared in the header.
        expected: usize,
        /// Number of columns found in this row.
        actual: usize,
    },
    /// Domain model validation failed while constructing the [`Session`].
    Model(ModelError),
}

impl From<io::Error> for CsvParseError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<ModelError> for CsvParseError {
    fn from(value: ModelError) -> Self {
        Self::Model(value)
    }
}

impl fmt::Display for CsvParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "CSV I/O error: {err}"),
            Self::EmptyInput => write!(f, "CSV input is empty"),
            Self::NoChannels => write!(f, "CSV header contains no telemetry channels"),
            Self::UnterminatedQuote { line } => {
                write!(f, "unterminated quoted field on CSV line {line}")
            }
            Self::TooManyColumns {
                line,
                expected,
                actual,
            } => write!(
                f,
                "CSV line {line} has {actual} columns, expected at most {expected}"
            ),
            Self::Model(err) => write!(f, "session model error: {err}"),
        }
    }
}

impl std::error::Error for CsvParseError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            Self::Model(err) => Some(err),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TimeScale {
    Seconds,
    Milliseconds,
}

#[derive(Debug, Clone, Copy)]
struct TimeColumn {
    index: usize,
    scale: TimeScale,
}

#[derive(Debug)]
enum StreamingColumn {
    Numeric(Vec<Option<f32>>),
    Categorical(CategoricalColumn),
}

impl StreamingColumn {
    fn new() -> Self {
        Self::Numeric(Vec::new())
    }

    fn push(&mut self, raw: Option<&str>) -> Result<(), ModelError> {
        let cleaned = raw.map(str::trim).filter(|s| !is_missing_sentinel(s));
        match self {
            Self::Numeric(nums) => match cleaned {
                None => {
                    nums.push(None);
                    Ok(())
                }
                Some(text) => {
                    if let Some(val) = parse_finite_f32(text) {
                        nums.push(Some(val));
                        Ok(())
                    } else {
                        let mut cat = CategoricalColumn::with_capacity(nums.len() + 1);
                        for existing in nums.iter() {
                            match existing {
                                Some(v) => {
                                    let formatted = format!("{v}");
                                    cat.push(Some(&formatted))?;
                                }
                                None => cat.push(None)?,
                            }
                        }
                        cat.push(Some(text))?;
                        *self = Self::Categorical(cat);
                        Ok(())
                    }
                }
            },
            Self::Categorical(cat) => cat.push(cleaned),
        }
    }
}

/// Streams a generic OBD-II CSV log from `reader` into a columnar [`Session`].
///
/// # Errors
///
/// Returns [`CsvParseError`] if reading fails, the input has no header or no
/// telemetry channels, a quoted field is unterminated, or a row has more
/// columns than the header.
pub fn parse_csv<R: BufRead>(mut reader: R) -> Result<Session, CsvParseError> {
    let mut line_buf = String::new();
    let mut line_num = 0usize;

    // Read the first non-empty line as the CSV header.
    let headers = loop {
        line_buf.clear();
        let read = reader.read_line(&mut line_buf)?;
        if read == 0 {
            return Err(CsvParseError::EmptyInput);
        }
        line_num += 1;
        let trimmed = strip_line_ending(&line_buf);
        let stripped = if line_num == 1 {
            trimmed.strip_prefix('\u{feff}').unwrap_or(trimmed)
        } else {
            trimmed
        };
        if stripped.trim().is_empty() {
            continue;
        }
        break parse_csv_row(stripped, line_num)?;
    };

    let header_count = headers.len();
    let mut time_col: Option<TimeColumn> = None;
    let mut col_specs: Vec<(usize, String, Unit)> = Vec::with_capacity(header_count);

    for (idx, raw_header) in headers.iter().enumerate() {
        let (label, unit) = parse_header_label_and_unit(raw_header);
        if time_col.is_none()
            && let Some(scale) = detect_timestamp_column(&label, &unit)
        {
            time_col = Some(TimeColumn { index: idx, scale });
            continue;
        }
        let clean_label = if label.is_empty() {
            format!("channel_{idx}")
        } else {
            label
        };
        col_specs.push((idx, clean_label, unit));
    }

    if col_specs.is_empty() {
        return Err(CsvParseError::NoChannels);
    }

    let mut columns: Vec<StreamingColumn> = (0..col_specs.len())
        .map(|_| StreamingColumn::new())
        .collect();
    let mut timestamps_ms: Vec<u32> = Vec::new();
    let mut first_time_ms: Option<u64> = None;

    loop {
        line_buf.clear();
        let read = reader.read_line(&mut line_buf)?;
        if read == 0 {
            break;
        }
        line_num += 1;
        let stripped = strip_line_ending(&line_buf);
        if stripped.trim().is_empty() {
            continue;
        }

        let fields = parse_csv_row(stripped, line_num)?;
        if fields.len() > header_count {
            return Err(CsvParseError::TooManyColumns {
                line: line_num,
                expected: header_count,
                actual: fields.len(),
            });
        }

        let frame_idx = timestamps_ms.len();
        let ts_ms = parse_row_timestamp(time_col, &fields, frame_idx, &mut first_time_ms);
        timestamps_ms.push(ts_ms);

        for (out_idx, &(src_idx, _, _)) in col_specs.iter().enumerate() {
            let cell = fields.get(src_idx).map(String::as_str);
            columns[out_idx].push(cell)?;
        }
    }

    let metadata = SessionMetadata::new(SourceFormat::Csv, VehicleProtocol::Obd2);
    let mut session = Session::with_channel_capacity(metadata, timestamps_ms, col_specs.len());

    for ((_, label, unit), col) in col_specs.into_iter().zip(columns.into_iter()) {
        let id = unique_channel_id(&session, &label)?;
        let channel = match col {
            StreamingColumn::Numeric(values) => Channel::numeric(id, &label, unit, values),
            StreamingColumn::Categorical(cat) => Channel::categorical(id, &label, cat),
        };
        session.add_channel(channel)?;
    }

    Ok(session)
}

/// Parses an in-memory OBD-II CSV string into a columnar [`Session`].
///
/// # Errors
///
/// Returns [`CsvParseError`] for the same conditions as [`parse_csv`].
pub fn parse_csv_str(input: &str) -> Result<Session, CsvParseError> {
    parse_csv(Cursor::new(input.as_bytes()))
}

fn parse_csv_row(line: &str, line_num: usize) -> Result<Vec<String>, CsvParseError> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut chars = line.chars().peekable();
    let mut in_quotes = false;

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    let _ = chars.next();
                    current.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                current.push(ch);
            }
        } else if ch == ',' {
            fields.push(core::mem::take(&mut current));
        } else if ch == '"' && current.trim().is_empty() {
            current.clear();
            in_quotes = true;
        } else {
            current.push(ch);
        }
    }

    if in_quotes {
        return Err(CsvParseError::UnterminatedQuote { line: line_num });
    }
    fields.push(current);
    Ok(fields)
}

/// Splits a header like `"Intake MAP (kPa)"` or `"Coolant Temp [degC]"` into
/// its label and canonical [`Unit`] without regular expressions.
fn parse_header_label_and_unit(raw: &str) -> (String, Unit) {
    let trimmed = raw.trim();
    if let Some((label, unit_str)) = split_trailing_delimited(trimmed, '(', ')')
        .or_else(|| split_trailing_delimited(trimmed, '[', ']'))
    {
        return (label.to_owned(), Unit::parse(unit_str));
    }
    (trimmed.to_owned(), Unit::Dimensionless)
}

fn split_trailing_delimited(text: &str, open: char, close: char) -> Option<(&str, &str)> {
    let without_close = text.strip_suffix(close)?;
    let open_pos = without_close.rfind(open)?;
    let label = without_close[..open_pos].trim();
    let unit = without_close[open_pos + open.len_utf8()..].trim();
    if label.is_empty() || unit.is_empty() {
        return None;
    }
    Some((label, unit))
}

fn detect_timestamp_column(label: &str, unit: &Unit) -> Option<TimeScale> {
    let lower = label.trim().to_ascii_lowercase();
    let is_time_name = matches!(
        lower.as_str(),
        "time"
            | "timestamp"
            | "elapsed"
            | "elapsed_time"
            | "time_s"
            | "time_sec"
            | "elapsed_s"
            | "time_ms"
            | "elapsed_ms"
            | "device time"
            | "gps time"
    );
    if !is_time_name {
        return None;
    }
    if *unit == Unit::Milliseconds || lower.ends_with("_ms") {
        Some(TimeScale::Milliseconds)
    } else {
        Some(TimeScale::Seconds)
    }
}

fn parse_row_timestamp(
    time_col: Option<TimeColumn>,
    fields: &[String],
    frame_idx: usize,
    first_time_ms: &mut Option<u64>,
) -> u32 {
    let fallback =
        u32::try_from(frame_idx.saturating_mul(DEFAULT_FRAME_STEP_MS as usize)).unwrap_or(u32::MAX);
    let Some(tc) = time_col else {
        return fallback;
    };
    let Some(raw) = fields.get(tc.index).map(|s| s.trim()) else {
        return fallback;
    };
    if raw.is_empty() {
        return fallback;
    }
    let Ok(val) = raw.parse::<f64>() else {
        return fallback;
    };
    if !val.is_finite() || val < 0.0 {
        return fallback;
    }

    let raw_ms_f = match tc.scale {
        TimeScale::Seconds => (val * 1_000.0).round(),
        TimeScale::Milliseconds => val.round(),
    };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "raw_ms_f is verified finite and non-negative above"
    )]
    let abs_ms = raw_ms_f as u64;
    let origin = *first_time_ms.get_or_insert(abs_ms);
    let elapsed = abs_ms.saturating_sub(origin);
    u32::try_from(elapsed).unwrap_or(u32::MAX)
}

fn is_missing_sentinel(text: &str) -> bool {
    text.is_empty()
        || text == "-"
        || text.eq_ignore_ascii_case("n/a")
        || text.eq_ignore_ascii_case("na")
        || text.eq_ignore_ascii_case("null")
        || text.eq_ignore_ascii_case("nan")
}

fn parse_finite_f32(text: &str) -> Option<f32> {
    text.parse::<f32>().ok().filter(|v| v.is_finite())
}

fn strip_line_ending(line: &str) -> &str {
    let without_lf = line.strip_suffix('\n').unwrap_or(line);
    without_lf.strip_suffix('\r').unwrap_or(without_lf)
}

fn unique_channel_id(session: &Session, label: &str) -> Result<ChannelId, ModelError> {
    let mut base = String::with_capacity(label.len());
    for byte in label.bytes() {
        if byte.is_ascii_graphic() || byte == b' ' {
            base.push(char::from(byte));
        }
    }
    let trimmed = base.trim();
    let candidate = if trimmed.is_empty() {
        format!("channel_{}", session.channels().len())
    } else {
        trimmed.to_owned()
    };

    if session.channel_by_str(&candidate).is_none() {
        return ChannelId::new(&candidate);
    }
    let mut suffix = 2usize;
    loop {
        let disambiguated = format!("{candidate}_{suffix}");
        if session.channel_by_str(&disambiguated).is_none() {
            return ChannelId::new(&disambiguated);
        }
        suffix += 1;
    }
}
