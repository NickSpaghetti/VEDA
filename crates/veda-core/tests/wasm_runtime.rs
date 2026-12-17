#![forbid(unsafe_code)]

//! Integration tests for `veda_core::wasm_runtime`.
//!
//! Verifies WASI `stdin` -> `stdout` JSON execution, exact peak memory
//! tracking, CPU fuel exhaustion traps, and linear memory cap OOM traps.

use veda_core::wasm_runtime::{WasmLimits, WasmStatus, invoke_wasm_plugin, validate_wasm_binary};

fn push_uleb(out: &mut Vec<u8>, mut v: u32) {
    loop {
        let mut byte = u8::try_from(v & 0x7f).unwrap_or(0);
        v >>= 7;
        if v != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if v == 0 {
            break;
        }
    }
}

fn section(id: u8, payload: &[u8]) -> Vec<u8> {
    let mut s = vec![id];
    push_uleb(&mut s, u32::try_from(payload.len()).unwrap_or(0));
    s.extend_from_slice(payload);
    s
}

/// Builds a tiny valid WASI `_start` module that writes `json_payload` to `stdout`.
fn build_stdout_wasi_module(json_payload: &[u8]) -> Vec<u8> {
    let mut wasm = vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];

    let types = [2, 0x60, 4, 0x7f, 0x7f, 0x7f, 0x7f, 1, 0x7f, 0x60, 0, 0];
    wasm.extend(section(1, &types));

    let mut imp = vec![1];
    let mod_name = b"wasi_snapshot_preview1";
    push_uleb(&mut imp, u32::try_from(mod_name.len()).unwrap_or(0));
    imp.extend_from_slice(mod_name);
    let fn_name = b"fd_write";
    push_uleb(&mut imp, u32::try_from(fn_name.len()).unwrap_or(0));
    imp.extend_from_slice(fn_name);
    imp.push(0x00);
    imp.push(0x00);
    wasm.extend(section(2, &imp));

    wasm.extend(section(3, &[1, 1]));

    wasm.extend(section(5, &[1, 0x00, 1]));

    let mut exp = vec![2];
    exp.push(6);
    exp.extend_from_slice(b"memory");
    exp.push(0x02);
    exp.push(0);
    exp.push(6);
    exp.extend_from_slice(b"_start");
    exp.push(0x00);
    exp.push(1);
    wasm.extend(section(7, &exp));

    let body = [0, 0x41, 1, 0x41, 0, 0x41, 1, 0x41, 16, 0x10, 0, 0x1a, 0x0b];
    let mut code = vec![1];
    push_uleb(&mut code, u32::try_from(body.len()).unwrap_or(0));
    code.extend_from_slice(&body);
    wasm.extend(section(10, &code));

    let payload_len = u32::try_from(json_payload.len()).unwrap_or(0);
    let mut iov = Vec::with_capacity(8);
    iov.extend_from_slice(&32u32.to_le_bytes());
    iov.extend_from_slice(&payload_len.to_le_bytes());

    let mut data = vec![2];
    data.extend_from_slice(&[0x00, 0x41, 0, 0x0b]);
    push_uleb(&mut data, 8);
    data.extend_from_slice(&iov);
    data.extend_from_slice(&[0x00, 0x41, 32, 0x0b]);
    push_uleb(&mut data, payload_len);
    data.extend_from_slice(json_payload);
    wasm.extend(section(11, &data));

    wasm
}

/// Builds a tiny valid WASI `_start` module that loops forever to test fuel traps.
fn build_infinite_loop_module() -> Vec<u8> {
    let mut wasm = vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
    wasm.extend(section(1, &[1, 0x60, 0, 0]));
    wasm.extend(section(3, &[1, 0]));
    wasm.extend(section(5, &[1, 0x00, 1]));
    let mut exp = vec![1, 6];
    exp.extend_from_slice(b"_start");
    exp.extend_from_slice(&[0x00, 0]);
    wasm.extend(section(7, &exp));
    let body = [0, 0x03, 0x40, 0x0c, 0, 0x0b, 0x0b];
    let mut code = vec![1];
    push_uleb(&mut code, u32::try_from(body.len()).unwrap_or(0));
    code.extend_from_slice(&body);
    wasm.extend(section(10, &code));
    wasm
}

/// Builds a module requesting 32 pages of initial memory to test OOM cap enforcement.
fn build_oom_module() -> Vec<u8> {
    let mut wasm = vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
    wasm.extend(section(1, &[1, 0x60, 0, 0]));
    wasm.extend(section(3, &[1, 0]));
    wasm.extend(section(5, &[1, 0x00, 32]));
    let mut exp = vec![1, 6];
    exp.extend_from_slice(b"_start");
    exp.extend_from_slice(&[0x00, 0]);
    wasm.extend(section(7, &exp));
    let body = [0, 0x0b];
    let mut code = vec![1];
    push_uleb(&mut code, u32::try_from(body.len()).unwrap_or(0));
    code.extend_from_slice(&body);
    wasm.extend(section(10, &code));
    wasm
}

