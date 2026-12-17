//! Protocol-agnostic diagnostic `Session` container and point measurements.
//!
//! A [`Session`] is the canonical in-memory representation produced by every
//! VEDA parser and consumed by every exporter, deterministic analyzer, and
//! report validator. It supports OBD-II logs, pre-OBD-II blink codes,
//! standalone ECU logs, and manual bench measurements through one schema.
//!
//! # Invariants
//!
//! - Every [`Channel`] added via [`Session::add_channel`] must have a length
//!   equal to [`Session::frame_count`].
//! - Channel identifiers within a session are unique.

use core::fmt;

use crate::channel::{Channel, ChannelId};
use crate::error::ModelError;
use crate::fault::FaultCode;
use crate::frame::FrameIndex;
use crate::unit::Unit;

/// Originating file or capture format for a telemetry session.
#[derive(Debug, Default, Clone, PartialEq, Eq, Hash)]
pub enum SourceFormat {
    /// Proprietary `.TC` scanner log container.
    Tc,
    /// Open comma-separated values log.
    Csv,
    /// ASAM MDF4 automotive measurement file with `.mf4` extension.
    Mdf4,
    /// `TunerStudio` and `MegaSquirt` log in `.msl` or `.mlg` format.
    TunerStudio,
    /// Live capture from an OBD adapter.
    LiveObd,
    /// Guided manual or bench measurement session.
    #[default]
    Manual,
    /// Another format identified by name.
    Other(Box<str>),
}

impl SourceFormat {
    /// Returns the canonical lowercase wire identifier for this format.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Tc => "tc",
            Self::Csv => "csv",
            Self::Mdf4 => "mdf4",
            Self::TunerStudio => "tunerstudio",
            Self::LiveObd => "live-obd",
            Self::Manual => "manual",
            Self::Other(name) => name,
        }
    }

    /// Parses a known case-insensitive wire identifier into a [`SourceFormat`].
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "tc" => Some(Self::Tc),
            "csv" => Some(Self::Csv),
            "mdf4" | "mf4" => Some(Self::Mdf4),
            "tunerstudio" => Some(Self::TunerStudio),
            "live-obd" => Some(Self::LiveObd),
            "manual" => Some(Self::Manual),
            _ => None,
        }
    }

    /// Infers [`SourceFormat::Tc`], [`SourceFormat::Csv`], or [`SourceFormat::Mdf4`] from a filename extension.
    #[must_use]
    pub fn from_filename(filename: &str) -> Option<Self> {
        let ext = std::path::Path::new(filename).extension()?.to_str()?;
        Self::parse(ext)
    }
}

impl fmt::Display for SourceFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Open-standard export format supported across CLI, MCP, and Web.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExportFormat {
    /// Standard comma-separated values `.csv` export.
    #[default]
    Csv,
    /// Structured VEDA `.json` document export.
    Json,
    /// ASAM MDF4 `.mf4` binary measurement container.
    Mf4,
}

impl ExportFormat {
    /// Canonical lowercase format identifier: `"csv"`, `"json"`, or `"mf4"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Json => "json",
            Self::Mf4 => "mf4",
        }
    }

    /// Parses a case-insensitive export format identifier.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "csv" => Some(Self::Csv),
            "json" => Some(Self::Json),
            "mf4" | "mdf4" => Some(Self::Mf4),
            _ => None,
        }
    }

    /// HTTP `Content-Type` header value for this export format.
    #[must_use]
    pub const fn content_type(self) -> &'static str {
        match self {
            Self::Csv => "text/csv; charset=utf-8",
            Self::Json => "application/json; charset=utf-8",
            Self::Mf4 => "application/octet-stream",
        }
    }
}

