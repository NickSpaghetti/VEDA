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

#[test]
fn cli_plugin_init_and_verify_work_for_data_packs_and_manifests()
-> Result<(), Box<dyn std::error::Error>> {
    let example_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("data-packs")
        .join("foobar-motors.toml");
    let ex_out = Command::new(veda_bin())
        .args(["plugin", "verify", example_path.to_str().unwrap_or("")])
        .output()?;
    assert!(
        ex_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&ex_out.stderr)
    );
    let ex_doc: serde_json::Value = serde_json::from_slice(&ex_out.stdout)?;
    assert_eq!(ex_doc["valid"], true);
    assert_eq!(ex_doc["plugin_id"], "foobar-motors-pack");
    assert_eq!(ex_doc["vehicle_spec_count"], 1);
    assert_eq!(ex_doc["oem_dtc_count"], 1);

    let tmp_dir = std::env::temp_dir().join("veda_cli_plugin_test");
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir)?;

    let pack_path = tmp_dir.join("my-custom-pack.toml");
    let init_pack = Command::new(veda_bin())
        .args([
            "plugin",
            "init",
            "my-custom-pack",
            "--tier",
            "data-pack",
            "--output",
            pack_path.to_str().unwrap_or(""),
        ])
        .output()?;
    assert!(init_pack.status.success());

    let verify_pack = Command::new(veda_bin())
        .args(["plugin", "verify", pack_path.to_str().unwrap_or("")])
        .output()?;
    assert!(verify_pack.status.success());
    let vp_doc: serde_json::Value = serde_json::from_slice(&verify_pack.stdout)?;
    assert_eq!(vp_doc["valid"], true);
    assert_eq!(vp_doc["tier"], "data_pack");

    let wasm_path = tmp_dir.join("veda-plugin.toml");
    let init_wasm = Command::new(veda_bin())
        .args([
            "plugin",
            "init",
            "my-wasm-plugin",
            "--tier",
            "wasm",
            "--output",
            wasm_path.to_str().unwrap_or(""),
        ])
        .output()?;
    assert!(init_wasm.status.success());

    let verify_wasm = Command::new(veda_bin())
        .args(["plugin", "verify", wasm_path.to_str().unwrap_or("")])
        .output()?;
    assert!(verify_wasm.status.success());
    let wasm_doc: serde_json::Value = serde_json::from_slice(&verify_wasm.stdout)?;
    assert_eq!(wasm_doc["valid"], true);
    assert_eq!(wasm_doc["tier"], "wasm");

    let example_wasm = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("wasm-plugins")
        .join("foobar-vin-enricher")
        .join("foobar-vin-enricher.wasm");
    let bench = Command::new(veda_bin())
        .args([
            "plugin",
            "bench",
            example_wasm.to_str().unwrap_or(""),
            "--hook",
            "vin_enrich",
            "--input",
            r#"{"wmi":"FB1"}"#,
        ])
        .output()?;
    assert!(
        bench.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&bench.stderr)
    );
    let bench_doc: serde_json::Value = serde_json::from_slice(&bench.stdout)?;
    assert_eq!(bench_doc["status"], "ok");
    assert_eq!(bench_doc["fits_default_cap"], true);
    assert_eq!(bench_doc["output"]["model"], "Baz 2.0T");

    let _ = fs::remove_dir_all(&tmp_dir);
    Ok(())
}

#[test]
fn cli_plugin_verify_packed_wasm_and_bench_preview() -> Result<(), Box<dyn std::error::Error>> {
    let e85_wasm = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("wasm-plugins")
        .join("foobar-e85-blend")
        .join("foobar-e85-blend.wasm");
    let verify_packed = Command::new(veda_bin())
        .args(["plugin", "verify", e85_wasm.to_str().unwrap_or("")])
        .output()?;
    assert!(
        verify_packed.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&verify_packed.stderr)
    );
    let vp_wasm: serde_json::Value = serde_json::from_slice(&verify_packed.stdout)?;
    assert_eq!(vp_wasm["valid"], true);
    assert_eq!(vp_wasm["plugin_id"], "foobar-e85-blend");
    assert_eq!(vp_wasm["ui_panel_count"], 1);
    assert_eq!(vp_wasm["ui_page_count"], 1);

    let go_wasm = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("wasm-plugins")
        .join("foobar-go-injector-duty")
        .join("foobar-go-injector-duty.wasm");
    let preview_out = Command::new(veda_bin())
        .args([
            "plugin",
            "bench",
            go_wasm.to_str().unwrap_or(""),
            "--hook",
            "render_panel",
            "--input",
            r#"{"panel_id":"injector-duty","values":{"rpm":"6000","pw_ms":"16.0"}}"#,
            "--preview",
        ])
        .output()?;
    assert!(
        preview_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&preview_out.stderr)
    );
    let preview_text = String::from_utf8_lossy(&preview_out.stdout);
    assert!(preview_text.contains("Injector Duty Cycle"));
    assert!(preview_text.contains("80.0%"));
    assert!(preview_text.contains("metrics: peak_mem="));

    Ok(())
}

