#![forbid(unsafe_code)]

//! Live OBD-II, UDS, and Replay capture support for `veda-tui --live`.

use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::Duration;

use veda_core::{Session, parse_csv};
use veda_obd::kingpro::{DEFAULT_MAX_LOG_BYTES, KingProSession, extract_unlock_blobs_from_reader};
use veda_obd::{
    CanBus, CanFilter, CanTransport, CrashSafeCsvRecorder, Elm327Transport, IsoTpChannel,
    LiveAdapterKind, LivePreset, LiveSource, ObdPollingSource, ReplaySource,
};

/// Configuration for `veda-tui --live`.
#[derive(Debug, Clone)]
pub struct TuiLiveConfig {
    /// Adapter slug: `"replay"`, `"elm327"`, or `"kingpro"`.
    pub adapter: String,
    /// Bluetooth MAC, TCP `host:port`, serial device path, or `.TC`/`.CSV` path for `replay`.
    pub target: String,
    /// Optional `DiagnoseLog` path for `kingpro`.
    pub diagnoselog: Option<PathBuf>,
    /// Target CAN bus slug (`"hs-can"` or `"ms-can"`).
    pub bus: String,
    /// Generic Mode 01 preset (`"basic"`, `"fuel-trim"`, `"powertrain"`, or `"full"`).
    pub preset: String,
    /// Polling rate in Hz (`0.2..=20.0`).
    pub hz: f64,
    /// Replay speed multiplier (`1.0` real-time, `0.0` instant).
    pub speed: f64,
    /// Maximum frames to capture before opening the interactive TUI workbench (default `60`).
    pub max_frames: usize,
    /// Optional path to keep the crash-safe CSV recording.
    pub output: Option<PathBuf>,
}

/// Captures frames from any [`LiveSource`] through [`CrashSafeCsvRecorder`] and parses the
/// resulting recording into a [`Session`] for immediate inspection in `veda-tui`.
///
/// # Errors
/// Returns a human-readable error string on I/O, transport, or parse failure.
pub fn capture_source_to_session<S: LiveSource>(
    source: &mut S,
    max_frames: usize,
    output_path: Option<&Path>,
) -> Result<Session, String> {
    let owned_temp = output_path.is_none();
    let csv_path = output_path.map_or_else(
        || std::env::temp_dir().join(format!("veda-tui-live-{}.csv", std::process::id())),
        Path::to_path_buf,
    );

    let mut recorder = CrashSafeCsvRecorder::create(&csv_path, source.channels().to_vec())
        .map_err(|e| e.to_string())?;
    let limit = max_frames.max(1);
    while recorder.frames_written() < limit {
        match source.next_frame().map_err(|e| e.to_string())? {
            Some(frame) => recorder.write_frame(&frame).map_err(|e| e.to_string())?,
            None => break,
        }
    }
    let _ = recorder.finish().map_err(|e| e.to_string())?;

    let bytes = fs::read(&csv_path)
        .map_err(|e| format!("failed to read live recording {}: {e}", csv_path.display()))?;
    if owned_temp {
        let _ = fs::remove_file(&csv_path);
    }
    parse_csv(bytes.as_slice()).map_err(|e| e.to_string())
}

/// Runs `veda-tui --live` for the selected adapter and returns `(display_name, Session)`.
///
/// # Errors
/// Returns a descriptive error string if adapter parameters are invalid or capture fails.
pub fn run_tui_live_capture(cfg: &TuiLiveConfig) -> Result<(String, Session), String> {
    let Some(adapter) = LiveAdapterKind::from_slug(&cfg.adapter) else {
        return Err(
            "unsupported --live adapter; expected 'replay', 'elm327', or 'kingpro'".to_owned(),
        );
    };
    let Some(bus) = CanBus::from_slug(&cfg.bus) else {
        return Err("unsupported --bus; expected 'hs-can' or 'ms-can'".to_owned());
    };
    let Some(preset) = LivePreset::from_slug(&cfg.preset) else {
        return Err(
            "unsupported --preset; expected 'basic', 'fuel-trim', 'powertrain', or 'full'"
                .to_owned(),
        );
    };

    match adapter {
        LiveAdapterKind::Replay => {
            let mut source = ReplaySource::from_file(Path::new(&cfg.target), cfg.speed)
                .map_err(|e| e.to_string())?;
            let sess =
                capture_source_to_session(&mut source, cfg.max_frames, cfg.output.as_deref())?;
            Ok((format!("live:{} ({})", adapter.as_str(), cfg.target), sess))
        }
        LiveAdapterKind::Elm327 => {
            let elm = Elm327Transport::connect_and_init(
                &cfg.target,
                bus,
                Duration::from_secs(5),
                Duration::from_secs(3),
            )
            .map_err(|e| e.to_string())?;
            let mut source = ObdPollingSource::new(elm, preset.pids().to_vec(), cfg.hz);
            let sess =
                capture_source_to_session(&mut source, cfg.max_frames, cfg.output.as_deref())?;
            Ok((format!("live:{} ({})", adapter.as_str(), cfg.target), sess))
        }
        LiveAdapterKind::Kingpro => {
            let Some(ref log_path) = cfg.diagnoselog else {
                return Err("--diagnoselog <path> is required when using --live kingpro".to_owned());
            };
            let file = File::open(log_path)
                .map_err(|e| format!("failed to open {}: {e}", log_path.display()))?;
            let extracted =
                extract_unlock_blobs_from_reader(BufReader::new(file), DEFAULT_MAX_LOG_BYTES)
                    .map_err(|e| e.to_string())?;
            let session = KingProSession::connect_and_open_can(
                &cfg.target,
                &extracted.blobs,
                bus,
                CanFilter::obd2_responses(),
                Duration::from_secs(5),
                Duration::from_secs(3),
            )
            .map_err(|e| e.to_string())?;
            let isotp = IsoTpChannel::new(session);
            let mut source = ObdPollingSource::new(isotp, preset.pids().to_vec(), cfg.hz);
            let res = capture_source_to_session(&mut source, cfg.max_frames, cfg.output.as_deref());
            let mut kp = source.into_inner().into_inner();
            let _ = kp.close_can();
            Ok((format!("live:{} ({})", adapter.as_str(), cfg.target), res?))
        }
    }
}
