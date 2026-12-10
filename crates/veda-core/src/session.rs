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
    /// ASAM MDF4 (`.mf4`) automotive measurement file.
    Mdf4,
    /// `TunerStudio` and `MegaSquirt` log (`.msl` or `.mlg`).
    TunerStudio,
    /// Live capture from an OBD adapter.
    LiveObd,
    /// Guided manual or bench measurement session.
    #[default]
    Manual,
    /// Another format identified by name.
    Other(Box<str>),
}

impl fmt::Display for SourceFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tc => f.write_str("tc"),
            Self::Csv => f.write_str("csv"),
            Self::Mdf4 => f.write_str("mdf4"),
            Self::TunerStudio => f.write_str("tunerstudio"),
            Self::LiveObd => f.write_str("live-obd"),
            Self::Manual => f.write_str("manual"),
            Self::Other(name) => f.write_str(name),
        }
    }
}

/// Vehicle diagnostic protocol used to capture a session.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VehicleProtocol {
    /// Standard OBD-II (CAN, ISO 9141, KWP2000, J1850).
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
    /// Whether identifying metadata (VIN, adapter serials) has been stripped.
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
