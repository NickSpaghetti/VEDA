#![forbid(unsafe_code)]

//! Positive and adversarial negative tests for deterministic report guardrails.

use std::fs;
use std::path::Path;

use veda_core::{
    AggregateMetric, DiagnosticReport, DualRegisterText, EvidenceAnchor, Finding, FindingCategory,
    PointMeasurement, REPORT_SCHEMA_VERSION, Unit, Urgency, ValidationOptions, ViolationCode,
    parse_tc, report_to_json, validate_report, validate_report_json,
};

fn load_fixture_session() -> Result<veda_core::Session, Box<dyn std::error::Error>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join("sample_lsx9.tc");
    let mut session = parse_tc(&fs::read(path)?)?;
    session.add_point_measurement(PointMeasurement::new("Battery voltage", 12.6, Unit::Volts)?);
    Ok(session)
}

fn valid_report() -> DiagnosticReport {
    DiagnosticReport {
        schema_version: REPORT_SCHEMA_VERSION.into(),
        session_id: "sample_lsx9".into(),
        urgency: Urgency::Monitor,
        overview: DualRegisterText::new("Telemetry looks normal.", "MAP peaks at 175.0 kPa at F4."),
        findings: vec![
            Finding {
                id: "obs_boost".into(),
                category: FindingCategory::Observed,
                title: DualRegisterText::new("Healthy boost build", "Peak MAP 175 kPa"),
                detail: DualRegisterText::new(
                    "Intake pressure rises smoothly under acceleration.",
                    "MAP reaches 175.0 kPa across frames 1-4.",
                ),
                evidence: vec![
                    EvidenceAnchor::FrameRange {
                        channel: "Intake MAP".into(),
                        start_frame: 1,
                        end_frame: 4,
                        metric: AggregateMetric::Max,
                        value: 175.0,
                        unit: "kPa".into(),
                    },
                    EvidenceAnchor::FilteredAggregate {
                        channel: "Intake MAP".into(),
                        filter_channel: "Engine RPM".into(),
                        filter_min: Some(700.0),
                        filter_max: Some(2_500.0),
                        metric: AggregateMetric::Mean,
                        sample_count: 2,
                        value: 46.75,
                        unit: "kPa".into(),
                    },
                ],
            },
            Finding {
                id: "out_battery".into(),
                category: FindingCategory::RuledOut,
                title: DualRegisterText::new("Battery voltage healthy", "KOEO battery 12.6 V"),
                detail: DualRegisterText::new(
                    "Battery voltage is within normal range.",
                    "Measured 12.6 V at battery posts.",
                ),
                evidence: vec![EvidenceAnchor::PointMeasurement {
                    label: "Battery voltage".into(),
                    value: 12.6,
                    unit: "V".into(),
                }],
            },
        ],
    }
}

#[test]
fn accepts_evidence_backed_report_matching_raw_session() -> Result<(), Box<dyn std::error::Error>> {
    let session = load_fixture_session()?;
    let report = valid_report();
    let json = report_to_json(&report)?;

    let res = validate_report_json(&session, &json, ValidationOptions::new());
    assert!(res.valid, "unexpected violations: {:?}", res.violations);
    assert_eq!(res.checked_anchors, 3);
    assert!(
        res.violations.is_empty(),
        "expected no violations: {:?}",
        res.violations
    );

    // Machine-readable JSON output round-trips cleanly.
    let serialized = serde_json::to_string(&res)?;
    assert!(serialized.contains("\"valid\":true"));
    Ok(())
}

#[test]
fn rejects_hallucinated_numeric_value_with_expected_ground_truth()
-> Result<(), Box<dyn std::error::Error>> {
    let session = load_fixture_session()?;
    let mut report = valid_report();
    report.findings[0].evidence[0] = EvidenceAnchor::FrameRange {
        channel: "Intake MAP".into(),
        start_frame: 1,
        end_frame: 4,
        metric: AggregateMetric::Max,
        value: 250.0, // hallucinated! actual is 175.0
        unit: "kPa".into(),
    };

    let res = validate_report(&session, &report, ValidationOptions::new());
    assert!(!res.valid);
    assert_eq!(res.violations.len(), 1);
    assert_eq!(res.violations[0].code, ViolationCode::ValueMismatch);
    assert_eq!(res.violations[0].expected, Some(175.0));
    assert_eq!(res.violations[0].claimed, Some(250.0));
    Ok(())
}

