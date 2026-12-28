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
use veda_obd::{CanBus, CanFilter, CanTransport, IsoTpChannel, run_live_sanity_check};

/// Top-level `veda obd` subcommands.
#[derive(Debug, Subcommand)]
pub enum ObdAction {
    /// Direct `KingBolen` `KingPro` / Launch `EasyDiag` 4 VCI commands.
    Kingpro {
        #[command(subcommand)]
        action: KingProAction,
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
    }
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
