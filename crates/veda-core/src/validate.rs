//! Deterministic guardrail validator for agent-authored diagnostic reports.
//!
//! [`validate_report`] and [`validate_report_json`] verify every claim in a
//! [`DiagnosticReport`] against the raw [`Session`] telemetry before a report
//! is persisted, displayed in the TUI/web UI, or shared with a technician:
//!
//! - Validates contract structure against `schemas/report.schema.json`.
//! - Rejects `observed` and `ruled_out` findings that lack evidence anchors.
//! - Rejects cited channels that do not exist in the `Session` or non-numeric
//!   channels used in numeric aggregates.
//! - Rejects out-of-bounds frame ranges and empty sample windows.
//! - Recomputes every cited `mean`, `min`, `max`, `median`, and `count`
//!   aggregate and point measurement from raw samples and rejects mismatches
//!   outside [`ValidationOptions`] tolerance.
//! - Emits structured, JSON-serializable [`ValidationViolation`] records with
//!   `expected` and `claimed` values so agents can self-correct in a closed loop.

use core::fmt;

use serde::{Deserialize, Serialize};

use crate::channel::{Channel, ChannelValues};
use crate::frame::FrameIndex;
use crate::report::{
    AggregateMetric, DiagnosticReport, EvidenceAnchor, FindingCategory, parse_report_json,
};
use crate::session::Session;

/// Numeric comparison tolerances used when recomputing evidence aggregates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ValidationOptions {
    /// Maximum allowed absolute difference `|claimed - actual|`.
    pub abs_tolerance: f64,
    /// Maximum allowed relative difference `|claimed - actual| / |actual|`.
    pub rel_tolerance: f64,
}

impl Default for ValidationOptions {
    fn default() -> Self {
        Self::new()
    }
}

impl ValidationOptions {
    /// Creates default tolerances of `0.05` absolute or `1%` relative.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            abs_tolerance: 0.05,
            rel_tolerance: 0.01,
        }
    }

    fn within_tolerance(self, actual: f64, claimed: f64) -> bool {
        if !actual.is_finite() || !claimed.is_finite() {
            return false;
        }
        let limit = self.abs_tolerance.max(self.rel_tolerance * actual.abs());
        (actual - claimed).abs() <= limit
    }
}

/// Machine-readable guardrail violation code for closed-loop agent correction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViolationCode {
    /// Report failed JSON parsing or `schemas/report.schema.json` contract rules.
    ContractError,
    /// An `observed` or `ruled_out` finding provided zero evidence anchors.
    MissingEvidence,
    /// A cited channel does not exist in the session.
    UnknownChannel,
    /// A numeric evidence anchor referenced a categorical channel.
    NonNumericChannel,
    /// A frame range fell outside `0..session.frame_count()`.
    FrameOutOfBounds,
    /// No finite numeric samples existed in the cited frame window or filter.
    EmptyWindow,
    /// A `point_measurement` anchor did not match any recorded measurement.
    UnknownPointMeasurement,
    /// A `filtered_aggregate` claimed a different `sample_count` than raw data.
    SampleCountMismatch,
    /// Recomputed numeric aggregate or reading disagreed with the claimed value.
    ValueMismatch,
}

impl fmt::Display for ViolationCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::ContractError => "contract_error",
            Self::MissingEvidence => "missing_evidence",
            Self::UnknownChannel => "unknown_channel",
            Self::NonNumericChannel => "non_numeric_channel",
            Self::FrameOutOfBounds => "frame_out_of_bounds",
            Self::EmptyWindow => "empty_window",
            Self::UnknownPointMeasurement => "unknown_point_measurement",
            Self::SampleCountMismatch => "sample_count_mismatch",
            Self::ValueMismatch => "value_mismatch",
        };
        f.write_str(label)
    }
}