impl fmt::Display for ExportFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Vehicle diagnostic protocol used to capture a session.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VehicleProtocol {
    /// Standard OBD-II over CAN, ISO 9141, KWP2000, or J1850.
    Obd2,
    /// Pre-OBD-II blink codes or vendor serial telemetry.
    Obd1,
    /// Aftermarket standalone ECU telemetry.
    StandaloneEcu,
    /// Manual gauges, multimeter, or bench measurements without ECU telemetry.
    Manual,
    /// Protocol was not specified in the source log.
    #[default]
    Unknown,
}

impl fmt::Display for VehicleProtocol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Obd2 => f.write_str("OBD-II"),
            Self::Obd1 => f.write_str("OBD-I"),
            Self::StandaloneEcu => f.write_str("Standalone ECU"),
            Self::Manual => f.write_str("Manual"),
            Self::Unknown => f.write_str("Unknown"),
        }
    }
}

/// Session-level provenance and sanitization metadata.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct SessionMetadata {
    /// Source file or capture format.
    pub source_format: SourceFormat,
    /// Vehicle diagnostic protocol.
    pub protocol: VehicleProtocol,
    /// Whether identifying metadata such as VIN and adapter serials has been stripped.
    pub sanitized: bool,
    /// Optional Unix timestamp in seconds when the session was recorded.
    pub recorded_at_unix_s: Option<i64>,
    /// Optional nominal sample rate in Hertz.
    pub sample_rate_hz: Option<f32>,
    /// Optional free-form session note.
    pub notes: Option<Box<str>>,
}

impl SessionMetadata {
    /// Creates metadata for a session with `source_format` and `protocol`.
    #[must_use]
    pub const fn new(source_format: SourceFormat, protocol: VehicleProtocol) -> Self {
        Self {
            source_format,
            protocol,
            sanitized: false,
            recorded_at_unix_s: None,
            sample_rate_hz: None,
            notes: None,
        }
    }
}

/// A discrete bench, gauge, or manual inspection measurement.
///
/// Supports pre-OBD-II and hybrid diagnostics such as cylinder compression,
/// mechanical fuel pressure, smoke tests, or battery voltage checks.
///
/// # Examples
///
/// ```
/// use veda_core::{ModelError, PointMeasurement, Unit};
///
/// fn main() -> Result<(), ModelError> {
///     let reading = PointMeasurement::new("Battery voltage", 12.6, Unit::Volts)?
///         .with_note("Measured at battery posts");
///     assert_eq!(reading.value(), 12.6);
///     Ok(())
/// }
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct PointMeasurement {
    label: Box<str>,
    value: f32,
    unit: Unit,
    note: Option<Box<str>>,
}

impl PointMeasurement {
    /// Creates a validated point measurement.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::EmptyMeasurementLabel`] when `label` is empty after trimming.
    pub fn new(label: &str, value: f32, unit: Unit) -> Result<Self, ModelError> {
        let trimmed = label.trim();
        if trimmed.is_empty() {
            return Err(ModelError::EmptyMeasurementLabel);
        }
        Ok(Self {
            label: trimmed.into(),
            value,
            unit,
            note: None,
        })
    }

    /// Attaches an optional inspection note.
    #[must_use]
    pub fn with_note(mut self, note: &str) -> Self {
        let trimmed = note.trim();
        if !trimmed.is_empty() {
            self.note = Some(trimmed.into());
        }
        self
    }

    /// Returns the measurement label.
    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Returns the numeric reading.
    #[must_use]
    pub const fn value(&self) -> f32 {
        self.value
    }

    /// Returns the canonical physical unit.
    #[must_use]
    pub const fn unit(&self) -> &Unit {
        &self.unit
    }

    /// Returns the optional note.
    #[must_use]
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }
}

/// Protocol-agnostic diagnostic session with columnar channel storage.
///
/// Every channel stored in a `Session` is guaranteed to have the same frame
/// count as `timestamps_ms` and a unique [`ChannelId`].
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    metadata: SessionMetadata,
    timestamps_ms: Vec<u32>,
    channels: Vec<Channel>,
    faults: Vec<FaultCode>,
    point_measurements: Vec<PointMeasurement>,
}

