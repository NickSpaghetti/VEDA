//! Versioned open diagnostic report contract matching `schemas/report.schema.json`.
//!
//! [`DiagnosticReport`] is the typed Rust representation of VEDA's open data
//! contract for evidence-backed, dual-register (`plain_english` and `technical`)
//! diagnostic reports. Every struct uses `#[serde(deny_unknown_fields)]` to
//! mirror `"additionalProperties": false` in `schemas/report.schema.json`.
//!
//! # Examples
//!
//! ```
//! use veda_core::{
//!     AggregateMetric, DiagnosticReport, DualRegisterText, EvidenceAnchor, Finding,
//!     FindingCategory, REPORT_SCHEMA_VERSION, Urgency, parse_report_json, report_to_json,
//! };
//!
//! fn main() -> Result<(), veda_core::ReportContractError> {
//!     let report = DiagnosticReport {
//!         schema_version: REPORT_SCHEMA_VERSION.into(),
//!         session_id: "session_001".into(),
//!         urgency: Urgency::Monitor,
//!         overview: DualRegisterText::new(
//!             "Engine sensors look healthy.",
//!             "KOEO MAP matches Baro within 1 kPa.",
//!         ),
//!         findings: vec![Finding {
//!             id: "f_koeo_map".into(),
//!             category: FindingCategory::RuledOut,
//!             title: DualRegisterText::new("MAP sensor verified", "KOEO MAP parity OK"),
//!             detail: DualRegisterText::new(
//!                 "Intake pressure matches ambient air at key-on.",
//!                 "Mean MAP is 96.0 kPa across frames 1-2.",
//!             ),
//!             evidence: vec![EvidenceAnchor::FrameRange {
//!                 channel: "Intake MAP".into(),
//!                 start_frame: 1,
//!                 end_frame: 2,
//!                 metric: AggregateMetric::Mean,
//!                 value: 96.0,
//!                 unit: "kPa".into(),
//!             }],
//!         }],
//!     };
//!
//!     let json = report_to_json(&report)?;
//!     let parsed = parse_report_json(&json)?;
//!     assert_eq!(parsed, report);
//!     Ok(())
//! }
//! ```

use core::fmt;

use serde::{Deserialize, Serialize};

/// Current semantic version of `schemas/report.schema.json`.
pub const REPORT_SCHEMA_VERSION: &str = "1.0.0";

/// Errors returned when validating or serializing a [`DiagnosticReport`] contract.
#[derive(Debug)]
pub enum ReportContractError {
    /// JSON serialization or deserialization failed.
    Json(serde_json::Error),
    /// `schema_version` did not match [`REPORT_SCHEMA_VERSION`].
    UnsupportedSchemaVersion {
        /// The unsupported version string found in the report.
        found: Box<str>,
    },
    /// A required string field was empty or whitespace-only.
    EmptyField {
        /// Path of the empty field.
        field: &'static str,
    },
    /// Two findings shared the same identifier within one report.
    DuplicateFindingId {
        /// The duplicated finding identifier.
        id: Box<str>,
    },
    /// A `frame_range` evidence anchor had `start_frame > end_frame`.
    InvalidEvidenceRange {
        /// Inclusive start frame.
        start_frame: usize,
        /// Inclusive end frame.
        end_frame: usize,
    },
    /// A `filtered_aggregate` evidence anchor had `sample_count == 0`.
    EmptyFilteredAggregate {
        /// Channel name on the invalid anchor.
        channel: Box<str>,
    },
    /// A numeric evidence value was `NaN` or infinite.
    NonFiniteEvidenceValue {
        /// Field or channel containing the non-finite number.
        field: &'static str,
    },
}

impl From<serde_json::Error> for ReportContractError {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value)
    }
}

