//! CLI subcommands for direct `veda-obd` live adapter diagnostics (`veda obd ...`).

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::Subcommand;
use veda_obd::kingpro::{
    DEFAULT_MAX_LOG_BYTES, KingProSession, extract_unlock_blobs_from_reader, open_kingpro_stream,
};
use veda_obd::{
    CanBus, CanFilter, CanTransport, Elm327Transport, IsoTpChannel, LiveAdapterKind, Obd2DtcMode,
    ObdError, ObdTransport, PCM_PHYSICAL_RX_ID, PCM_PHYSICAL_TX_ID, query_obd2_dtcs,
    query_uds_dtcs_by_status_mask, recommend_presets_for_dtcs, run_live_sanity_check,
    run_poll_rate_benchmark,
};

use crate::live::LiveAdapter;

/// Top-level `veda obd` subcommands.
#[derive(Debug, Subcommand)]
pub enum ObdAction {
    /// Direct `KingBolen` `KingPro` / Launch `EasyDiag` 4 VCI commands.
    Kingpro {
        #[command(subcommand)]
        action: KingProAction,
    },
    /// Run a live OBD-II (Modes `03`/`07`/`0A`) and UDS `0x19` DTC scan over `kingpro` or `elm327`.
    Scan {
        /// Adapter backend (`kingpro` or `elm327`).
        #[arg(long, value_enum, default_value_t = LiveAdapter::Elm327)]
        adapter: LiveAdapter,
        /// Bluetooth MAC, TCP `host:port`, or serial device path.
        #[arg(long)]
        target: String,
        /// Path to a local `DiagnoseLog` (required for `--adapter kingpro`).
        #[arg(long)]
        diagnoselog: Option<PathBuf>,
        /// Target CAN bus profile (`hs-can` or `ms-can`).
        #[arg(long, default_value = "hs-can")]
        bus: String,
    },
    /// Measure actual PIDs/sec and frames/sec at 4, 8, 12, and 16 channels across an adapter.
    BenchRate {
        /// Adapter backend (`kingpro`, `elm327`, or `replay`).
        #[arg(long, value_enum, default_value_t = LiveAdapter::Elm327)]
        adapter: LiveAdapter,
        /// Bluetooth MAC, TCP `host:port`, serial device path, or unused placeholder for `replay`.
        #[arg(long, default_value = "replay")]
        target: String,
        /// Path to a local `DiagnoseLog` (required for `--adapter kingpro`).
        #[arg(long)]
        diagnoselog: Option<PathBuf>,
        /// Target CAN bus profile (`hs-can` or `ms-can`).
        #[arg(long, default_value = "hs-can")]
        bus: String,
        /// Complete frames to poll per channel tier (`4`, `8`, `12`, `16`).
        #[arg(long, default_value_t = 3)]
        frames: usize,
    },
}

/// Subcommands under `veda obd kingpro`.
#[derive(Debug, Subcommand)]
pub enum KingProAction {
    /// Verify a local `DiagnoseLog` and report safe unlock blob metadata (never prints raw secrets).
    Extract {
        /// Path to a local plaintext `DiagnoseLog` file.
        diagnoselog: PathBuf,
    },
    /// Probe adapter identity (`21 03`) and firmware compatibility (`21 05`) without unlocking.
    Probe {
        /// Bluetooth MAC address (Linux `BlueZ`) or serial device path (`/dev/rfcomm0`, `/dev/cu.*`, `\\.\COMx`).
        target: String,
    },
    /// Run a cold-start Layer 1 unlock + live vehicle sanity check (Mode 01 RPM/voltage + Mode 09 masked VIN).
    Check {
        /// Bluetooth MAC address (Linux `BlueZ`) or serial device path.
        target: String,
        /// Path to a local plaintext `DiagnoseLog` containing your adapter's Layer 1 unlock frames.
        #[arg(long)]
        diagnoselog: PathBuf,
        /// CAN bus profile (`hs-can` or `ms-can`).
        #[arg(long, default_value = "hs-can")]
        bus: String,
    },
}

