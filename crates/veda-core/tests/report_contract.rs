#![forbid(unsafe_code)]

//! Contract and round-trip tests for `schemas/report.schema.json` and `DiagnosticReport`.

use std::fs;
use std::path::Path;

use veda_core::{
    AggregateMetric, DiagnosticReport, DualRegisterText, EvidenceAnchor, Finding, FindingCategory,
    REPORT_SCHEMA_VERSION, ReportContractError, Urgency, parse_report_json, report_to_json,
};

#[test]
fn schema_file_is_valid_json_schema_2020_12() -> Result<(), Box<dyn std::error::Error>> {
    let schema_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("schemas")
        .join("report.schema.json");
    let raw = fs::read_to_string(schema_path)?;
    let schema: serde_json::Value = serde_json::from_str(&raw)?;

    assert_eq!(
        schema["$schema"],
        "https://json-schema.org/draft/2020-12/schema"
    );
    assert_eq!(
        schema["properties"]["schema_version"]["const"],
        REPORT_SCHEMA_VERSION
    );
    assert_eq!(schema["additionalProperties"], false);

    let urgencies = schema["$defs"]["Urgency"]["enum"].as_array();
    assert_eq!(urgencies.map(Vec::len), Some(4));

    let categories = schema["$defs"]["FindingCategory"]["enum"].as_array();
    assert_eq!(categories.map(Vec::len), Some(4));

    let anchors = schema["$defs"]["EvidenceAnchor"]["oneOf"].as_array();
    assert_eq!(anchors.map(Vec::len), Some(3));

    Ok(())
}

#[test]
fn diagnostic_report_round_trips_all_enums_and_anchor_kinds()
-> Result<(), Box<dyn std::error::Error>> {
    let report = DiagnosticReport {
        schema_version: REPORT_SCHEMA_VERSION.into(),
        session_id: "session_042".into(),
        urgency: Urgency::ServiceSoon,
        overview: DualRegisterText::new(
            "Extra fuel is added at idle and returns to normal under highway load.",
            "Idle fuel trim is elevated at low MAP and normalizes under high load.",
        ),
        findings: vec![
            Finding {
                id: "obs_idle_trim".into(),
                category: FindingCategory::Observed,
                title: DualRegisterText::new("High fuel trim at idle", "Idle vacuum lean trim"),
                detail: DualRegisterText::new(
                    "Unmeasured air enters when intake vacuum is strongest.",
                    "Filtered mean trim exceeds threshold below 35 kPa MAP.",
                ),
                evidence: vec![EvidenceAnchor::FilteredAggregate {
                    channel: "Total Fuel Trim".into(),
                    filter_channel: "Intake MAP".into(),
                    filter_min: None,
                    filter_max: Some(35.0),
                    metric: AggregateMetric::Mean,
                    sample_count: 109,
                    value: 28.9,
                    unit: "%".into(),
                }],
            },
            Finding {
                id: "out_koeo_map".into(),
                category: FindingCategory::RuledOut,
                title: DualRegisterText::new("Intake sensor looks accurate", "KOEO MAP parity OK"),
                detail: DualRegisterText::new(
                    "Intake pressure matches outside air pressure before engine start.",
                    "Mean KOEO MAP equals Baro across frames 1-2.",
                ),
                evidence: vec![
                    EvidenceAnchor::FrameRange {
                        channel: "Intake MAP".into(),
                        start_frame: 1,
                        end_frame: 2,
                        metric: AggregateMetric::Mean,
                        value: 96.0,
                        unit: "kPa".into(),
                    },
                    EvidenceAnchor::PointMeasurement {
                        label: "Battery voltage".into(),
                        value: 12.6,
                        unit: "V".into(),
                    },
                ],
            },
            Finding {
                id: "chk_smoke".into(),
                category: FindingCategory::NextCheck,
                title: DualRegisterText::new("Check for air leaks", "Smoke-test intake tract"),
                detail: DualRegisterText::new(
                    "Ask a technician to run an intake smoke test.",
                    "Smoke-test intake hoses, PCV, and pre-O2 exhaust flange.",
                ),
                evidence: Vec::new(),
            },
            Finding {
                id: "lim_short_log".into(),
                category: FindingCategory::Limitation,
                title: DualRegisterText::new("No cold-start capture", "Cold-start window absent"),
                detail: DualRegisterText::new(
                    "This recording started with the engine already warm.",
                    "Coolant temperature stayed above 70 degC for the entire session.",
                ),
                evidence: Vec::new(),
            },
        ],
    };

    let json = report_to_json(&report)?;
    let parsed = parse_report_json(&json)?;
    assert_eq!(parsed, report);

    let val: serde_json::Value = serde_json::from_str(&json)?;
    assert_eq!(val["urgency"], "service_soon");
    assert_eq!(val["findings"][0]["category"], "observed");
    assert_eq!(
        val["findings"][0]["evidence"][0]["kind"],
        "filtered_aggregate"
    );
    assert_eq!(val["findings"][1]["evidence"][0]["kind"], "frame_range");
    assert_eq!(
        val["findings"][1]["evidence"][1]["kind"],
        "point_measurement"
    );

    Ok(())
}

#[test]
fn rejects_unknown_fields_bad_versions_duplicates_and_invalid_ranges() {
    // Unknown top-level field rejected by deny_unknown_fields.
    let unknown_field = r#"{
        "schema_version": "1.0.0",
        "session_id": "s1",
        "urgency": "info",
        "overview": {"plain_english": "ok", "technical": "ok"},
        "findings": [],
        "extra_field": true
    }"#;
    assert!(matches!(
        parse_report_json(unknown_field),
        Err(ReportContractError::Json(_))
    ));

    // Unsupported schema_version rejected.
    let bad_ver = r#"{
        "schema_version": "2.0.0",
        "session_id": "s1",
        "urgency": "info",
        "overview": {"plain_english": "ok", "technical": "ok"},
        "findings": []
    }"#;
    assert!(matches!(
        parse_report_json(bad_ver),
        Err(ReportContractError::UnsupportedSchemaVersion { .. })
    ));

    // Inverted frame range rejected.
    let bad_range = r#"{
        "schema_version": "1.0.0",
        "session_id": "s1",
        "urgency": "monitor",
        "overview": {"plain_english": "ok", "technical": "ok"},
        "findings": [{
            "id": "f1",
            "category": "observed",
            "title": {"plain_english": "t", "technical": "t"},
            "detail": {"plain_english": "d", "technical": "d"},
            "evidence": [{
                "kind": "frame_range",
                "channel": "MAP",
                "start_frame": 25,
                "end_frame": 12,
                "metric": "mean",
                "value": 96.0,
                "unit": "kPa"
            }]
        }]
    }"#;
    assert!(matches!(
        parse_report_json(bad_range),
        Err(ReportContractError::InvalidEvidenceRange {
            start_frame: 25,
            end_frame: 12
        })
    ));

    // Duplicate finding IDs rejected.
    let dup_id = r#"{
        "schema_version": "1.0.0",
        "session_id": "s1",
        "urgency": "info",
        "overview": {"plain_english": "ok", "technical": "ok"},
        "findings": [
            {"id": "dup", "category": "observed", "title": {"plain_english": "a", "technical": "a"}, "detail": {"plain_english": "b", "technical": "b"}, "evidence": []},
            {"id": "dup", "category": "ruled_out", "title": {"plain_english": "c", "technical": "c"}, "detail": {"plain_english": "d", "technical": "d"}, "evidence": []}
        ]
    }"#;
    assert!(matches!(
        parse_report_json(dup_id),
        Err(ReportContractError::DuplicateFindingId { .. })
    ));
}