impl fmt::Display for ReportContractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(err) => write!(f, "report JSON error: {err}"),
            Self::UnsupportedSchemaVersion { found } => write!(
                f,
                "unsupported report schema_version {found:?} (expected {REPORT_SCHEMA_VERSION:?})"
            ),
            Self::EmptyField { field } => write!(f, "required report field {field:?} is empty"),
            Self::DuplicateFindingId { id } => write!(f, "duplicate finding id: {id:?}"),
            Self::InvalidEvidenceRange {
                start_frame,
                end_frame,
            } => write!(
                f,
                "invalid evidence frame range: start F{start_frame} exceeds end F{end_frame}"
            ),
            Self::EmptyFilteredAggregate { channel } => write!(
                f,
                "filtered aggregate for channel {channel:?} must have sample_count >= 1"
            ),
            Self::NonFiniteEvidenceValue { field } => {
                write!(f, "non-finite numeric value in report field {field:?}")
            }
        }
    }
}

impl std::error::Error for ReportContractError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Json(err) => Some(err),
            _ => None,
        }
    }
}

/// Strict vehicle urgency classification for a diagnostic report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Urgency {
    /// Informational finding with no immediate mechanical action needed.
    Info,
    /// Worth watching over upcoming drives.
    Monitor,
    /// Schedule shop inspection soon; safe to drive gently.
    ServiceSoon,
    /// Do not continue driving until inspected.
    StopDriving,
}

impl Urgency {
    /// Returns the canonical `snake_case` wire string for this urgency level.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Monitor => "monitor",
            Self::ServiceSoon => "service_soon",
            Self::StopDriving => "stop_driving",
        }
    }

    /// Returns a human-readable display label for UI badges and reports.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Info => "Info",
            Self::Monitor => "Monitor",
            Self::ServiceSoon => "Service soon",
            Self::StopDriving => "Stop driving",
        }
    }

    /// Parses a canonical wire string into an [`Urgency`].
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "info" => Some(Self::Info),
            "monitor" => Some(Self::Monitor),
            "service_soon" => Some(Self::ServiceSoon),
            "stop_driving" => Some(Self::StopDriving),
            _ => None,
        }
    }
}

impl fmt::Display for Urgency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Active reading register for dual-register diagnostic reports.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadingRegister {
    /// Beginner-first owner explanation with zero jargon or abbreviations.
    #[default]
    Plain,
    /// Shop-technician register with units and test terminology.
    Technical,
}

impl ReadingRegister {
    /// Returns the canonical wire string (`"plain"` or `"technical"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Technical => "technical",
        }
    }

    /// Parses a wire string into a [`ReadingRegister`].
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "plain" | "plain_english" => Some(Self::Plain),
            "technical" | "tech" => Some(Self::Technical),
            _ => None,
        }
    }
}

impl fmt::Display for ReadingRegister {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Role of a [`Finding`] within a [`DiagnosticReport`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingCategory {
    /// Anomaly or pattern directly observed in telemetry or measurements.
    Observed,
    /// Candidate fault explicitly ruled out by recorded evidence.
    RuledOut,
    /// Recommended physical or diagnostic follow-up check.
    NextCheck,
    /// Missing sensor, protocol gap, or capture limitation.
    Limitation,
}

impl fmt::Display for FindingCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Observed => f.write_str("observed"),
            Self::RuledOut => f.write_str("ruled_out"),
            Self::NextCheck => f.write_str("next_check"),
            Self::Limitation => f.write_str("limitation"),
        }
    }
}

/// Deterministic summary statistic verified by VEDA guardrails.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AggregateMetric {
    /// Arithmetic mean over valid samples.
    Mean,
    /// Minimum valid sample value.
    Min,
    /// Maximum valid sample value.
    Max,
    /// Median valid sample value.
    Median,
    /// Count of valid samples.
    Count,
}

impl fmt::Display for AggregateMetric {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Mean => f.write_str("mean"),
            Self::Min => f.write_str("min"),
            Self::Max => f.write_str("max"),
            Self::Median => f.write_str("median"),
            Self::Count => f.write_str("count"),
        }
    }
}