/// Dispatches `veda obd` subcommands.
#[must_use]
pub fn run_obd(action: ObdAction) -> ExitCode {
    match action {
        ObdAction::Kingpro { action } => match action {
            KingProAction::Extract { diagnoselog } => run_extract(&diagnoselog),
            KingProAction::Probe { target } => run_probe(&target),
            KingProAction::Check {
                target,
                diagnoselog,
                bus,
            } => run_check(&target, &diagnoselog, &bus),
        },
        ObdAction::Scan {
            adapter,
            target,
            diagnoselog,
            bus,
        } => run_scan(adapter, &target, diagnoselog.as_deref(), &bus),
        ObdAction::BenchRate {
            adapter,
            target,
            diagnoselog,
            bus,
            frames,
        } => run_bench_rate(adapter, &target, diagnoselog.as_deref(), &bus, frames),
    }
}

struct ReplayBenchTransport;

impl ObdTransport for ReplayBenchTransport {
    fn request_payload(
        &mut self,
        _tx_id: u32,
        _rx_id: u32,
        payload: &[u8],
        _timeout: Duration,
    ) -> Result<Vec<u8>, ObdError> {
        let pid = payload.get(1).copied().unwrap_or(0x0C);
        Ok(vec![0x41, pid, 0x0B, 0xB8])
    }
}

fn run_bench_rate(
    adapter: LiveAdapter,
    target: &str,
    diagnoselog: Option<&Path>,
    bus_slug: &str,
    frames: usize,
) -> ExitCode {
    let Some(bus) = CanBus::from_slug(bus_slug) else {
        return emit_obd_error("unsupported --bus value; expected 'hs-can' or 'ms-can'");
    };
    let adapter_slug = LiveAdapterKind::from(adapter).as_str();
    let pid_timeout = Duration::from_millis(500);

    let report = match adapter {
        LiveAdapter::Replay => {
            let mut mock = ReplayBenchTransport;
            run_poll_rate_benchmark(&mut mock, adapter_slug, bus, frames, pid_timeout)
        }
        LiveAdapter::Elm327 => {
            let mut elm = match Elm327Transport::connect_and_init(
                target,
                bus,
                Duration::from_secs(5),
                Duration::from_secs(3),
            ) {
                Ok(e) => e,
                Err(err) => return emit_obd_error(&err.to_string()),
            };
            run_poll_rate_benchmark(&mut elm, adapter_slug, bus, frames, pid_timeout)
        }
        LiveAdapter::Kingpro => {
            let Some(log_path) = diagnoselog else {
                return emit_obd_error("--diagnoselog <path> is required for --adapter kingpro");
            };
            let file = match File::open(log_path) {
                Ok(f) => f,
                Err(err) => {
                    return emit_obd_error(&format!(
                        "failed to open {}: {err}",
                        log_path.display()
                    ));
                }
            };
            let extracted =
                match extract_unlock_blobs_from_reader(BufReader::new(file), DEFAULT_MAX_LOG_BYTES)
                {
                    Ok(ext) => ext,
                    Err(err) => return emit_obd_error(&err.to_string()),
                };
            let session = match KingProSession::connect_and_open_can(
                target,
                &extracted.blobs,
                bus,
                CanFilter::obd2_responses(),
                Duration::from_secs(5),
                Duration::from_secs(3),
            ) {
                Ok(s) => s,
                Err(err) => return emit_obd_error(&err.to_string()),
            };
            let mut isotp = IsoTpChannel::new(session);
            let res = run_poll_rate_benchmark(&mut isotp, adapter_slug, bus, frames, pid_timeout);
            let mut session = isotp.into_inner();
            let _ = session.close_can();
            res
        }
    };

    match report {
        Ok(rep) => {
            if let Ok(json) = serde_json::to_string_pretty(&rep) {
                println!("{json}");
            }
            ExitCode::SUCCESS
        }
        Err(err) => emit_obd_error(&err.to_string()),
    }
}