impl Session {
    /// Creates a new session with `metadata` and per-frame elapsed timestamps.
    #[must_use]
    pub const fn new(metadata: SessionMetadata, timestamps_ms: Vec<u32>) -> Self {
        Self {
            metadata,
            timestamps_ms,
            channels: Vec::new(),
            faults: Vec::new(),
            point_measurements: Vec::new(),
        }
    }

    /// Creates a new session with pre-allocated channel capacity.
    #[must_use]
    pub fn with_channel_capacity(
        metadata: SessionMetadata,
        timestamps_ms: Vec<u32>,
        channel_capacity: usize,
    ) -> Self {
        Self {
            metadata,
            timestamps_ms,
            channels: Vec::with_capacity(channel_capacity),
            faults: Vec::new(),
            point_measurements: Vec::new(),
        }
    }

    /// Returns the session metadata.
    #[must_use]
    pub const fn metadata(&self) -> &SessionMetadata {
        &self.metadata
    }

    /// Returns mutable access to the session metadata.
    #[must_use]
    pub const fn metadata_mut(&mut self) -> &mut SessionMetadata {
        &mut self.metadata
    }

    /// Returns the number of telemetry frames in this session.
    #[must_use]
    pub fn frame_count(&self) -> usize {
        self.timestamps_ms.len()
    }

    /// Returns the elapsed millisecond timestamps for every frame.
    #[must_use]
    pub fn timestamps_ms(&self) -> &[u32] {
        &self.timestamps_ms
    }

    /// Returns the elapsed millisecond timestamp for `frame`, if in bounds.
    #[must_use]
    pub fn timestamp_ms(&self, frame: FrameIndex) -> Option<u32> {
        self.timestamps_ms.get(frame.as_usize()).copied()
    }

    /// Returns all columnar channels in insertion order.
    #[must_use]
    pub fn channels(&self) -> &[Channel] {
        &self.channels
    }

    /// Looks up a channel by canonical [`ChannelId`].
    #[must_use]
    pub fn channel(&self, id: &ChannelId) -> Option<&Channel> {
        self.channels.iter().find(|c| c.id() == id)
    }

    /// Looks up a channel by its string identifier.
    #[must_use]
    pub fn channel_by_str(&self, id: &str) -> Option<&Channel> {
        self.channels.iter().find(|c| c.id().as_str() == id)
    }

    /// Adds a columnar channel to the session.
    ///
    /// Verifies that `channel.len()` equals [`Self::frame_count`] and that no
    /// channel with the same [`ChannelId`] already exists.
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::FrameCountMismatch`] if `channel.len() != self.frame_count()`,
    /// or [`ModelError::DuplicateChannel`] if a channel with the same [`ChannelId`] already exists.
    pub fn add_channel(&mut self, channel: Channel) -> Result<(), ModelError> {
        let expected = self.frame_count();
        let actual = channel.len();
        if actual != expected {
            return Err(ModelError::FrameCountMismatch {
                channel: channel.id().as_str().into(),
                expected,
                actual,
            });
        }
        if self.channels.iter().any(|c| c.id() == channel.id()) {
            return Err(ModelError::DuplicateChannel {
                channel: channel.id().as_str().into(),
            });
        }
        self.channels.push(channel);
        Ok(())
    }

    /// Returns all recorded diagnostic fault codes.
    #[must_use]
    pub fn faults(&self) -> &[FaultCode] {
        &self.faults
    }

    /// Records a diagnostic fault code on this session.
    pub fn add_fault(&mut self, fault: FaultCode) {
        self.faults.push(fault);
    }

    /// Returns all discrete bench or manual point measurements.
    #[must_use]
    pub fn point_measurements(&self) -> &[PointMeasurement] {
        &self.point_measurements
    }

    /// Adds a discrete point measurement to this session.
    pub fn add_point_measurement(&mut self, measurement: PointMeasurement) {
        self.point_measurements.push(measurement);
    }
}
