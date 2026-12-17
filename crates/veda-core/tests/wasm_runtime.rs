#![forbid(unsafe_code)]

//! Unit tests for `veda_core::wasm_runtime` verifying WASI `stdin` -> `stdout`
//! JSON execution, exact peak memory tracking, CPU fuel exhaustion traps, and
//! linear memory cap OOM traps.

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

/// Builds a tiny valid WASI `_start` module that writes `json_payload` to fd 1 (`stdout`).
fn build_stdout_wasi_module(json_payload: &[u8]) -> Vec<u8> {
    let mut wasm = vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];

    // Type section:
    // type 0: (i32, i32, i32, i32) -> (i32)  [fd_write]
    // type 1: () -> ()                       [_start]
    let types = [
        2, // count
        0x60, 4, 0x7f, 0x7f, 0x7f, 0x7f, 1, 0x7f, // type 0
        0x60, 0, 0, // type 1
    ];
    wasm.extend(section(1, &types));

    // Import section: wasi_snapshot_preview1.fd_write : func type 0
    let mut imp = vec![1];
    let mod_name = b"wasi_snapshot_preview1";
    push_uleb(&mut imp, u32::try_from(mod_name.len()).unwrap_or(0));
    imp.extend_from_slice(mod_name);
    let fn_name = b"fd_write";
    push_uleb(&mut imp, u32::try_from(fn_name.len()).unwrap_or(0));
    imp.extend_from_slice(fn_name);
    imp.push(0x00); // func import
    imp.push(0x00); // type 0
    wasm.extend(section(2, &imp));

    // Function section: 1 local func (_start) of type 1
    wasm.extend(section(3, &[1, 1]));

    // Memory section: 1 page (64 KiB) min
    wasm.extend(section(5, &[1, 0x00, 1]));

    // Export section: "memory" -> mem 0, "_start" -> func 1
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

    // Code section: call fd_write(1, iovs_ptr=0, iovs_len=1, nwritten_ptr=16), drop
    let body = [
        0, // 0 locals
        0x41, 1, // i32.const 1 (stdout)
        0x41, 0, // i32.const 0 (iovs at offset 0)
        0x41, 1, // i32.const 1 (1 iovec)
        0x41, 16, // i32.const 16 (nwritten)
        0x10, 0,    // call 0 (fd_write)
        0x1a, // drop
        0x0b, // end
    ];
    let mut code = vec![1];
    push_uleb(&mut code, u32::try_from(body.len()).unwrap_or(0));
    code.extend_from_slice(&body);
    wasm.extend(section(10, &code));

    // Data section:
    // Segment 0 at offset 0: iovec { ptr = 32u32, len = json_payload.len() as u32 }
    // Segment 1 at offset 32: json_payload bytes
    let payload_len = u32::try_from(json_payload.len()).unwrap_or(0);
    let mut iov = Vec::with_capacity(8);
    iov.extend_from_slice(&32u32.to_le_bytes());
    iov.extend_from_slice(&payload_len.to_le_bytes());

    let mut data = vec![2];
    // seg 0
    data.extend_from_slice(&[0x00, 0x41, 0, 0x0b]);
    push_uleb(&mut data, 8);
    data.extend_from_slice(&iov);
    // seg 1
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
    let body = [0, 0x03, 0x40, 0x0c, 0, 0x0b, 0x0b]; // loop { br 0 }
    let mut code = vec![1];
    push_uleb(&mut code, u32::try_from(body.len()).unwrap_or(0));
    code.extend_from_slice(&body);
    wasm.extend(section(10, &code));
    wasm
}

/// Builds a module requesting 32 pages (2 MiB) initial memory to test OOM cap enforcement.
fn build_oom_module() -> Vec<u8> {
    let mut wasm = vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
    wasm.extend(section(1, &[1, 0x60, 0, 0]));
    wasm.extend(section(3, &[1, 0]));
    wasm.extend(section(5, &[1, 0x00, 32])); // 32 pages = 2 MiB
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
        WasmLimits::from_mb(1, 100_000), // 1 MiB cap < 2 MiB requested
    );
    assert_eq!(oom_report.status, WasmStatus::OomTrapped);
}