fn run_scan(
    adapter: LiveAdapter,
    target: &str,
    diagnoselog: Option<&Path>,
    bus_slug: &str,
) -> ExitCode {
    let Some(bus) = CanBus::from_slug(bus_slug) else {
        return emit_obd_error("unsupported --bus value; expected 'hs-can' or 'ms-can'");
    };
    let timeout = Duration::from_secs(2);

    match adapter {
        LiveAdapter::Elm327 => {
            let mut elm = match Elm327Transport::connect_and_init(
                target,
                bus,
                Duration::from_secs(5),
                Duration::from_secs(3),
            ) {
                Ok(e) => e,
                Err(err) => return emit_obd_error(&err.to_string()),
            };
            emit_scan_json(&mut elm, timeout)
        }
        LiveAdapter::Kingpro => {
            let Some(log_path) = diagnoselog else {
                return emit_obd_error("--diagnoselog <path> is required for --adapter kingpro");
            };
            let file = match File::open(log_path) {
                Ok(f) => f,
                Err(err) => {
                    return emit_obd_error(&format!(
                        "failed to open {}: {err}",
                        log_path.display()
                    ));
                }
            };
            let extracted =
                match extract_unlock_blobs_from_reader(BufReader::new(file), DEFAULT_MAX_LOG_BYTES)
                {
                    Ok(ext) => ext,
                    Err(err) => return emit_obd_error(&err.to_string()),
                };
            let session = match KingProSession::connect_and_open_can(
                target,
                &extracted.blobs,
                bus,
                CanFilter::obd2_responses(),
                Duration::from_secs(5),
                Duration::from_secs(3),
            ) {
                Ok(s) => s,
                Err(err) => return emit_obd_error(&err.to_string()),
            };
            let mut isotp = IsoTpChannel::new(session);
            let code = emit_scan_json(&mut isotp, timeout);
            let mut session = isotp.into_inner();
            let _ = session.close_can();
            code
        }
        LiveAdapter::Replay => {
            emit_obd_error("veda obd scan requires a live adapter ('elm327' or 'kingpro')")
        }
    }
}

/// ISO 14229-1 UDS `0x19 0x02` status mask requesting only real faults:
/// `testFailed (0x01) | testFailedThisOperationCycle (0x02) | pendingDTC (0x04) |
///  confirmedDTC (0x08) | warningIndicatorRequested (0x80)` — excluding `0x10`/`0x40`
/// (`testNotCompleted*`) non-fault monitor-not-run records.
const UDS_ACTIVE_FAULT_STATUS_MASK: u8 = 0x8F;

fn emit_scan_json<T: ObdTransport>(transport: &mut T, timeout: Duration) -> ExitCode {
    let mut any_ok = false;
    let mut last_err: Option<String> = None;

    let stored = match query_obd2_dtcs(
        transport,
        PCM_PHYSICAL_TX_ID,
        PCM_PHYSICAL_RX_ID,
        Obd2DtcMode::Stored,
        timeout,
    ) {
        Ok(v) => {
            any_ok = true;
            v
        }
        Err(e) => {
            last_err = Some(e.to_string());
            Vec::new()
        }
    };
    let pending = match query_obd2_dtcs(
        transport,
        PCM_PHYSICAL_TX_ID,
        PCM_PHYSICAL_RX_ID,
        Obd2DtcMode::Pending,
        timeout,
    ) {
        Ok(v) => {
            any_ok = true;
            v
        }
        Err(e) => {
            last_err = Some(e.to_string());
            Vec::new()
        }
    };
    let permanent = match query_obd2_dtcs(
        transport,
        PCM_PHYSICAL_TX_ID,
        PCM_PHYSICAL_RX_ID,
        Obd2DtcMode::Permanent,
        timeout,
    ) {
        Ok(v) => {
            any_ok = true;
            v
        }
        Err(e) => {
            last_err = Some(e.to_string());
            Vec::new()
        }
    };
    let uds = match query_uds_dtcs_by_status_mask(
        transport,
        PCM_PHYSICAL_TX_ID,
        PCM_PHYSICAL_RX_ID,
        UDS_ACTIVE_FAULT_STATUS_MASK,
        timeout,
    ) {
        Ok(v) => {
            any_ok = true;
            v
        }
        Err(e) => {
            last_err = Some(e.to_string());
            Vec::new()
        }
    };

    if !any_ok {
        return emit_obd_error(
            last_err
                .as_deref()
                .unwrap_or("ECU did not respond to any OBD-II or UDS DTC query"),
        );
    }

    let mut all_codes: Vec<String> = Vec::new();
    for code in stored.iter().chain(pending.iter()).chain(permanent.iter()) {
        all_codes.push(code.clone());
    }
    for rec in &uds {
        if rec.test_failed || rec.pending || rec.confirmed || rec.warning_indicator {
            all_codes.push(rec.code.clone());
        }
    }
    let code_refs: Vec<&str> = all_codes.iter().map(String::as_str).collect();
    let recommended_presets = recommend_presets_for_dtcs(&code_refs);

    if let Ok(json) = serde_json::to_string_pretty(&serde_json::json!({
        "stored_dtcs": stored,
        "pending_dtcs": pending,
        "permanent_dtcs": permanent,
        "uds_dtcs": uds,
        "recommended_presets": recommended_presets,
    })) {
        println!("{json}");
    }
    ExitCode::SUCCESS
}