/// Paired owner-facing (`plain_english`) and technician-facing (`technical`) text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DualRegisterText {
    /// Clear explanation written for a vehicle owner.
    pub plain_english: Box<str>,
    /// Precise shop-technician register with units and test terminology.
    pub technical: Box<str>,
}

impl DualRegisterText {
    /// Creates a dual-register text pair.
    #[must_use]
    pub fn new(plain_english: &str, technical: &str) -> Self {
        Self {
            plain_english: plain_english.into(),
            technical: technical.into(),
        }
    }
}

/// Typed evidence anchor linking a finding claim back to raw session data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum EvidenceAnchor {
    /// Summary statistic over an inclusive frame range of a single channel.
    FrameRange {
        /// Canonical channel identifier or label in the session.
        channel: Box<str>,
        /// Inclusive zero-based start frame index.
        start_frame: usize,
        /// Inclusive zero-based end frame index.
        end_frame: usize,
        /// Statistic computed over valid samples in `[start_frame, end_frame]`.
        metric: AggregateMetric,
        /// Claimed numeric value.
        value: f64,
        /// Unit symbol for `value`.
        unit: Box<str>,
    },
    /// Reference to a discrete bench, gauge, or manual point measurement.
    PointMeasurement {
        /// Label matching a [`crate::PointMeasurement`] in the session.
        label: Box<str>,
        /// Claimed numeric reading.
        value: f64,
        /// Unit symbol for `value`.
        unit: Box<str>,
    },
    /// Summary statistic over samples where `filter_channel` falls within a range.
    FilteredAggregate {
        /// Target channel whose samples are aggregated.
        channel: Box<str>,
        /// Channel used to filter frames (for example `Intake MAP` or `Engine RPM`).
        filter_channel: Box<str>,
        /// Optional inclusive lower bound on `filter_channel`.
        filter_min: Option<f64>,
        /// Optional inclusive upper bound on `filter_channel`.
        filter_max: Option<f64>,
        /// Statistic computed over matching valid samples.
        metric: AggregateMetric,
        /// Number of matching valid samples (must be at least 1).
        sample_count: usize,
        /// Claimed numeric value.
        value: f64,
        /// Unit symbol for `value`.
        unit: Box<str>,
    },
}

/// A single structured finding inside a [`DiagnosticReport`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    /// Unique identifier for this finding within the report.
    pub id: Box<str>,
    /// Role of this finding (`observed`, `ruled_out`, `next_check`, or `limitation`).
    pub category: FindingCategory,
    /// Short dual-register heading.
    pub title: DualRegisterText,
    /// Detailed dual-register explanation.
    pub detail: DualRegisterText,
    /// Typed evidence anchors supporting this finding.
    pub evidence: Vec<EvidenceAnchor>,
}

/// Top-level evidence-backed, dual-register diagnostic report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticReport {
    /// Semantic version of the report contract (must match [`REPORT_SCHEMA_VERSION`]).
    pub schema_version: Box<str>,
    /// Opaque identifier for the analyzed telemetry session.
    pub session_id: Box<str>,
    /// Overall urgency classification.
    pub urgency: Urgency,
    /// Dual-register executive summary.
    pub overview: DualRegisterText,
    /// Ordered list of verified findings, ruled-out items, checks, and limitations.
    pub findings: Vec<Finding>,
}

