//! Crash-safe live OBD-II telemetry streaming and recording (`veda live`).

use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::ValueEnum;
use veda_core::data_pack::{SignalDefPackEntry, parse_data_pack_toml};
use veda_core::{parse_csv, parse_tc};
use veda_obd::kingpro::{
    DEFAULT_MAX_LOG_BYTES, KingProSession, extract_unlock_blobs_from_reader, open_kingpro_stream,
};
use veda_obd::{
    CanBus, CanFilter, CanTransport, CrashSafeCsvRecorder, Elm327Transport, IsoTpChannel,
    LivePreset, LiveSource, ObdPollingSource, PCM_PHYSICAL_RX_ID, ReplaySource, open_elm327_stream,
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
    let bus_slug = opts.bus.trim().to_ascii_lowercase();
    let signal_defs =
        load_pack_signals(opts.data_pack.as_deref(), &bus_slug, opts.domain.as_deref())?;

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
            let mut source = ObdPollingSource::new(elm, preset.pids().to_vec(), opts.hz)
                .with_signal_defs(signal_defs);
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
            let can_filter = can_filter_for_signals(&signal_defs);
            session
                .open_can(bus, can_filter)
                .map_err(|e| e.to_string())?;
            let isotp = IsoTpChannel::new(session);
            let mut source = ObdPollingSource::new(isotp, preset.pids().to_vec(), opts.hz)
                .with_signal_defs(signal_defs);
            let res = record_from_source(&mut source, &opts.output, opts.max_frames);
            let mut session = source.into_inner().into_inner();
            let _ = session.close_can();
            res
        }
    }
}

fn can_filter_for_signals(signal_defs: &[SignalDefPackEntry]) -> CanFilter {
    let all_standard_obd = signal_defs
        .iter()
        .all(|sig| (0x7E8..=0x7EF).contains(&sig.rx_id));
    if all_standard_obd {
        return CanFilter::obd2_responses();
    }

    // Compute the tightest bitwise covering mask across PCM 0x7E8 and all active signal rx_ids.
    let mut diff: u32 = 0;
    let mut max_id: u32 = PCM_PHYSICAL_RX_ID;
    for sig in signal_defs {
        diff |= sig.rx_id ^ PCM_PHYSICAL_RX_ID;
        max_id = max_id.max(sig.rx_id);
    }
    let full_mask: u32 = if max_id <= 0x7FF { 0x7FF } else { 0x1FFF_FFFF };
    let mask = full_mask & !diff;
    CanFilter {
        id: PCM_PHYSICAL_RX_ID & mask,
        mask,
    }
}

fn load_pack_signals(
    pack_path: Option<&Path>,
    active_bus: &str,
    domain_filter: Option<&str>,
) -> Result<Vec<SignalDefPackEntry>, String> {
    let Some(path) = pack_path else {
        return Ok(Vec::new());
    };
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("failed to read data pack {}: {e}", path.display()))?;
    let pack = parse_data_pack_toml(&raw)?;
    let norm_domain = domain_filter.map(|d| d.trim().to_ascii_lowercase());
    let filtered = pack
        .signal_defs
        .into_iter()
        .filter(|sig| sig.effective_bus().eq_ignore_ascii_case(active_bus))
        .filter(|sig| {
            norm_domain.as_ref().is_none_or(|want| {
                sig.domain
                    .as_deref()
                    .is_some_and(|have| have.eq_ignore_ascii_case(want))
            })
        })
        .collect();
    Ok(filtered)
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

#[cfg(test)]
mod tests {
    use veda_core::data_pack::SignalDefPackEntry;
    use veda_obd::CanFilter;

    use super::can_filter_for_signals;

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
        assert_eq!(can_filter_for_signals(&[]), CanFilter::obd2_responses());
        assert_eq!(
            can_filter_for_signals(&[dummy_sig(0x7E8), dummy_sig(0x7E9)]),
            CanFilter::obd2_responses()
        );

        let multi = can_filter_for_signals(&[dummy_sig(0x72E), dummy_sig(0x768)]);
        for rx_id in [0x7E8_u32, 0x72E, 0x768] {
            assert_eq!(rx_id & multi.mask, multi.id);
        }
    }
}