/// A single structured violation reported by [`validate_report`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValidationViolation {
    /// Finding ID where the violation occurred, or empty for report-level errors.
    pub finding_id: Box<str>,
    /// Machine-readable violation classification.
    pub code: ViolationCode,
    /// Human-readable explanation of what failed.
    pub message: Box<str>,
    /// Recomputed ground-truth value from raw telemetry, if applicable.
    pub expected: Option<f64>,
    /// Value claimed by the report, if applicable.
    pub claimed: Option<f64>,
}

/// Structured result of deterministic report validation against a [`Session`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValidationReport {
    /// `true` only when `violations` is empty.
    pub valid: bool,
    /// Number of evidence anchors evaluated against raw telemetry.
    pub checked_anchors: usize,
    /// Ordered list of machine-readable violations.
    pub violations: Vec<ValidationViolation>,
}

/// Validates a parsed [`DiagnosticReport`] against raw `session` telemetry.
#[must_use]
pub fn validate_report(
    session: &Session,
    report: &DiagnosticReport,
    options: ValidationOptions,
) -> ValidationReport {
    let mut violations = Vec::new();
    let mut checked_anchors = 0usize;

    if let Err(err) = report.validate_contract() {
        violations.push(ValidationViolation {
            finding_id: "".into(),
            code: ViolationCode::ContractError,
            message: err.to_string().into_boxed_str(),
            expected: None,
            claimed: None,
        });
    }

    for finding in &report.findings {
        let requires_evidence = matches!(
            finding.category,
            FindingCategory::Observed | FindingCategory::RuledOut
        );
        if requires_evidence && finding.evidence.is_empty() {
            violations.push(ValidationViolation {
                finding_id: finding.id.clone(),
                code: ViolationCode::MissingEvidence,
                message: format!(
                    "finding {:?} ({}) requires at least one verified evidence anchor",
                    finding.id, finding.category
                )
                .into_boxed_str(),
                expected: None,
                claimed: None,
            });
            continue;
        }

        for anchor in &finding.evidence {
            checked_anchors += 1;
            verify_anchor(session, &finding.id, anchor, options, &mut violations);
        }
    }

    ValidationReport {
        valid: violations.is_empty(),
        checked_anchors,
        violations,
    }
}

/// Parses `report_json` and validates it against raw `session` telemetry.
#[must_use]
pub fn validate_report_json(
    session: &Session,
    report_json: &str,
    options: ValidationOptions,
) -> ValidationReport {
    match parse_report_json(report_json) {
        Ok(report) => validate_report(session, &report, options),
        Err(err) => ValidationReport {
            valid: false,
            checked_anchors: 0,
            violations: vec![ValidationViolation {
                finding_id: "".into(),
                code: ViolationCode::ContractError,
                message: err.to_string().into_boxed_str(),
                expected: None,
                claimed: None,
            }],
        },
    }
}