#[test]
fn wasi_stdio_json_plugin_executes_and_reports_exact_memory_and_fuel()
-> Result<(), Box<dyn std::error::Error>> {
    let wasm = build_stdout_wasi_module(
        br#"{"model":"Baz 2.0T","trim":"Sport","aspiration":"turbo","fuel_type":"gasoline"}"#,
    );
    validate_wasm_binary(&wasm)?;

    let report = invoke_wasm_plugin(
        &wasm,
        "vin_enrich",
        &serde_json::json!({"wmi": "FB1", "masked_vin_17": "FB100000000000000"}),
        WasmLimits::default(),
    );
    assert_eq!(report.status, WasmStatus::Ok, "err: {:?}", report.error);
    assert_eq!(report.peak_memory_bytes, 65_536);
    assert!(report.fuel_consumed > 0);
    assert!(report.fits_default_cap);
    assert_eq!(
        report
            .output
            .as_ref()
            .and_then(|v| v.get("model"))
            .and_then(serde_json::Value::as_str),
        Some("Baz 2.0T")
    );
    Ok(())
}

#[test]
fn infinite_loop_traps_on_cpu_fuel_and_excess_memory_traps_on_oom() {
    let loop_wasm = build_infinite_loop_module();
    let loop_report = invoke_wasm_plugin(
        &loop_wasm,
        "vin_enrich",
        &serde_json::json!({}),
        WasmLimits::from_mb(2, 10_000),
    );
    assert_eq!(loop_report.status, WasmStatus::FuelExhausted);
    assert!(loop_report.fuel_consumed > 0);

    let oom_wasm = build_oom_module();
    let oom_report = invoke_wasm_plugin(
        &oom_wasm,
        "vin_enrich",
        &serde_json::json!({}),
        WasmLimits::from_mb(1, 100_000),
    );
    assert_eq!(oom_report.status, WasmStatus::OomTrapped);
}

#[test]
fn multi_memory_oversized_table_and_repack_manifest_are_hardened() {
    let mut multi_mem = vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
    multi_mem.extend_from_slice(&[0x05, 0x05, 0x02, 0x00, 0x01, 0x00, 0x01]);
    assert!(veda_core::wasm_runtime::validate_wasm_binary(&multi_mem).is_err());

    let mut big_table = vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
    big_table.extend_from_slice(&[0x04, 0x06, 0x01, 0x70, 0x00, 0xa0, 0x8d, 0x06]);
    let table_report = invoke_wasm_plugin(
        &big_table,
        "render_panel",
        &serde_json::json!({}),
        WasmLimits::default(),
    );
    assert_ne!(table_report.status, WasmStatus::Ok);

    let base_wasm = build_infinite_loop_module();
    let m1 = r#"
id = "repack-test"
name = "Repack V1"
version = "1.0.0"
tier = "wasm"
targets = ["web"]
description = "First version."
"#;
    let m2 = r#"
id = "repack-test"
name = "Repack V2"
version = "2.0.0"
tier = "wasm"
targets = ["web"]
description = "Second version."
"#;
    let packed1 = veda_core::wasm_runtime::embed_manifest_in_wasm(&base_wasm, m1);
    assert!(packed1.is_ok());
    if let Ok(p1) = packed1 {
        let packed2 = veda_core::wasm_runtime::embed_manifest_in_wasm(&p1, m2);
        assert!(packed2.is_ok());
        if let Ok(p2) = packed2 {
            let extracted = veda_core::wasm_runtime::extract_manifest_from_wasm(&p2);
            assert!(extracted.is_ok());
            if let Ok(Some(text)) = extracted {
                assert!(text.contains("Repack V2"));
                assert!(!text.contains("Repack V1"));
            }
        }
    }
}

#[test]
fn polyglot_rust_sdk_and_tinygo_wasm_ui_plugins_execute_cleanly() -> Result<(), std::io::Error> {
    let examples_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("wasm-plugins");

    let rust_wasm = std::fs::read(
        examples_dir
            .join("foobar-e85-blend")
            .join("foobar-e85-blend.wasm"),
    )?;
    let rust_report = invoke_wasm_plugin(
        &rust_wasm,
        "render_panel",
        &serde_json::json!({
            "panel_id": "e85-blend",
            "values": { "target_e": "60", "tank_gal": "15", "pump_gas": "e10" }
        }),
        WasmLimits::default(),
    );
    assert_eq!(
        rust_report.status,
        WasmStatus::Ok,
        "rust sdk plugin err={:?} stderr={:?}",
        rust_report.error,
        rust_report.stderr
    );
    if let Some(out) = rust_report.output {
        let panel = veda_core::plugin_ui::Panel::from_json_value(out);
        assert!(panel.is_ok(), "invalid rust panel: {panel:?}");
        if let Ok(p) = panel {
            let text = p.render_plain_text();
            assert!(text.contains("E60"));
            assert!(text.contains("10.00"));
        }
    }

    let go_wasm = std::fs::read(
        examples_dir
            .join("foobar-go-injector-duty")
            .join("foobar-go-injector-duty.wasm"),
    )?;
    let go_report = invoke_wasm_plugin(
        &go_wasm,
        "render_panel",
        &serde_json::json!({
            "panel_id": "injector-duty",
            "values": { "rpm": "6000", "pw_ms": "16.0" }
        }),
        WasmLimits::default(),
    );
    assert_eq!(
        go_report.status,
        WasmStatus::Ok,
        "go plugin err={:?} stderr={:?}",
        go_report.error,
        go_report.stderr
    );
    if let Some(out) = go_report.output {
        let panel = veda_core::plugin_ui::Panel::from_json_value(out);
        assert!(panel.is_ok(), "invalid go panel: {panel:?}");
        if let Ok(p) = panel {
            let text = p.render_plain_text();
            assert!(text.contains("80.0%"));
            assert!(text.contains("20.00 ms"));
        }
    }

    Ok(())
}
