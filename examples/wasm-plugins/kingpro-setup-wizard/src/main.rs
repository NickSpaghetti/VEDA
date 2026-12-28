#![forbid(unsafe_code)]

//! Interactive 5-step KingPro / Launch EasyDiag 4 VCI Setup Wizard built on `veda-plugin-sdk`.
//!
//! Compiles to `wasm32-wasip1` with zero `unsafe` code and zero access to raw secrets.
//! The VEDA host encrypts extracted Layer 1 unlock blobs at rest and passes only safe
//! read-only status metadata inside `req.state["host_status"]`.

use serde_json::Value;
use veda_plugin_sdk::{BadgeTone, Panel, PanelRequest, run_panel_plugin};

fn main() {
    run_panel_plugin(render_wizard);
}

fn render_wizard(req: PanelRequest) -> Panel {
    let prev_step = req
        .state
        .as_ref()
        .and_then(|s| s.get("step"))
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .clamp(1, 5);

    let step = match req.action_id.as_deref() {
        Some("next_step") => (prev_step + 1).min(5),
        Some("prev_step") => prev_step.saturating_sub(1).max(1),
        Some("goto_step_1") => 1,
        Some("goto_step_2") => 2,
        Some("goto_step_3") => 3,
        Some("goto_step_4" | "probe_firmware" | "refresh_devices") => 4,
        Some("goto_step_5" | "run_live_check") => 5,
        _ => prev_step,
    };

    let host = req
        .state
        .as_ref()
        .and_then(|s| s.get("host_status"))
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));

    let blobs_imported = host
        .get("blobs_imported")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let auth_token_bytes = host
        .get("auth_token_bytes")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let sw_load_bytes = host
        .get("sw_load_bytes")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let pack_name = host
        .get("pack_name")
        .and_then(Value::as_str)
        .unwrap_or("Not detected");

    let bt_address = req
        .str_val("bt_address")
        .map(str::to_owned)
        .or_else(|| {
            host.get("bt_address")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_default();

    let can_bus = req
        .str_val("can_bus")
        .map(str::to_owned)
        .or_else(|| {
            host.get("can_bus")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "hs-can".to_owned());

    let fw_boot = host.get("fw_boot").and_then(Value::as_str);
    let fw_download = host.get("fw_download").and_then(Value::as_str);
    let fw_compatible = host
        .get("fw_compatible")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let fw_warning = host.get("fw_warning").and_then(Value::as_str);
    let masked_serial = host.get("masked_serial").and_then(Value::as_str);

    let live_ok = host
        .get("live_ok")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let live_rpm = host.get("live_rpm").and_then(Value::as_f64);
    let live_voltage_v = host.get("live_voltage_v").and_then(Value::as_f64);
    let live_coolant_c = host.get("live_coolant_c").and_then(Value::as_f64);
    let live_masked_vin = host.get("live_masked_vin").and_then(Value::as_str);
    let last_error = host.get("last_error").and_then(Value::as_str);

    let mut panel = Panel::new("KingPro VCI Setup Wizard")
        .subtitle("Passive one-time local setup for direct raw-CAN control with zero cloud or app mods.");

    panel = match step {
        1 => panel
            .badge("Step 1 of 5: Overview", BadgeTone::Accent)
            .text(
                "VEDA can talk directly to KingBolen KingPro and Launch EasyDiag 4 adapters over \
                 Classic Bluetooth SPP without a phone, cloud account, or modified mobile app.",
            )
            .callout(
                "Important Firmware Warning",
                "After completing setup, do not reconnect this adapter to the eDiag mobile app. \
                 eDiag automatically updates dongle firmware on connect, which can block local \
                 Layer 1 unlock.",
                BadgeTone::Danger,
            )
            .kv_list(vec![
                ("Verified Baseline".to_owned(), "V1.33.001 / V33.02".to_owned()),
                ("Bluetooth Link".to_owned(), "Classic SPP RFCOMM Channel 1".to_owned()),
                ("Secret Handling".to_owned(), "Encrypted at rest, never shown in UI".to_owned()),
            ])
            .button("next_step", "Continue to Step 2"),
        2 => panel
            .badge("Step 2 of 5: Capture DiagnoseLog", BadgeTone::Accent)
            .text(
                "Run one normal EOBD2 session in the stock eDiag app so it writes a local \
                 DiagnoseLog containing your adapter's own Layer 1 unlock frames.",
            )
            .kv_list(vec![
                ("1. Plug In".to_owned(), "Connect dongle to vehicle OBD-II port (ignition ON)".to_owned()),
                ("2. Run EOBD2".to_owned(), "Open eDiag once and read live data or DTCs".to_owned()),
                ("3. Close App".to_owned(), "Force-close eDiag when the session finishes".to_owned()),
            ])
            .text("Optional ADB pull command from a connected Android phone:")
            .code_block("veda pull --diagnoselog --out ./diagnoselog")
            .divider()
            .button("prev_step", "Back to Step 1")
            .button("next_step", "Continue to Step 3"),
        3 => {
            let mut p = panel.badge("Step 3 of 5: Import DiagnoseLog", BadgeTone::Accent);
            if blobs_imported {
                p = p
                    .badge("Unlock Blobs Stored Encrypted", BadgeTone::Success)
                    .kv_list(vec![
                        (
                            "21 18 02 Auth Token".to_owned(),
                            format!("{auth_token_bytes} bytes (verified)"),
                        ),
                        (
                            "21 17 00 Software Load".to_owned(),
                            format!("{sw_load_bytes} bytes (verified)"),
                        ),
                        ("Diagnostic Pack".to_owned(), pack_name.to_owned()),
                        (
                            "At-Rest Storage".to_owned(),
                            "ChaCha20-Poly1305 encrypted".to_owned(),
                        ),
                    ]);
            } else {
                p = p.callout(
                    "Unlock Blobs Not Imported Yet",
                    "Upload your DiagnoseLog file using the Import DiagnoseLog form on this page \
                     or import it via veda pull --diagnoselog. VEDA streams only the opening lines \
                     and stores both blobs encrypted at rest.",
                    BadgeTone::Accent,
                );
            }
            if let Some(err) = last_error {
                p = p.callout("Import Error", err, BadgeTone::Danger);
            }
            p.divider()
                .button("prev_step", "Back to Step 2")
                .button("next_step", "Continue to Step 4")
        }
        4 => {
            let paired_list: Vec<(String, String)> = host
                .get("paired_devices")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| {
                            let addr = item.get("address").and_then(Value::as_str)?;
                            let name = item.get("name").and_then(Value::as_str).unwrap_or(addr);
                            Some((addr.to_owned(), format!("{name} ({addr})")))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let selected_paired = req
                .str_val("paired_device")
                .map(str::to_owned)
                .unwrap_or_default();

            let mut p = panel
                .badge("Step 4 of 5: Unpair Phone & Verify Firmware", BadgeTone::Accent)
                .callout(
                    "Unpair From Your Phone First",
                    "Open your phone's Bluetooth settings and forget or unpair the dongle \
                     (do not only force-close eDiag). This stops eDiag from auto-updating \
                     firmware or stealing the single SPP channel.",
                    BadgeTone::Danger,
                )
                .text(
                    "Pair the dongle with this computer using Classic Bluetooth Just Works \
                     pairing (no PIN). Pick a paired adapter below or enter a Bluetooth MAC \
                     (Linux) or serial path (/dev/cu.* on macOS, \\\\.\\COMx on Windows).",
                );

            if !paired_list.is_empty() {
                let mut opts = vec![("".to_owned(), "Use manual address below".to_owned())];
                opts.extend(paired_list);
                p = p.select(
                    "paired_device",
                    "Discovered Paired Adapters",
                    opts,
                    selected_paired,
                );
            }

            p = p
                .button("refresh_devices", "Refresh Paired Devices")
                .input(
                    "bt_address",
                    "Manual Override: Bluetooth MAC or Serial Device Path",
                    "AA:BB:CC:DD:EE:FF or /dev/rfcomm0",
                    bt_address,
                )
                .button("probe_firmware", "Probe Dongle Firmware (21 05)");

            if let (Some(boot), Some(dl)) = (fw_boot, fw_download) {
                if fw_compatible {
                    p = p.badge(
                        format!("Verified Compatible Firmware ({boot} / {dl})"),
                        BadgeTone::Success,
                    );
                } else {
                    p = p.callout(
                        "Firmware Version Warning",
                        fw_warning.unwrap_or(
                            "Detected firmware differs from verified baseline V1.33.001 / V33.02.",
                        ),
                        BadgeTone::Danger,
                    );
                }
                let mut rows = vec![
                    ("Bootloader".to_owned(), boot.to_owned()),
                    ("Download".to_owned(), dl.to_owned()),
                ];
                if let Some(serial) = masked_serial {
                    rows.push(("Adapter Serial".to_owned(), serial.to_owned()));
                }
                p = p.kv_list(rows);
            }

            if let Some(err) = last_error {
                p = p.callout("Probe Error", err, BadgeTone::Danger);
            }

            p.divider()
                .button("prev_step", "Back to Step 3")
                .button("next_step", "Continue to Step 5")
        }
        _ => {
            let mut p = panel.badge("Step 5 of 5: Live Car Sanity Check", BadgeTone::Accent);
            if !blobs_imported {
                p = p.callout(
                    "Missing Unlock Blobs",
                    "Go back to Step 3 and import your DiagnoseLog before running a live vehicle check.",
                    BadgeTone::Danger,
                );
            } else {
                p = p
                    .text(
                        "Plug the adapter into your vehicle with the ignition ON, select the CAN \
                         bus profile, and run a live sanity check (Layer 1 unlock, pin-mux, raw \
                         CAN Mode 01 RPM and voltage, plus Mode 09 masked VIN).",
                    )
                    .select(
                        "can_bus",
                        "Vehicle CAN Bus Profile",
                        vec![
                            ("hs-can", "HS-CAN (500 kbps, pins 6 and 14)"),
                            ("ms-can", "MS-CAN (125 kbps, pins 3 and 11, Ford)"),
                        ],
                        can_bus,
                    )
                    .button("run_live_check", "Run Live Car Sanity Check");
            }

            if live_ok {
                p = p.badge("Adapter Ready for Live Capture", BadgeTone::Success);
                let mut rows = Vec::new();
                if let Some(rpm) = live_rpm {
                    rows.push(("Engine Speed".to_owned(), format!("{rpm:.0} RPM")));
                }
                if let Some(v) = live_voltage_v {
                    rows.push(("Battery Voltage".to_owned(), format!("{v:.2} V")));
                }
                if let Some(c) = live_coolant_c {
                    rows.push(("Coolant Temperature".to_owned(), format!("{c:.0} C")));
                }
                if let Some(vin) = live_masked_vin {
                    rows.push(("Masked VIN".to_owned(), vin.to_owned()));
                }
                if !rows.is_empty() {
                    p = p.kv_list(rows);
                }
            }

            if let Some(err) = last_error {
                p = p.callout("Live Check Error", err, BadgeTone::Danger);
            }

            p.divider().button("prev_step", "Back to Step 4")
        }
    };

    panel.with_state(serde_json::json!({
        "step": step,
        "host_status": host,
    }))
}
