//! Crash-safe live OBD-II telemetry streaming and recording (`veda live`).

use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::ValueEnum;
use veda_core::data_pack::{DataPack, parse_data_pack_toml};
use veda_obd::kingpro::{DEFAULT_MAX_LOG_BYTES, KingProSession, extract_unlock_blobs_from_reader};
use veda_obd::{
    CanBus, CanFilter, CanTransport, CrashSafeCsvRecorder, Elm327Transport, ElmChipKind,
    GuidedCapturePhase, IsoTpChannel, LiveAdapterKind, LivePreset, LiveSource, ObdPollingSource,
    PCM_PHYSICAL_RX_ID, PCM_PHYSICAL_TX_ID, ReplaySource, TransportProfile, build_capture_plan,
    evaluate_guided_phase, open_elm327_stream, query_supported_mode01_pids,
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

impl From<LiveAdapter> for LiveAdapterKind {
    fn from(value: LiveAdapter) -> Self {
        match value {
            LiveAdapter::Kingpro => Self::Kingpro,
            LiveAdapter::Elm327 => Self::Elm327,
            LiveAdapter::Replay => Self::Replay,
        }
    }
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
    /// Optional Tier-1 Data Pack `.toml` file supplying additional OEM `[[signal_defs]]`.
    pub data_pack: Option<PathBuf>,
    /// Optional diagnostic domain filter for `[[signal_defs]]` (e.g. `boost`, `misfire`, `fuel_trim`).
    pub domain: Option<String>,
    /// Target polling frequency in Hz (`0.2..=20.0`).
    pub hz: f64,
    /// Optional frame limit (omit to record until interrupted or EOF).
    pub max_frames: Option<usize>,
    /// Replay speed multiplier for `--adapter replay` (`1.0` real-time, `0.0` instant).
    pub speed: f64,
    /// Enable guided 5-second KOEO parity start and preset drive cues on stderr.
    pub guided: bool,
    /// Output path for the crash-safe incremental CSV recording.
    pub output: PathBuf,
}

struct LiveRunSummary {
    frames_written: usize,
    active_bus: String,
    skipped_mode01_pids: Vec<String>,
    notes: Vec<String>,
}

/// Runs `veda live` and emits a structured JSON summary to stdout on completion.
#[must_use]
pub fn run_live(opts: &LiveOptions) -> ExitCode {
    match execute_live(opts) {
        Ok(summary) => {
            if let Ok(json) = serde_json::to_string_pretty(&serde_json::json!({
                "status": "ok",
                "adapter": LiveAdapterKind::from(opts.adapter).as_str(),
                "active_bus": summary.active_bus,
                "output": opts.output.display().to_string(),
                "frames_written": summary.frames_written,
                "skipped_mode01_pids": summary.skipped_mode01_pids,
                "notes": summary.notes,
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

fn execute_live(opts: &LiveOptions) -> Result<LiveRunSummary, String> {
    let Some(preset) = LivePreset::from_slug(&opts.preset) else {
        return Err(
            "unsupported --preset; expected 'baseline', 'fuel-trim', 'misfire', 'boost-fuel', 'evap', 'cooling', 'charging', 'basic', 'powertrain', or 'full'"
                .to_owned(),
        );
    };
    let Some(bus) = CanBus::from_slug(&opts.bus) else {
        return Err("unsupported --bus; expected 'hs-can' or 'ms-can'".to_owned());
    };
    let data_pack = load_data_pack(opts.data_pack.as_deref())?;

    match opts.adapter {
        LiveAdapter::Replay => {
            let mut source = ReplaySource::from_file(Path::new(&opts.target), opts.speed)
                .map_err(|e| e.to_string())?;
            let frames = record_from_source(
                &mut source,
                &opts.output,
                opts.max_frames,
                opts.guided.then_some(preset),
            )?;
            Ok(LiveRunSummary {
                frames_written: frames,
                active_bus: bus.as_slug().to_owned(),
                skipped_mode01_pids: Vec::new(),
                notes: Vec::new(),
            })
        }
        LiveAdapter::Elm327 => {
            // Initialize before bus switching so plain ELM327 adapters gracefully fall back
            // from MS-CAN to HS-CAN Mode 01 via build_capture_plan instead of aborting.
            let stream = open_elm327_stream(&opts.target, Duration::from_secs(5))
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
            let pre_plan = build_capture_plan(preset, profile, Some(bus), None, data_pack.as_ref());
            elm.switch_bus(pre_plan.active_bus)
                .map_err(|e| e.to_string())?;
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
            let signals = filter_by_optional_domain(plan.oem_signals, opts.domain.as_deref());
            let mut source =
                ObdPollingSource::new(elm, plan.mode01_pids, opts.hz).with_signal_defs(signals);
            let frames = record_from_source(
                &mut source,
                &opts.output,
                opts.max_frames,
                opts.guided.then_some(preset),
            )?;
            Ok(LiveRunSummary {
                frames_written: frames,
                active_bus: plan.active_bus.as_slug().to_owned(),
                skipped_mode01_pids: plan.skipped_mode01_pids,
                notes: plan.notes,
            })
        }
        LiveAdapter::Kingpro => execute_kingpro_live(opts, preset, bus, data_pack.as_ref()),
    }
}

fn execute_kingpro_live(
    opts: &LiveOptions,
    preset: LivePreset,
    bus: CanBus,
    data_pack: Option<&DataPack>,
) -> Result<LiveRunSummary, String> {
    let Some(ref log_path) = opts.diagnoselog else {
        return Err("--diagnoselog <path> is required when using --adapter kingpro".to_owned());
    };
    let file =
        File::open(log_path).map_err(|e| format!("failed to open {}: {e}", log_path.display()))?;
    let extracted = extract_unlock_blobs_from_reader(BufReader::new(file), DEFAULT_MAX_LOG_BYTES)
        .map_err(|e| e.to_string())?;
    let pre_plan = build_capture_plan(
        preset,
        TransportProfile::KingProRawCan,
        Some(bus),
        None,
        data_pack,
    );
    // Cover all candidate domain+bus OEM signals before budget truncation so signals added after
    // supported-PID filtering frees channel slots are never dropped by the hardware CAN filter.
    let candidate_signals: Vec<veda_core::data_pack::SignalDefPackEntry> = data_pack
        .map(|pack| {
            let domains = preset.domains();
            let active_bus_slug = pre_plan.active_bus.as_slug();
            let matched: Vec<_> = pack
                .signal_defs
                .iter()
                .filter(|sig| sig.effective_bus().eq_ignore_ascii_case(active_bus_slug))
                .filter(|sig| {
                    sig.domain
                        .as_deref()
                        .is_some_and(|d| domains.iter().any(|want| want.eq_ignore_ascii_case(d)))
                })
                .cloned()
                .collect();
            filter_by_optional_domain(matched, opts.domain.as_deref())
        })
        .unwrap_or_default();
    let can_filter = CanFilter::for_signal_defs(&candidate_signals);
    let session = KingProSession::connect_and_open_can(
        &opts.target,
        &extracted.blobs,
        pre_plan.active_bus,
        can_filter,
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
    let signals = filter_by_optional_domain(plan.oem_signals, opts.domain.as_deref());
    let mut source =
        ObdPollingSource::new(isotp, plan.mode01_pids, opts.hz).with_signal_defs(signals);
    let res = record_from_source(
        &mut source,
        &opts.output,
        opts.max_frames,
        opts.guided.then_some(preset),
    );
    let mut session = source.into_inner().into_inner();
    let _ = session.close_can();
    Ok(LiveRunSummary {
        frames_written: res?,
        active_bus: plan.active_bus.as_slug().to_owned(),
        skipped_mode01_pids: plan.skipped_mode01_pids,
        notes: plan.notes,
    })
}

fn load_data_pack(pack_path: Option<&Path>) -> Result<Option<DataPack>, String> {
    let Some(path) = pack_path else {
        return Ok(None);
    };
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("failed to read data pack {}: {e}", path.display()))?;
    parse_data_pack_toml(&raw).map(Some)
}

fn filter_by_optional_domain(
    signals: Vec<veda_core::data_pack::SignalDefPackEntry>,
    domain_filter: Option<&str>,
) -> Vec<veda_core::data_pack::SignalDefPackEntry> {
    let Some(want) = domain_filter.map(|d| d.trim().to_ascii_lowercase()) else {
        return signals;
    };
    signals
        .into_iter()
        .filter(|sig| {
            sig.domain
                .as_deref()
                .is_some_and(|have| have.eq_ignore_ascii_case(&want))
        })
        .collect()
}

fn record_from_source<S: LiveSource>(
    source: &mut S,
    output_path: &Path,
    max_frames: Option<usize>,
    guided_preset: Option<LivePreset>,
) -> Result<usize, String> {
    let mut recorder = CrashSafeCsvRecorder::create(output_path, source.channels().to_vec())
        .map_err(|e| e.to_string())?;
    let mut last_cue_step: Option<usize> = None;

    while max_frames.is_none_or(|limit| recorder.frames_written() < limit) {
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

    recorder.finish().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use veda_core::data_pack::SignalDefPackEntry;
    use veda_obd::CanFilter;

    fn dummy_sig(rx_id: u32) -> SignalDefPackEntry {
        SignalDefPackEntry {
            id: "s".to_owned(),
            name: "S".to_owned(),
            unit: String::new(),
            tx_id: rx_id.saturating_sub(8),
            rx_id,
            service: 0x22,
            pid: 0x0001,
            bit_offset: 0,
            bit_length: 8,
            signed: false,
            little_endian: false,
            scale: 1.0,
            offset: 0.0,
            min: None,
            max: None,
            bus: None,
            domain: None,
            canonical_role: None,
        }
    }

    #[test]
    fn can_filter_stays_tight_for_standard_obd_and_widens_for_oem_ecus() {
        assert_eq!(CanFilter::for_signal_defs(&[]), CanFilter::obd2_responses());
        assert_eq!(
            CanFilter::for_signal_defs(&[dummy_sig(0x7E8), dummy_sig(0x7E9)]),
            CanFilter::obd2_responses()
        );

        let multi = CanFilter::for_signal_defs(&[dummy_sig(0x72E), dummy_sig(0x768)]);
        for rx_id in [0x7E8_u32, 0x72E, 0x768] {
            assert_eq!(rx_id & multi.mask, multi.id);
        }
    }
}