#[test]
fn cli_live_replay_records_crash_safe_csv_and_analyzes_cleanly()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join("sample_lsx9.tc");
    let out_csv = std::env::temp_dir().join("veda_cli_live_replay_test.csv");
    let _ = fs::remove_file(&out_csv);

    let live = Command::new(veda_bin())
        .args([
            "live",
            "--adapter",
            "replay",
            "--target",
            fixture.to_str().unwrap_or(""),
            "--speed",
            "0",
            "--max-frames",
            "3",
            "--output",
            out_csv.to_str().unwrap_or(""),
        ])
        .output()?;
    assert!(
        live.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&live.stderr)
    );
    let summary: serde_json::Value = serde_json::from_slice(&live.stdout)?;
    assert_eq!(summary["status"], "ok");
    assert_eq!(summary["adapter"], "replay");
    assert_eq!(summary["frames_written"], 3);

    let analyze = Command::new(veda_bin())
        .args(["analyze", out_csv.to_str().unwrap_or("")])
        .output()?;
    assert!(
        analyze.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&analyze.stderr)
    );
    let analyzed: serde_json::Value = serde_json::from_slice(&analyze.stdout)?;
    assert_eq!(analyzed["frame_count"], 3);

    let _ = fs::remove_file(&out_csv);
    Ok(())
}

#[test]
fn cli_plugin_import_obdb_generates_verified_data_pack() -> Result<(), Box<dyn std::error::Error>> {
    let tmp_dir = std::env::temp_dir().join(format!("veda-obdb-test-{}", std::process::id()));
    fs::create_dir_all(&tmp_dir)?;
    let in_json = tmp_dir.join("default.json");
    let out_toml = tmp_dir.join("sample-obdb.toml");

    fs::write(
        &in_json,
        r#"{
          "commands": [
            {
              "hdr": "7E0",
              "rax": "7E8",
              "cmd": { "22": "115E" },
              "signals": [
                {
                  "id": "TURBO_BOOST_ACT",
                  "path": "Engine",
                  "name": "Turbo Boost Actual",
                  "fmt": { "bix": 0, "len": 16, "mul": 0.01, "add": -100, "unit": "kpa" }
                }
              ]
            },
            {
              "hdr": "726",
              "bus": "ms-can",
              "cmd": { "22": "DD01" },
              "signals": [
                {
                  "id": "BCM_VOLT",
                  "path": "Body",
                  "name": "Battery Voltage",
                  "fmt": { "bix": 0, "len": 8, "mul": 0.1, "unit": "volts" }
                }
              ]
            }
          ]
        }"#,
    )?;

    let import_out = Command::new(veda_bin())
        .args([
            "plugin",
            "import-obdb",
            in_json.to_str().unwrap_or(""),
            "--id",
            "sample-obdb",
            "--output",
            out_toml.to_str().unwrap_or(""),
        ])
        .output()?;
    assert!(
        import_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&import_out.stderr)
    );
    let import_doc: serde_json::Value = serde_json::from_slice(&import_out.stdout)?;
    assert_eq!(import_doc["plugin_id"], "sample-obdb");
    assert_eq!(import_doc["signals_imported"], 2);
    assert_eq!(import_doc["signals_skipped"], 0);

    let verify_out = Command::new(veda_bin())
        .args(["plugin", "verify", out_toml.to_str().unwrap_or("")])
        .output()?;
    assert!(
        verify_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&verify_out.stderr)
    );
    let verify_doc: serde_json::Value = serde_json::from_slice(&verify_out.stdout)?;
    assert_eq!(verify_doc["valid"], true);
    assert_eq!(verify_doc["signal_def_count"], 2);

    let _ = fs::remove_dir_all(&tmp_dir);
    Ok(())
}

#[test]
fn cli_obd_bench_rate_replay_measures_four_channel_tiers() -> Result<(), Box<dyn std::error::Error>>
{
    let out = Command::new(veda_bin())
        .args(["obd", "bench-rate", "--adapter", "replay", "--frames", "2"])
        .output()?;
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    assert_eq!(doc["adapter"], "replay");
    assert_eq!(doc["tiers"].as_array().map(Vec::len), Some(4));
    assert_eq!(doc["tiers"][0]["channel_count"], 4);
    assert_eq!(doc["tiers"][3]["channel_count"], 16);
    Ok(())
}