fn verify_anchor(
    session: &Session,
    finding_id: &str,
    anchor: &EvidenceAnchor,
    options: ValidationOptions,
    violations: &mut Vec<ValidationViolation>,
) {
    match anchor {
        EvidenceAnchor::FrameRange {
            channel,
            start_frame,
            end_frame,
            metric,
            value,
            ..
        } => {
            verify_frame_range(
                session,
                finding_id,
                channel,
                *start_frame,
                *end_frame,
                *metric,
                *value,
                options,
                violations,
            );
        }
        EvidenceAnchor::PointMeasurement { label, value, .. } => {
            verify_point_measurement(session, finding_id, label, *value, options, violations);
        }
        EvidenceAnchor::FilteredAggregate {
            channel,
            filter_channel,
            filter_min,
            filter_max,
            metric,
            sample_count,
            value,
            ..
        } => {
            verify_filtered_aggregate(
                session,
                finding_id,
                channel,
                filter_channel,
                *filter_min,
                *filter_max,
                *metric,
                *sample_count,
                *value,
                options,
                violations,
            );
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal anchor verifier keeps fields explicit without allocating a wrapper struct"
)]
fn verify_frame_range(
    session: &Session,
    finding_id: &str,
    channel_name: &str,
    start_frame: usize,
    end_frame: usize,
    metric: AggregateMetric,
    claimed: f64,
    options: ValidationOptions,
    violations: &mut Vec<ValidationViolation>,
) {
    let Some(ch) = find_channel(session, channel_name) else {
        violations.push(ValidationViolation {
            finding_id: finding_id.into(),
            code: ViolationCode::UnknownChannel,
            message: format!("channel {channel_name:?} does not exist in session").into_boxed_str(),
            expected: None,
            claimed: None,
        });
        return;
    };

    if start_frame > end_frame || end_frame >= session.frame_count() {
        violations.push(ValidationViolation {
            finding_id: finding_id.into(),
            code: ViolationCode::FrameOutOfBounds,
            message: format!(
                "frame range F{start_frame}-F{end_frame} is out of bounds for {} frames",
                session.frame_count()
            )
            .into_boxed_str(),
            expected: None,
            claimed: None,
        });
        return;
    }

    let ChannelValues::Numeric(vals) = ch.values() else {
        violations.push(ValidationViolation {
            finding_id: finding_id.into(),
            code: ViolationCode::NonNumericChannel,
            message: format!("channel {channel_name:?} is categorical, not numeric")
                .into_boxed_str(),
            expected: None,
            claimed: None,
        });
        return;
    };

    let samples: Vec<f64> = vals[start_frame..=end_frame]
        .iter()
        .filter_map(|opt| opt.filter(|v| v.is_finite()).map(f64::from))
        .collect();

    check_metric(
        finding_id,
        channel_name,
        metric,
        &samples,
        claimed,
        options,
        violations,
    );
}

fn verify_point_measurement(
    session: &Session,
    finding_id: &str,
    label: &str,
    claimed: f64,
    options: ValidationOptions,
    violations: &mut Vec<ValidationViolation>,
) {
    let target = label.trim();
    let found = session
        .point_measurements()
        .iter()
        .find(|pm| pm.label().eq_ignore_ascii_case(target));
    let Some(pm) = found else {
        violations.push(ValidationViolation {
            finding_id: finding_id.into(),
            code: ViolationCode::UnknownPointMeasurement,
            message: format!("point measurement {label:?} does not exist in session")
                .into_boxed_str(),
            expected: None,
            claimed: Some(claimed),
        });
        return;
    };

    let actual = f64::from(pm.value());
    if !options.within_tolerance(actual, claimed) {
        violations.push(ValidationViolation {
            finding_id: finding_id.into(),
            code: ViolationCode::ValueMismatch,
            message: format!("point measurement {label:?} claimed {claimed}, actual {actual}")
                .into_boxed_str(),
            expected: Some(actual),
            claimed: Some(claimed),
        });
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal filtered-aggregate verifier keeps bounds explicit without allocating a wrapper struct"
)]
fn verify_filtered_aggregate(
    session: &Session,
    finding_id: &str,
    channel_name: &str,
    filter_name: &str,
    filter_min: Option<f64>,
    filter_max: Option<f64>,
    metric: AggregateMetric,
    claimed_count: usize,
    claimed_value: f64,
    options: ValidationOptions,
    violations: &mut Vec<ValidationViolation>,
) {
    let Some(target_ch) = find_channel(session, channel_name) else {
        violations.push(ValidationViolation {
            finding_id: finding_id.into(),
            code: ViolationCode::UnknownChannel,
            message: format!("channel {channel_name:?} does not exist in session").into_boxed_str(),
            expected: None,
            claimed: None,
        });
        return;
    };
    let Some(filter_ch) = find_channel(session, filter_name) else {
        violations.push(ValidationViolation {
            finding_id: finding_id.into(),
            code: ViolationCode::UnknownChannel,
            message: format!("filter channel {filter_name:?} does not exist in session")
                .into_boxed_str(),
            expected: None,
            claimed: None,
        });
        return;
    };

    if target_ch.values().as_numeric().is_none() || filter_ch.values().as_numeric().is_none() {
        violations.push(ValidationViolation {
            finding_id: finding_id.into(),
            code: ViolationCode::NonNumericChannel,
            message: format!(
                "filtered aggregate channels ({channel_name:?}, {filter_name:?}) must be numeric"
            )
            .into_boxed_str(),
            expected: None,
            claimed: None,
        });
        return;
    }

    let mut samples = Vec::new();
    for i in 0..session.frame_count() {
        let frame = FrameIndex::new(i);
        let (Some(fv), Some(tv)) = (filter_ch.numeric_at(frame), target_ch.numeric_at(frame))
        else {
            continue;
        };
        if !fv.is_finite() || !tv.is_finite() {
            continue;
        }
        let fv64 = f64::from(fv);
        let above_min = filter_min.is_none_or(|lo| fv64 >= lo);
        let below_max = filter_max.is_none_or(|hi| fv64 <= hi);
        if above_min && below_max {
            samples.push(f64::from(tv));
        }
    }

    if samples.len() != claimed_count {
        #[expect(
            clippy::cast_precision_loss,
            reason = "sample counts fit well within f64 mantissa"
        )]
        violations.push(ValidationViolation {
            finding_id: finding_id.into(),
            code: ViolationCode::SampleCountMismatch,
            message: format!(
                "filtered aggregate on {channel_name:?} claimed {claimed_count} samples, actual {}",
                samples.len()
            )
            .into_boxed_str(),
            expected: Some(samples.len() as f64),
            claimed: Some(claimed_count as f64),
        });
    }

    check_metric(
        finding_id,
        channel_name,
        metric,
        &samples,
        claimed_value,
        options,
        violations,
    );
}