fn emit_obd_error(msg: &str) -> ExitCode {
    if let Ok(json) = serde_json::to_string_pretty(&serde_json::json!({
        "code": "obd_error",
        "error": msg,
    })) {
        eprintln!("{json}");
    } else {
        eprintln!("obd_error: {msg}");
    }
    ExitCode::FAILURE
}

fn run_extract(path: &Path) -> ExitCode {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(err) => return emit_obd_error(&format!("failed to open {}: {err}", path.display())),
    };
    let extracted =
        match extract_unlock_blobs_from_reader(BufReader::new(file), DEFAULT_MAX_LOG_BYTES) {
            Ok(ext) => ext,
            Err(err) => return emit_obd_error(&err.to_string()),
        };
    if let Ok(json) = serde_json::to_string_pretty(&serde_json::json!({
        "valid": true,
        "auth_token_bytes": extracted.summary.auth_token_bytes,
        "sw_load_bytes": extracted.summary.sw_load_bytes,
        "pack_name": extracted.summary.pack_name,
    })) {
        println!("{json}");
    }
    ExitCode::SUCCESS
}

fn run_probe(target: &str) -> ExitCode {
    let stream = match open_kingpro_stream(target, Duration::from_secs(5)) {
        Ok(s) => s,
        Err(err) => return emit_obd_error(&err.to_string()),
    };
    let mut session = KingProSession::new(stream).with_timeout(Duration::from_secs(3));
    let identity = match session.query_identity() {
        Ok(id) => id,
        Err(err) => return emit_obd_error(&err.to_string()),
    };
    let fw = match session.query_firmware() {
        Ok(f) => f,
        Err(err) => return emit_obd_error(&err.to_string()),
    };
    if let Ok(json) = serde_json::to_string_pretty(&serde_json::json!({
        "masked_serial": identity.masked_serial(),
        "adapter_type": identity.adapter_type,
        "fw_boot": fw.boot,
        "fw_download": fw.download,
        "fw_c02": fw.c02,
        "fw_c03": fw.c03,
        "fw_compatible": fw.is_known_compatible(),
        "fw_warning": fw.compatibility_warning(),
    })) {
        println!("{json}");
    }
    ExitCode::SUCCESS
}

fn run_check(target: &str, diagnoselog: &Path, bus_slug: &str) -> ExitCode {
    let Some(bus) = CanBus::from_slug(bus_slug) else {
        return emit_obd_error("unsupported --bus value; expected 'hs-can' or 'ms-can'");
    };
    let file = match File::open(diagnoselog) {
        Ok(f) => f,
        Err(err) => {
            return emit_obd_error(&format!("failed to open {}: {err}", diagnoselog.display()));
        }
    };
    let extracted =
        match extract_unlock_blobs_from_reader(BufReader::new(file), DEFAULT_MAX_LOG_BYTES) {
            Ok(ext) => ext,
            Err(err) => return emit_obd_error(&err.to_string()),
        };
    let stream = match open_kingpro_stream(target, Duration::from_secs(5)) {
        Ok(s) => s,
        Err(err) => return emit_obd_error(&err.to_string()),
    };
    let mut session = KingProSession::new(stream).with_timeout(Duration::from_secs(3));
    if let Err(err) = session.unlock_layer1(&extracted.blobs) {
        return emit_obd_error(&err.to_string());
    }
    if let Err(err) = session.open_can(bus, CanFilter::obd2_responses()) {
        return emit_obd_error(&err.to_string());
    }
    let mut isotp = IsoTpChannel::new(session);
    let check_res = run_live_sanity_check(&mut isotp, bus, Duration::from_secs(2));
    let mut session = isotp.into_inner();
    let _ = session.close_can();

    match check_res {
        Ok(res) => {
            if let Ok(json) = serde_json::to_string_pretty(&res) {
                println!("{json}");
            }
            ExitCode::SUCCESS
        }
        Err(err) => emit_obd_error(&err.to_string()),
    }
}