#[test]
fn rejects_unknown_channel_out_of_bounds_frame_and_missing_evidence()
-> Result<(), Box<dyn std::error::Error>> {
    let session = load_fixture_session()?;
    let report = DiagnosticReport {
        schema_version: REPORT_SCHEMA_VERSION.into(),
        session_id: "sample_lsx9".into(),
        urgency: Urgency::ServiceSoon,
        overview: DualRegisterText::new("Summary", "Summary"),
        findings: vec![
            // Observed claim with ZERO evidence -> MissingEvidence
            Finding {
                id: "f_no_ev".into(),
                category: FindingCategory::Observed,
                title: DualRegisterText::new("Unsupported", "Unsupported"),
                detail: DualRegisterText::new("No proof", "No proof"),
                evidence: Vec::new(),
            },
            // Non-existent channel -> UnknownChannel
            Finding {
                id: "f_ghost".into(),
                category: FindingCategory::RuledOut,
                title: DualRegisterText::new("Ghost", "Ghost"),
                detail: DualRegisterText::new("Unlogged sensor", "Unlogged sensor"),
                evidence: vec![EvidenceAnchor::FrameRange {
                    channel: "Nonexistent Oil Temp".into(),
                    start_frame: 0,
                    end_frame: 2,
                    metric: AggregateMetric::Mean,
                    value: 90.0,
                    unit: "degC".into(),
                }],
            },
            // Out-of-bounds frame -> FrameOutOfBounds
            Finding {
                id: "f_oob".into(),
                category: FindingCategory::Observed,
                title: DualRegisterText::new("OOB", "OOB"),
                detail: DualRegisterText::new("Past end", "Past end"),
                evidence: vec![EvidenceAnchor::FrameRange {
                    channel: "Intake MAP".into(),
                    start_frame: 0,
                    end_frame: 999,
                    metric: AggregateMetric::Max,
                    value: 175.0,
                    unit: "kPa".into(),
                }],
            },
        ],
    };

    let res = validate_report(&session, &report, ValidationOptions::new());
    assert!(!res.valid);
    let codes: Vec<ViolationCode> = res.violations.iter().map(|v| v.code).collect();
    assert!(codes.contains(&ViolationCode::MissingEvidence));
    assert!(codes.contains(&ViolationCode::UnknownChannel));
    assert!(codes.contains(&ViolationCode::FrameOutOfBounds));
    Ok(())
}

#[test]
fn rejects_wrong_filtered_sample_count_and_unknown_point_measurement()
-> Result<(), Box<dyn std::error::Error>> {
    let session = load_fixture_session()?;
    let mut report = valid_report();
    report.findings[0].evidence[1] = EvidenceAnchor::FilteredAggregate {
        channel: "Intake MAP".into(),
        filter_channel: "Engine RPM".into(),
        filter_min: Some(700.0),
        filter_max: Some(2_500.0),
        metric: AggregateMetric::Mean,
        sample_count: 42, // actual is 2
        value: 46.75,
        unit: "kPa".into(),
    };
    report.findings[1].evidence[0] = EvidenceAnchor::PointMeasurement {
        label: "Compression Cyl 1".into(),
        value: 160.0,
        unit: "psi".into(),
    };

    let res = validate_report(&session, &report, ValidationOptions::new());
    assert!(!res.valid);
    let codes: Vec<ViolationCode> = res.violations.iter().map(|v| v.code).collect();
    assert!(codes.contains(&ViolationCode::SampleCountMismatch));
    assert!(codes.contains(&ViolationCode::UnknownPointMeasurement));
    Ok(())
}
