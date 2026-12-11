#![forbid(unsafe_code)]

//! Integration and round-trip tests for CSV, JSON, and ASAM MDF4 exporters.

use std::fs;
use std::path::Path;

use mdf4_rs::MDF;
use veda_core::{
    FaultCode, FaultStatus, FaultSystem, FrameIndex, PointMeasurement, Unit, export_csv_string,
    export_json_string, export_mdf4, parse_csv_str, parse_tc,
};

fn load_lsx9_session() -> Result<veda_core::Session, Box<dyn std::error::Error>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join("sample_lsx9.tc");
    let bytes = fs::read(path)?;
    let mut session = parse_tc(&bytes)?;
    session.metadata_mut().sanitized = true;
    session.add_fault(
        FaultCode::new(FaultSystem::Obd2, "P0300", FaultStatus::Confirmed)?
            .with_description("Random misfire"),
    );
    session.add_point_measurement(
        PointMeasurement::new("Battery voltage", 12.6, Unit::Volts)?.with_note("KOEO"),
    );
    Ok(session)
}

#[test]
fn csv_exporter_round_trips_through_csv_parser() -> Result<(), Box<dyn std::error::Error>> {
    let original = load_lsx9_session()?;
    let csv_text = export_csv_string(&original)?;

    let first_line = csv_text.lines().next().unwrap_or("");
    assert_eq!(
        first_line,
        "Time (s),Engine RPM (rpm),Intake MAP (kPa),Coolant Temp (degC),Fuel System Status"
    );

    let reparsed = parse_csv_str(&csv_text)?;
    assert_eq!(reparsed.frame_count(), original.frame_count());
    assert_eq!(reparsed.channels().len(), original.channels().len());
    assert_eq!(reparsed.timestamps_ms(), original.timestamps_ms());

    let orig_map = original.channel_by_str("Intake MAP");
    let re_map = reparsed.channel_by_str("Intake MAP");
    assert!(orig_map.is_some() && re_map.is_some());
    if let (Some(a), Some(b)) = (orig_map, re_map) {
        assert_eq!(a.unit(), b.unit());
        for i in 0..original.frame_count() {
            assert_eq!(
                a.numeric_at(FrameIndex::new(i)),
                b.numeric_at(FrameIndex::new(i))
            );
        }
    }

    let re_loop = reparsed.channel_by_str("Fuel System Status");
    assert!(re_loop.is_some());
    if let Some(ch) = re_loop {
        assert_eq!(ch.category_at(FrameIndex::new(0)), None);
        assert_eq!(ch.category_at(FrameIndex::new(1)), Some("OL"));
        assert_eq!(ch.category_at(FrameIndex::new(2)), Some("CL"));
    }

    Ok(())
}

#[test]
fn json_exporter_produces_valid_structured_json() -> Result<(), Box<dyn std::error::Error>> {
    let session = load_lsx9_session()?;
    let json_text = export_json_string(&session)?;

    let doc: serde_json::Value = serde_json::from_str(&json_text)?;
    assert_eq!(doc["metadata"]["source_format"], "tc");
    assert_eq!(doc["metadata"]["protocol"], "OBD-II");
    assert_eq!(doc["metadata"]["sanitized"], true);
    assert_eq!(doc["frame_count"], 5);
    assert_eq!(doc["timestamps_ms"].as_array().map(Vec::len), Some(5));
    assert_eq!(doc["channels"].as_array().map(Vec::len), Some(4));
    assert_eq!(doc["channels"][1]["label"], "Intake MAP");
    assert_eq!(doc["channels"][1]["unit"], "kPa");
    assert!(doc["channels"][1]["values"][0].is_null());
    assert_eq!(doc["channels"][1]["values"][1], 96.0);
    assert_eq!(doc["channels"][3]["kind"], "categorical");
    assert_eq!(doc["channels"][3]["values"][2], "CL");
    assert_eq!(doc["faults"][0]["code"], "P0300");
    assert_eq!(doc["point_measurements"][0]["label"], "Battery voltage");
    assert_eq!(doc["point_measurements"][0]["unit"], "V");

    Ok(())
}

#[test]
fn mdf4_exporter_round_trips_through_mdf4_reader() -> Result<(), Box<dyn std::error::Error>> {
    let session = load_lsx9_session()?;
    let mf4_bytes = export_mdf4(&session)?;

    // Standard ASAM MDF4 magic header ("MDF     ").
    assert!(mf4_bytes.len() > 64);
    assert_eq!(&mf4_bytes[0..8], b"MDF     ");

    let tmp_path = std::env::temp_dir().join("veda_roundtrip_test.mf4");
    fs::write(&tmp_path, &mf4_bytes)?;

    let mdf = MDF::from_file(tmp_path.to_str().unwrap_or(""))?;
    let groups = mdf.channel_groups();
    assert_eq!(groups.len(), 1);

    let channels = groups[0].channels();
    // 1 master time channel + 4 session channels.
    assert_eq!(channels.len(), 5);

    let mut names = Vec::new();
    for ch in &channels {
        names.push(ch.name()?.unwrap_or_default());
        let values = ch.values()?;
        assert_eq!(values.len(), 5);
    }
    assert!(names.iter().any(|n| n == "time"));
    assert!(names.iter().any(|n| n == "Engine RPM"));
    assert!(names.iter().any(|n| n == "Intake MAP"));
    assert!(names.iter().any(|n| n == "Coolant Temp"));
    assert!(names.iter().any(|n| n == "Fuel System Status"));

    let _ = fs::remove_file(&tmp_path);
    Ok(())
}
