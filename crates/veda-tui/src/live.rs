#![forbid(unsafe_code)]

//! Live OBD-II, UDS, and Replay capture support for `veda-tui --live`.

use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::Duration;

use veda_core::data_pack::{DataPack, parse_data_pack_toml};
use veda_core::{Session, parse_csv};
use veda_obd::kingpro::{DEFAULT_MAX_LOG_BYTES, KingProSession, extract_unlock_blobs_from_reader};
use veda_obd::{
    CanBus, CanFilter, CanTransport, CrashSafeCsvRecorder, Elm327Transport, ElmChipKind,
    GuidedCapturePhase, IsoTpChannel, LiveAdapterKind, LivePreset, LiveSource, ObdPollingSource,
    PCM_PHYSICAL_RX_ID, PCM_PHYSICAL_TX_ID, ReplaySource, TransportProfile, build_capture_plan,
    evaluate_guided_phase, open_elm327_stream, query_supported_mode01_pids,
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
    /// Generic Mode 01 preset (`"baseline"`, `"fuel-trim"`, `"misfire"`, `"boost-fuel"`,
    /// `"evap"`, `"cooling"`, `"charging"`, `"basic"`, `"powertrain"`, or `"full"`).
    pub preset: String,
    /// Optional Tier-1 Data Pack `.toml` file supplying additional OEM `[[signal_defs]]`.
    pub data_pack: Option<PathBuf>,
    /// Polling rate in Hz (`0.2..=20.0`).
    pub hz: f64,
    /// Replay speed multiplier (`1.0` real-time, `0.0` instant).
    pub speed: f64,
    /// Enable guided 5-second KOEO parity start and preset drive cues on stderr.
    pub guided: bool,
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
    guided_preset: Option<LivePreset>,
) -> Result<Session, String> {
    let owned_temp = output_path.is_none();
    let csv_path = output_path.map_or_else(
        || std::env::temp_dir().join(format!("veda-tui-live-{}.csv", std::process::id())),
        Path::to_path_buf,
    );

    let mut recorder = CrashSafeCsvRecorder::create(&csv_path, source.channels().to_vec())
        .map_err(|e| e.to_string())?;
    let limit = max_frames.max(1);
    let mut last_cue_step: Option<usize> = None;
    while recorder.frames_written() < limit {
        match source.next_frame().map_err(|e| e.to_string())? {
            Some(frame) => {
                if let Some(preset) = guided_preset {
                    match evaluate_guided_phase(preset, &frame) {
                        GuidedCapturePhase::KoeoParity(r) => {
                            eprintln!(
                                "[KOEO {}ms left] engine_off={} map_baro_ok={:?}",
                                r.remaining_ms, r.engine_off, r.map_baro_ok
                            );
                        }
                        GuidedCapturePhase::DriveCue {
                            step_index,
                            total_steps,
                            cue,
                        } if last_cue_step != Some(step_index) => {
                            eprintln!("[Drive {}/{}] {cue}", step_index + 1, total_steps);
                            last_cue_step = Some(step_index);
                        }
                        GuidedCapturePhase::DriveCue { .. } => {}
                    }
                }
                recorder.write_frame(&frame).map_err(|e| e.to_string())?;
            }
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

fn load_tui_data_pack(path: Option<&Path>) -> Result<Option<DataPack>, String> {
    let Some(p) = path else {
        return Ok(None);
    };
    let raw = fs::read_to_string(p)
        .map_err(|e| format!("failed to read data pack {}: {e}", p.display()))?;
    parse_data_pack_toml(&raw).map(Some)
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

    let data_pack = load_tui_data_pack(cfg.data_pack.as_deref())?;
    let guided_preset = cfg.guided.then_some(preset);

    match adapter {
        LiveAdapterKind::Replay => {
            let mut source = ReplaySource::from_file(Path::new(&cfg.target), cfg.speed)
                .map_err(|e| e.to_string())?;
            let sess = capture_source_to_session(
                &mut source,
                cfg.max_frames,
                cfg.output.as_deref(),
                guided_preset,
            )?;
            Ok((format!("live:{} ({})", adapter.as_str(), cfg.target), sess))
        }
        LiveAdapterKind::Elm327 => {
            let stream = open_elm327_stream(&cfg.target, Duration::from_secs(5))
                .map_err(|e| e.to_string())?;
            let mut elm = Elm327Transport::new(stream).with_timeout(Duration::from_secs(3));
            let _ = elm.initialize().map_err(|e| e.to_string())?;
            let profile = if elm
                .adapter_info()
                .is_some_and(|i| i.chip == ElmChipKind::Stn)
            {
                TransportProfile::StnAscii
            } else {
                TransportProfile::Elm327Ascii
            };
            let pre = build_capture_plan(preset, profile, Some(bus), None, data_pack.as_ref());
            elm.switch_bus(pre.active_bus).map_err(|e| e.to_string())?;
            let supported = query_supported_mode01_pids(
                &mut elm,
                PCM_PHYSICAL_TX_ID,
                PCM_PHYSICAL_RX_ID,
                Duration::from_secs(2),
            )
            .ok();
            let plan = build_capture_plan(
                preset,
                profile,
                Some(bus),
                supported.as_ref(),
                data_pack.as_ref(),
            );
            let mut source = ObdPollingSource::new(elm, plan.mode01_pids, cfg.hz)
                .with_signal_defs(plan.oem_signals);
            let sess = capture_source_to_session(
                &mut source,
                cfg.max_frames,
                cfg.output.as_deref(),
                guided_preset,
            )?;
            Ok((format!("live:{} ({})", adapter.as_str(), cfg.target), sess))
        }
        LiveAdapterKind::Kingpro => {
            run_tui_kingpro_live(cfg, bus, preset, guided_preset, data_pack.as_ref())
        }
    }
}

fn run_tui_kingpro_live(
    cfg: &TuiLiveConfig,
    bus: CanBus,
    preset: LivePreset,
    guided_preset: Option<LivePreset>,
    data_pack: Option<&DataPack>,
) -> Result<(String, Session), String> {
    let Some(ref log_path) = cfg.diagnoselog else {
        return Err("--diagnoselog <path> is required when using --live kingpro".to_owned());
    };
    let file =
        File::open(log_path).map_err(|e| format!("failed to open {}: {e}", log_path.display()))?;
    let extracted = extract_unlock_blobs_from_reader(BufReader::new(file), DEFAULT_MAX_LOG_BYTES)
        .map_err(|e| e.to_string())?;
    let pre = build_capture_plan(
        preset,
        TransportProfile::KingProRawCan,
        Some(bus),
        None,
        data_pack,
    );
    let candidate_signals: Vec<_> = data_pack
        .map(|pack| {
            let domains = preset.domains();
            let bus_slug = pre.active_bus.as_slug();
            pack.signal_defs
                .iter()
                .filter(|s| s.effective_bus().eq_ignore_ascii_case(bus_slug))
                .filter(|s| {
                    s.domain
                        .as_deref()
                        .is_some_and(|d| domains.iter().any(|w| w.eq_ignore_ascii_case(d)))
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let session = KingProSession::connect_and_open_can(
        &cfg.target,
        &extracted.blobs,
        pre.active_bus,
        CanFilter::for_signal_defs(&candidate_signals),
        Duration::from_secs(5),
        Duration::from_secs(3),
    )
    .map_err(|e| e.to_string())?;
    let mut isotp = IsoTpChannel::new(session);
    let supported = query_supported_mode01_pids(
        &mut isotp,
        PCM_PHYSICAL_TX_ID,
        PCM_PHYSICAL_RX_ID,
        Duration::from_secs(2),
    )
    .ok();
    let plan = build_capture_plan(
        preset,
        TransportProfile::KingProRawCan,
        Some(bus),
        supported.as_ref(),
        data_pack,
    );
    let mut source =
        ObdPollingSource::new(isotp, plan.mode01_pids, cfg.hz).with_signal_defs(plan.oem_signals);
    let res = capture_source_to_session(
        &mut source,
        cfg.max_frames,
        cfg.output.as_deref(),
        guided_preset,
    );
    let mut kp = source.into_inner().into_inner();
    let _ = kp.close_can();
    Ok((
        format!(
            "live:{} ({})",
            LiveAdapterKind::Kingpro.as_str(),
            cfg.target
        ),
        res?,
    ))
}