impl DiagnosticReport {
    /// Validates structural contract invariants independent of raw telemetry.
    ///
    /// # Errors
    ///
    /// Returns [`ReportContractError`] if `schema_version` is unsupported, any
    /// required text field is empty, finding IDs collide, or an evidence anchor
    /// has an inverted frame range, zero sample count, or non-finite value.
    pub fn validate_contract(&self) -> Result<(), ReportContractError> {
        if self.schema_version.as_ref() != REPORT_SCHEMA_VERSION {
            return Err(ReportContractError::UnsupportedSchemaVersion {
                found: self.schema_version.clone(),
            });
        }
        if self.session_id.trim().is_empty() {
            return Err(ReportContractError::EmptyField {
                field: "session_id",
            });
        }
        validate_dual_text(&self.overview, "overview")?;

        let mut seen_ids: Vec<&str> = Vec::with_capacity(self.findings.len());
        for finding in &self.findings {
            let id = finding.id.trim();
            if id.is_empty() {
                return Err(ReportContractError::EmptyField {
                    field: "finding.id",
                });
            }
            if seen_ids.contains(&id) {
                return Err(ReportContractError::DuplicateFindingId {
                    id: finding.id.clone(),
                });
            }
            seen_ids.push(id);
            validate_dual_text(&finding.title, "finding.title")?;
            validate_dual_text(&finding.detail, "finding.detail")?;

            for anchor in &finding.evidence {
                validate_anchor(anchor)?;
            }
        }

        Ok(())
    }
}

/// Parses and validates a JSON string against the VEDA report contract.
///
/// # Errors
///
/// Returns [`ReportContractError`] if JSON deserialization fails or any
/// contract invariant is violated.
pub fn parse_report_json(input: &str) -> Result<DiagnosticReport, ReportContractError> {
    let report: DiagnosticReport = serde_json::from_str(input)?;
    report.validate_contract()?;
    Ok(report)
}

/// Validates and serializes `report` to compact JSON matching `schemas/report.schema.json`.
///
/// # Errors
///
/// Returns [`ReportContractError`] if `report` violates any contract invariant
/// or JSON serialization fails.
pub fn report_to_json(report: &DiagnosticReport) -> Result<String, ReportContractError> {
    report.validate_contract()?;
    Ok(serde_json::to_string(report)?)
}

fn validate_dual_text(
    text: &DualRegisterText,
    field: &'static str,
) -> Result<(), ReportContractError> {
    if text.plain_english.trim().is_empty() || text.technical.trim().is_empty() {
        return Err(ReportContractError::EmptyField { field });
    }
    Ok(())
}

fn validate_anchor(anchor: &EvidenceAnchor) -> Result<(), ReportContractError> {
    match anchor {
        EvidenceAnchor::FrameRange {
            channel,
            start_frame,
            end_frame,
            value,
            ..
        } => {
            if channel.trim().is_empty() {
                return Err(ReportContractError::EmptyField {
                    field: "evidence.channel",
                });
            }
            if start_frame > end_frame {
                return Err(ReportContractError::InvalidEvidenceRange {
                    start_frame: *start_frame,
                    end_frame: *end_frame,
                });
            }
            if !value.is_finite() {
                return Err(ReportContractError::NonFiniteEvidenceValue {
                    field: "evidence.value",
                });
            }
        }
        EvidenceAnchor::PointMeasurement { label, value, .. } => {
            if label.trim().is_empty() {
                return Err(ReportContractError::EmptyField {
                    field: "evidence.label",
                });
            }
            if !value.is_finite() {
                return Err(ReportContractError::NonFiniteEvidenceValue {
                    field: "evidence.value",
                });
            }
        }
        EvidenceAnchor::FilteredAggregate {
            channel,
            filter_channel,
            filter_min,
            filter_max,
            sample_count,
            value,
            ..
        } => {
            if channel.trim().is_empty() {
                return Err(ReportContractError::EmptyField {
                    field: "evidence.channel",
                });
            }
            if filter_channel.trim().is_empty() {
                return Err(ReportContractError::EmptyField {
                    field: "evidence.filter_channel",
                });
            }
            if *sample_count == 0 {
                return Err(ReportContractError::EmptyFilteredAggregate {
                    channel: channel.clone(),
                });
            }
            if !value.is_finite()
                || filter_min.is_some_and(|v| !v.is_finite())
                || filter_max.is_some_and(|v| !v.is_finite())
            {
                return Err(ReportContractError::NonFiniteEvidenceValue {
                    field: "evidence.filtered_aggregate",
                });
            }
        }
    }
    Ok(())
}
