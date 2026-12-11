#![forbid(unsafe_code)]

//! End-to-end CLI tests invoking the compiled `veda` binary against sanitized fixtures.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn veda_bin() -> &'static str {
    env!("CARGO_BIN_EXE_veda")
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join(name)
}

#[test]
fn cli_sanitize_check_succeeds_on_committed_fixture() -> Result<(), Box<dyn std::error::Error>> {
    let out = Command::new(veda_bin())
        .args([
            "sanitize",
            "--check",
            "--scrub-timestamps",
            fixture("sample_lsx9.tc").to_str().unwrap_or(""),
        ])
        .output()?;

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    assert_eq!(doc["clean"], true);
    assert_eq!(doc["mode"], "check");
    Ok(())
}

#[test]
fn cli_convert_supports_csv_json_and_mf4() -> Result<(), Box<dyn std::error::Error>> {
    let tmp_dir = std::env::temp_dir().join("veda_cli_convert_test");
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir)?;

    let input = fixture("sample_lsx9.tc");
    let input_str = input.to_str().unwrap_or("");

    // CSV
    let csv_out = tmp_dir.join("out.csv");
    let res = Command::new(veda_bin())
        .args([
            "convert",
            "--to",
            "csv",
            input_str,
            "-o",
            csv_out.to_str().unwrap_or(""),
        ])
        .output()?;
    assert!(res.status.success());
    let csv_text = fs::read_to_string(&csv_out)?;
    assert!(csv_text.starts_with("Time (s),Engine RPM (rpm),Intake MAP (kPa)"));

    // JSON
    let json_out = tmp_dir.join("out.json");
    let res = Command::new(veda_bin())
        .args([
            "convert",
            "--to",
            "json",
            input_str,
            "-o",
            json_out.to_str().unwrap_or(""),
        ])
        .output()?;
    assert!(res.status.success());
    let json_doc: serde_json::Value = serde_json::from_str(&fs::read_to_string(&json_out)?)?;
    assert_eq!(json_doc["frame_count"], 5);

    // ASAM MDF4
    let mf4_out = tmp_dir.join("out.mf4");
    let res = Command::new(veda_bin())
        .args([
            "convert",
            "--to",
            "mf4",
            input_str,
            "-o",
            mf4_out.to_str().unwrap_or(""),
        ])
        .output()?;
    assert!(res.status.success());
    let mf4_bytes = fs::read(&mf4_out)?;
    assert_eq!(&mf4_bytes[0..8], b"MDF     ");

    let _ = fs::remove_dir_all(&tmp_dir);
    Ok(())
}

#[test]
fn cli_analyze_emits_structured_json_on_stdout() -> Result<(), Box<dyn std::error::Error>> {
    let out = Command::new(veda_bin())
        .args(["analyze", fixture("sample_lsx9.tc").to_str().unwrap_or("")])
        .output()?;

    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    assert_eq!(doc["frame_count"], 5);
    assert_eq!(doc["closed_loop_frames"], 3);
    assert_eq!(doc["boost_peak"]["value"], 175.0);
    Ok(())
}

#[test]
fn cli_validate_passes_valid_report_and_fails_hallucinated_report()
-> Result<(), Box<dyn std::error::Error>> {
    let tmp_dir = std::env::temp_dir().join("veda_cli_validate_test");
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir)?;

    let valid_path = tmp_dir.join("valid_report.json");
    fs::write(
        &valid_path,
        r#"{
            "schema_version": "1.0.0",
            "session_id": "sample_lsx9",
            "urgency": "monitor",
            "overview": {"plain_english": "Normal drive.", "technical": "Peak MAP 175 kPa."},
            "findings": [{
                "id": "obs_boost",
                "category": "observed",
                "title": {"plain_english": "Boost builds", "technical": "Peak MAP 175 kPa"},
                "detail": {"plain_english": "Healthy.", "technical": "Max MAP 175.0 kPa F1-F4."},
                "evidence": [{
                    "kind": "frame_range",
                    "channel": "Intake MAP",
                    "start_frame": 1,
                    "end_frame": 4,
                    "metric": "max",
                    "value": 175.0,
                    "unit": "kPa"
                }]
            }]
        }"#,
    )?;

    let ok_out = Command::new(veda_bin())
        .args([
            "validate",
            fixture("sample_lsx9.tc").to_str().unwrap_or(""),
            valid_path.to_str().unwrap_or(""),
        ])
        .output()?;
    assert!(ok_out.status.success());
    let ok_doc: serde_json::Value = serde_json::from_slice(&ok_out.stdout)?;
    assert_eq!(ok_doc["valid"], true);

    let bad_path = tmp_dir.join("bad_report.json");
    fs::write(
        &bad_path,
        r#"{
            "schema_version": "1.0.0",
            "session_id": "sample_lsx9",
            "urgency": "service_soon",
            "overview": {"plain_english": "Bad.", "technical": "Hallucinated."},
            "findings": [{
                "id": "obs_fake",
                "category": "observed",
                "title": {"plain_english": "Fake", "technical": "Fake"},
                "detail": {"plain_english": "Wrong number.", "technical": "Wrong number."},
                "evidence": [{
                    "kind": "frame_range",
                    "channel": "Intake MAP",
                    "start_frame": 1,
                    "end_frame": 4,
                    "metric": "max",
                    "value": 999.0,
                    "unit": "kPa"
                }]
            }]
        }"#,
    )?;

    let bad_out = Command::new(veda_bin())
        .args([
            "validate",
            fixture("sample_lsx9.tc").to_str().unwrap_or(""),
            bad_path.to_str().unwrap_or(""),
        ])
        .output()?;
    assert!(!bad_out.status.success());
    let bad_doc: serde_json::Value = serde_json::from_slice(&bad_out.stdout)?;
    assert_eq!(bad_doc["valid"], false);
    assert_eq!(bad_doc["violations"][0]["code"], "value_mismatch");

    let _ = fs::remove_dir_all(&tmp_dir);
    Ok(())
}

#[test]
fn cli_returns_nonzero_and_structured_error_on_missing_file()
-> Result<(), Box<dyn std::error::Error>> {
    let out = Command::new(veda_bin())
        .args(["analyze", "/nonexistent/does_not_exist.tc"])
        .output()?;
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("\"code\":\"io_error\""));
    Ok(())
}
