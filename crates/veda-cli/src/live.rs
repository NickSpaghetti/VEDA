//! Crash-safe live OBD-II telemetry streaming and recording (`veda live`).

use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::ValueEnum;
use veda_core::{parse_csv, parse_tc};
use veda_obd::kingpro::{
    DEFAULT_MAX_LOG_BYTES, KingProSession, extract_unlock_blobs_from_reader, open_kingpro_stream,
};
use veda_obd::{
    CanBus, CanFilter, CanTransport, CrashSafeCsvRecorder, Elm327Transport, IsoTpChannel,
    LivePreset, LiveSource, ObdPollingSource, ReplaySource, open_elm327_stream,
};

/// Adapter backend selected by `veda live --adapter`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum LiveAdapter {
    /// Direct `KingBolen` `KingPro` / Launch `EasyDiag` 4 VCI raw-CAN adapter.
    Kingpro,
    /// Universal ELM327 / `STN21xx` / STN2255 adapter over Bluetooth, USB serial, or Wi-Fi TCP.
    Elm327,
    /// Deterministic replay of a local `.TC` or `.CSV` recording through the live pipeline.
    Replay,
}

/// Configuration options for `veda live`.
#[derive(Debug, Clone)]
pub struct LiveOptions {
    /// Selected adapter backend (`kingpro`, `elm327`, or `replay`).
    pub adapter: LiveAdapter,
    /// Bluetooth MAC, TCP `host:port`, serial device path, or `.TC`/`.CSV` path for `replay`.
    pub target: String,
    /// Path to a local `DiagnoseLog` file (required when `--adapter kingpro`).
    pub diagnoselog: Option<PathBuf>,
    /// Target CAN bus profile (`hs-can` or `ms-can`).
    pub bus: String,
    /// Generic Mode 01 polling preset (`basic`, `fuel-trim`, `powertrain`, `full`).
    pub preset: String,
    /// Target polling frequency in Hz (`0.2..=20.0`).
    pub hz: f64,
    /// Optional frame limit (omit to record until interrupted or EOF).
    pub max_frames: Option<usize>,
    /// Replay speed multiplier for `--adapter replay` (`1.0` real-time, `0.0` instant).
    pub speed: f64,
    /// Output path for the crash-safe incremental CSV recording.
    pub output: PathBuf,
}

/// Runs `veda live` and emits a structured JSON summary to stdout on completion.
#[must_use]
pub fn run_live(opts: &LiveOptions) -> ExitCode {
    match execute_live(opts) {
        Ok(frames) => {
            if let Ok(json) = serde_json::to_string_pretty(&serde_json::json!({
                "status": "ok",
                "adapter": format!("{:?}", opts.adapter).to_ascii_lowercase(),
                "output": opts.output.display().to_string(),
                "frames_written": frames,
            })) {
                println!("{json}");
            }
            ExitCode::SUCCESS
        }
        Err(msg) => {
            if let Ok(json) = serde_json::to_string_pretty(&serde_json::json!({
                "code": "live_error",
                "error": msg,
            })) {
                eprintln!("{json}");
            } else {
                eprintln!("live_error: {msg}");
            }
            ExitCode::FAILURE
        }
    }
}

fn execute_live(opts: &LiveOptions) -> Result<usize, String> {
    let Some(preset) = LivePreset::from_slug(&opts.preset) else {
        return Err(
            "unsupported --preset; expected 'basic', 'fuel-trim', 'powertrain', or 'full'"
                .to_owned(),
        );
    };
    let Some(bus) = CanBus::from_slug(&opts.bus) else {
        return Err("unsupported --bus; expected 'hs-can' or 'ms-can'".to_owned());
    };

    match opts.adapter {
        LiveAdapter::Replay => {
            let session = load_session_for_replay(Path::new(&opts.target))?;
            let mut source = ReplaySource::from_session(&session, opts.speed);
            record_from_source(&mut source, &opts.output, opts.max_frames)
        }
        LiveAdapter::Elm327 => {
            let stream = open_elm327_stream(&opts.target, Duration::from_secs(5))
                .map_err(|e| e.to_string())?;
            let mut elm = Elm327Transport::new(stream).with_timeout(Duration::from_secs(3));
            let _ = elm.initialize().map_err(|e| e.to_string())?;
            elm.switch_bus(bus).map_err(|e| e.to_string())?;
            let mut source = ObdPollingSource::new(elm, preset.pids().to_vec(), opts.hz);
            record_from_source(&mut source, &opts.output, opts.max_frames)
        }
        LiveAdapter::Kingpro => {
            let Some(ref log_path) = opts.diagnoselog else {
                return Err(
                    "--diagnoselog <path> is required when using --adapter kingpro".to_owned(),
                );
            };
            let file = File::open(log_path)
                .map_err(|e| format!("failed to open {}: {e}", log_path.display()))?;
            let extracted =
                extract_unlock_blobs_from_reader(BufReader::new(file), DEFAULT_MAX_LOG_BYTES)
                    .map_err(|e| e.to_string())?;
            let stream = open_kingpro_stream(&opts.target, Duration::from_secs(5))
                .map_err(|e| e.to_string())?;
            let mut session = KingProSession::new(stream).with_timeout(Duration::from_secs(3));
            session
                .unlock_layer1(&extracted.blobs)
                .map_err(|e| e.to_string())?;
            session
                .open_can(bus, CanFilter::obd2_responses())
                .map_err(|e| e.to_string())?;
            let isotp = IsoTpChannel::new(session);
            let mut source = ObdPollingSource::new(isotp, preset.pids().to_vec(), opts.hz);
            let res = record_from_source(&mut source, &opts.output, opts.max_frames);
            let mut session = source.into_inner().into_inner();
            let _ = session.close_can();
            res
        }
    }
}

fn record_from_source<S: LiveSource>(
    source: &mut S,
    output_path: &Path,
    max_frames: Option<usize>,
) -> Result<usize, String> {
    let mut recorder = CrashSafeCsvRecorder::create(output_path, source.channels().to_vec())
        .map_err(|e| e.to_string())?;

    while max_frames.is_none_or(|limit| recorder.frames_written() < limit) {
        match source.next_frame().map_err(|e| e.to_string())? {
            Some(frame) => recorder.write_frame(&frame).map_err(|e| e.to_string())?,
            None => break,
        }
    }

    recorder.finish().map_err(|e| e.to_string())
}

fn load_session_for_replay(path: &Path) -> Result<veda_core::Session, String> {
    let bytes = fs::read(path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    let is_tc = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("tc"));
    if is_tc {
        parse_tc(&bytes).map_err(|e| e.to_string())
    } else {
        parse_csv(bytes.as_slice()).map_err(|e| e.to_string())
    }
}
