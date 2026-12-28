#![forbid(unsafe_code)]

//! Core telemetry domain model and diagnostic engine for VEDA.
//!
//! `veda-core` provides the protocol-agnostic [`Session`] model, columnar
//! channel storage, strong domain newtypes, and typed errors shared by the
//! CLI, terminal UI, MCP server, and web application.
//!
//! # Architecture
//!
//! - [`frame`] defines [`FrameIndex`] and validated inclusive [`FrameRange`] windows.
//! - [`mod@unit`] defines canonical physical [`Unit`] values parsed without regex.
//! - [`fault`] defines [`FaultCode`], [`FaultSystem`], and [`FaultStatus`] across
//!   OBD-II, OBD-I blink, and OEM protocols.
//! - [`channel`] stores time-series data in a `Struct-of-Arrays` layout via
//!   [`ChannelId`], [`Channel`], [`ChannelValues`], and [`CategoricalColumn`]
//!   to keep peak heap memory low on constrained hardware.
//! - [`session`] ties metadata, timestamps, channels, faults, and
//!   [`PointMeasurement`] values into a validated [`Session`].
//! - [`tc`] parses `ThinkCar` and Launch `.TC` `LSX8` and `LSX9` binary logs.
//! - [`tc_sanitize`] scrubs identifying metadata in `.TC` recordings in place.
//! - [`csv`] streams generic OBD-II CSV logs into columnar [`Session`] values.
//! - [`mod@export_csv`], [`mod@export_json`], and [`mod@export_mdf4`] export any
//!   [`Session`] to open standards including CSV, JSON, and ASAM MDF4.
//! - [`report`] defines the versioned [`DiagnosticReport`] open data contract.
//! - [`analysis`] computes deterministic KOEO parity, Closed-Loop fuel-trim
//!   bins, peak boost and FRP, and EVAP purge splits.
//! - [`lttb`] provides linear-time Largest-Triangle-Three-Buckets chart downsampling.
//! - [`validate`] enforces deterministic report guardrails against raw telemetry.
//! - [`error`] exposes [`ModelError`] for all fallible domain operations.
//!
//! # Guarantees
//!
//! - Zero `unsafe` code, enforced by `#![forbid(unsafe_code)]`.
//! - Zero regular expressions in parsing or validation.
//! - Every [`Channel`] in a [`Session`] has a unique [`ChannelId`] and matches
//!   `Session::frame_count()`.
//!
//! # Examples
//!
//! ```
//! use veda_core::{
//!     Channel, ChannelId, FrameIndex, ModelError, Session, SessionMetadata, SourceFormat, Unit,
//!     VehicleProtocol,
//! };
//!
//! fn main() -> Result<(), ModelError> {
//!     let meta = SessionMetadata::new(SourceFormat::Csv, VehicleProtocol::Obd2);
//!     let mut session = Session::new(meta, vec![0, 1_000, 2_000]);
//!
//!     let map_id = ChannelId::new("map_kpa")?;
//!     let map = Channel::numeric(
//!         map_id.clone(),
//!         "Intake MAP",
//!         Unit::Kpa,
//!         vec![None, Some(96.0), Some(28.0)],
//!     );
//!     session.add_channel(map)?;
//!
//!     let reading = session
//!         .channel(&map_id)
//!         .and_then(|ch| ch.numeric_at(FrameIndex::new(1)));
//!     assert_eq!(reading, Some(96.0));
//!     Ok(())
//! }
//! ```

pub mod analysis;
pub mod build_profile;
pub mod channel;
pub mod contracts;
pub mod csv;
pub mod data_pack;
pub mod dtc;
pub mod error;
pub mod export_csv;
pub mod export_json;
pub mod export_mdf4;
pub mod fault;
pub mod frame;
pub mod glossary;
pub mod health;
pub mod inspect;
pub mod locator;
pub mod lttb;
pub mod modules;
pub mod obdb;
pub mod plugin;
pub mod plugin_ui;
pub mod report;
pub mod schematics;
pub mod session;
pub mod tc;
pub mod tc_sanitize;
pub mod unit;
pub mod validate;
pub mod vin;
pub mod wasm_runtime;

#[doc(inline)]
pub use analysis::{
    BinAxis, CanonicalChannel, DrivingPhase, DrivingRegion, EvapTrimSplit, PeakReading,
    SensorParity, SessionAnalysis, TrimBin, analyze_session, classify_driving_phases,
    is_closed_loop_frame, resolve_canonical_channel,
};
#[doc(inline)]
pub use channel::{CategoricalColumn, Channel, ChannelId, ChannelValues};
#[doc(inline)]
pub use contracts::{
    OPENAPI_CONTRACT_VERSION, analysis_schema_json, core_contract_files, format_contract_json,
    openapi_spec_json, report_schema_json, session_schema_json,
};
#[doc(inline)]
pub use csv::{CsvParseError, parse_csv, parse_csv_str};
#[doc(inline)]
pub use error::ModelError;
#[doc(inline)]
pub use export_csv::{export_csv, export_csv_string};
#[doc(inline)]
pub use export_json::{export_json, export_json_string};
#[doc(inline)]
pub use export_mdf4::{Mdf4ExportError, export_mdf4, export_mdf4_to_writer};
#[doc(inline)]
pub use fault::{FaultCode, FaultStatus, FaultSystem};
#[doc(inline)]
pub use frame::{FrameIndex, FrameRange};
#[doc(inline)]
pub use lttb::{DownsampledPoint, downsample_channel, downsample_lttb};
#[doc(inline)]
pub use report::{
    AggregateMetric, DiagnosticReport, DualRegisterText, EvidenceAnchor, Finding, FindingCategory,
    REPORT_SCHEMA_VERSION, ReadingRegister, ReportContractError, Urgency, parse_report_json,
    report_to_json,
};
#[doc(inline)]
pub use session::{
    ExportFormat, PointMeasurement, Session, SessionMetadata, SourceFormat, VehicleProtocol,
};
#[doc(inline)]
pub use tc::{TcParseError, parse_tc};
#[doc(inline)]
pub use tc_sanitize::{
    SanitizeAudit, SanitizeOptions, check_tc_sanitized, sanitize_tc, sanitize_tc_in_place,
};
#[doc(inline)]
pub use unit::Unit;
#[doc(inline)]
pub use validate::{
    ValidationOptions, ValidationReport, ValidationViolation, ViolationCode, validate_report,
    validate_report_json,
};

/// Returns the crate version string.
#[must_use]
pub const fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::version;

    #[test]
    fn version_is_non_empty() {
        assert_ne!(version(), "");
    }
}