fn check_metric(
    finding_id: &str,
    channel_name: &str,
    metric: AggregateMetric,
    samples: &[f64],
    claimed: f64,
    options: ValidationOptions,
    violations: &mut Vec<ValidationViolation>,
) {
    let Some(actual) = compute_metric(metric, samples) else {
        violations.push(ValidationViolation {
            finding_id: finding_id.into(),
            code: ViolationCode::EmptyWindow,
            message: format!("no finite samples found for channel {channel_name:?}")
                .into_boxed_str(),
            expected: None,
            claimed: Some(claimed),
        });
        return;
    };

    if !options.within_tolerance(actual, claimed) {
        violations.push(ValidationViolation {
            finding_id: finding_id.into(),
            code: ViolationCode::ValueMismatch,
            message: format!(
                "{metric}({channel_name:?}) claimed {claimed}, recomputed {actual:.4}"
            )
            .into_boxed_str(),
            expected: Some(actual),
            claimed: Some(claimed),
        });
    }
}

fn compute_metric(metric: AggregateMetric, samples: &[f64]) -> Option<f64> {
    if samples.is_empty() {
        return None;
    }
    match metric {
        AggregateMetric::Mean => {
            #[expect(
                clippy::cast_precision_loss,
                reason = "sample count fits well within f64 mantissa"
            )]
            let denom = samples.len() as f64;
            Some(samples.iter().sum::<f64>() / denom)
        }
        AggregateMetric::Min => samples.iter().copied().reduce(f64::min),
        AggregateMetric::Max => samples.iter().copied().reduce(f64::max),
        AggregateMetric::Median => {
            let mut sorted = samples.to_vec();
            sorted.sort_by(f64::total_cmp);
            let mid = sorted.len() / 2;
            if sorted.len().is_multiple_of(2) {
                Some(f64::midpoint(sorted[mid - 1], sorted[mid]))
            } else {
                Some(sorted[mid])
            }
        }
        AggregateMetric::Count =>
        {
            #[expect(
                clippy::cast_precision_loss,
                reason = "sample count fits well within f64 mantissa"
            )]
            Some(samples.len() as f64)
        }
    }
}

fn find_channel<'a>(session: &'a Session, name: &str) -> Option<&'a Channel> {
    let target = name.trim();
    session.channels().iter().find(|ch| {
        ch.id().as_str().eq_ignore_ascii_case(target) || ch.label().eq_ignore_ascii_case(target)
    })
}
