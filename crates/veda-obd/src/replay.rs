//! Live telemetry frame abstraction, [`ReplaySource`] for `.TC`/`.CSV` sessions, and
//! [`ObdPollingSource`] for live [`ObdTransport`] adapters.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use veda_core::data_pack::SignalDefPackEntry;
use veda_core::{Session, parse_csv, parse_tc};

use crate::error::ObdError;
use crate::obd::{Mode01Pid, PCM_PHYSICAL_RX_ID, PCM_PHYSICAL_TX_ID, query_mode01_pid};
use crate::transport::ObdTransport;

/// Supported live capture adapter backends shared across CLI, TUI, and Web.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LiveAdapterKind {
    /// Deterministic replay of an existing `.TC`, `.CSV`, or stored session.
    Replay,
    /// Universal ELM327 / `STN21xx` / STN2255 adapter over TCP, Bluetooth, or serial.
    Elm327,
    /// Direct `KingBolen` `KingPro` / Launch `EasyDiag` 4 raw-CAN VCI adapter.
    Kingpro,
}

impl LiveAdapterKind {
    /// Parses a case-insensitive adapter slug (`replay`, `elm327`, `kingpro`).
    #[must_use]
    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug.trim().to_ascii_lowercase().as_str() {
            "replay" => Some(Self::Replay),
            "elm327" => Some(Self::Elm327),
            "kingpro" => Some(Self::Kingpro),
            _ => None,
        }
    }

    /// Canonical lowercase slug for CLI flags, status payloads, and filenames.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Replay => "replay",
            Self::Elm327 => "elm327",
            Self::Kingpro => "kingpro",
        }
    }
}

/// Generic, vehicle-agnostic Mode 01 polling presets for `veda live`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LivePreset {
    /// Core vitals (legacy alias for `Baseline`): RPM, Speed, Coolant, MAP, Throttle, Voltage.
    Basic,
    /// Baseline / General Health: RPM, Load, Coolant, IAT, STFT/LTFT B1, MAP, MAF, Speed, Voltage.
    Baseline,
    /// Fuel Trim / Lean-Rich: STFT/LTFT B1/B2, MAP, MAF, Baro, RPM, Load, Fuel Status, EVAP Purge.
    FuelTrim,
    /// Misfire / Rough Idle: RPM, Load, Timing Advance, STFT/LTFT B1, MAP, MAF, Coolant, Fuel Status.
    Misfire,
    /// Boost & Fuel Pressure: RPM, MAP, Baro, Throttle, Fuel Rail Pressure, STFT/LTFT B1, IAT, Load.
    BoostFuel,
    /// EVAP / Purge: EVAP Purge %, Vapor Pressure, Fuel Level, STFT/LTFT B1, Coolant, RPM.
    Evap,
    /// Cooling / Overheating: Coolant Temp, IAT, Ambient Temp, RPM, Load, Speed, Voltage.
    Cooling,
    /// Charging / Electrical: Control Module Voltage, RPM, Load, Coolant Temp.
    Charging,
    /// Powertrain overview: RPM, Speed, Load, Coolant, MAP, IAT, Timing, Throttle, Fuel Rail, Voltage.
    Powertrain,
    /// All standard Mode 01 PIDs supported by `veda-obd`.
    Full,
}

impl LivePreset {
    /// Returns the 7 curated plain-English symptom/goal presets for guided live capture.
    #[must_use]
    pub const fn guided_presets() -> &'static [Self] {
        &[
            Self::Baseline,
            Self::FuelTrim,
            Self::Misfire,
            Self::BoostFuel,
            Self::Evap,
            Self::Cooling,
            Self::Charging,
        ]
    }

    /// Parses a preset slug (`baseline`, `fuel-trim`, `misfire`, `boost-fuel`, `evap`, `cooling`,
    /// `charging`, or legacy aliases `basic`, `powertrain`, `full`).
    #[must_use]
    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug.trim().to_ascii_lowercase().as_str() {
            "basic" => Some(Self::Basic),
            "baseline" | "general" | "health" => Some(Self::Baseline),
            "fuel-trim" | "fuel_trim" | "fueltrim" => Some(Self::FuelTrim),
            "misfire" | "rough-idle" | "rough_idle" => Some(Self::Misfire),
            "boost-fuel" | "boost_fuel" | "boost" => Some(Self::BoostFuel),
            "evap" | "purge" => Some(Self::Evap),
            "cooling" | "overheat" | "overheating" => Some(Self::Cooling),
            "charging" | "electrical" | "battery" => Some(Self::Charging),
            "powertrain" => Some(Self::Powertrain),
            "full" => Some(Self::Full),
            _ => None,
        }
    }

    /// Canonical lowercase slug for CLI flags and JSON APIs.
    #[must_use]
    pub const fn as_slug(self) -> &'static str {
        match self {
            Self::Basic => "basic",
            Self::Baseline => "baseline",
            Self::FuelTrim => "fuel-trim",
            Self::Misfire => "misfire",
            Self::BoostFuel => "boost-fuel",
            Self::Evap => "evap",
            Self::Cooling => "cooling",
            Self::Charging => "charging",
            Self::Powertrain => "powertrain",
            Self::Full => "full",
        }
    }

    /// Plain-English display name shown in CLI, TUI, and Web preset pickers.
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Basic => "Basic Vitals",
            Self::Baseline => "Baseline / General Health",
            Self::FuelTrim => "Fuel Trim / Lean-Rich",
            Self::Misfire => "Misfire / Rough Idle",
            Self::BoostFuel => "Boost & Fuel Pressure",
            Self::Evap => "EVAP / Purge",
            Self::Cooling => "Cooling / Overheating",
            Self::Charging => "Charging / Electrical",
            Self::Powertrain => "Powertrain Overview",
            Self::Full => "Full Generic Mode 01",
        }
    }

    /// Diagnostic domain tags used to match OEM `[[signal_defs]]` from Tier-1 Data Packs.
    #[must_use]
    pub const fn domains(self) -> &'static [&'static str] {
        match self {
            Self::Basic | Self::Baseline => &["engine", "fuel_trim"],
            Self::FuelTrim => &["fuel_trim", "fuel", "evap"],
            Self::Misfire => &["misfire", "cam_timing", "fuel_trim"],
            Self::BoostFuel => &["boost", "fuel", "cam_timing"],
            Self::Evap => &["evap", "fuel_trim"],
            Self::Cooling => &["cooling"],
            Self::Charging => &["battery"],
            Self::Powertrain => &["engine", "boost", "transmission", "cam_timing"],
            Self::Full => &[
                "engine",
                "fuel_trim",
                "misfire",
                "boost",
                "cam_timing",
                "fuel",
                "evap",
                "cooling",
                "battery",
                "transmission",
            ],
        }
    }

    /// Preset-specific plain-English driving cues displayed after the 5-second KOEO parity window.
    #[must_use]
    pub const fn drive_cues(self) -> &'static [&'static str] {
        match self {
            Self::Basic | Self::Baseline | Self::Powertrain | Self::Full => &[
                "Start engine and hold warm idle for 20 seconds.",
                "Drive steady light cruise (40-70 km/h) for 30 seconds.",
                "Perform one smooth moderate acceleration pull, then coast back to idle.",
            ],
            Self::FuelTrim => &[
                "Start engine and hold warm closed-loop idle for 30 seconds.",
                "Hold steady 2,000-2,500 RPM light cruise for 30 seconds to separate vacuum leaks from fuel delivery.",
                "Return to idle for 15 seconds to confirm trim stabilization.",
            ],
            Self::Misfire => &[
                "Start engine and hold idle for 30 seconds while watching timing and trims.",
                "Apply light load in a higher gear (1,500-2,500 RPM) where ignition misfires appear first.",
                "Return to idle and note any rough-running window.",
            ],
            Self::BoostFuel => &[
                "Confirm KOEO MAP matches Barometric Pressure within 5 kPa.",
                "Warm up to operating temp, then perform one smooth moderate-to-brisk pull in 2nd or 3rd gear.",
                "Lift throttle cleanly and coast down to verify decel fuel rail and bypass response.",
            ],
            Self::Evap => &[
                "Hold warm idle for 30 seconds until closed-loop fuel control is active.",
                "Drive steady light cruise for 60 seconds so the ECU commands EVAP purge open.",
                "Watch STFT shift when commanded EVAP purge rises above 10%.",
            ],
            Self::Cooling => &[
                "Hold idle while watching Coolant Temp climb steadily toward thermostat opening.",
                "Drive steady cruise to verify airflow drops Coolant Temp cleanly.",
                "Return to idle for 30 seconds to confirm cooling fan engagement.",
            ],
            Self::Charging => &[
                "Record 5 seconds KOEO battery resting voltage.",
                "Start engine and hold idle for 20 seconds to verify alternator charge recovery.",
                "Turn on headlights and HVAC blower for 20 seconds to test loaded voltage stability.",
            ],
        }
    }

    /// Returns the ordered list of generic Mode 01 PIDs for this preset.
    #[must_use]
    #[allow(clippy::too_many_lines)]
    pub const fn pids(self) -> &'static [Mode01Pid] {
        match self {
            Self::Basic => &[
                Mode01Pid::EngineRpm,
                Mode01Pid::VehicleSpeedKmh,
                Mode01Pid::CoolantTempC,
                Mode01Pid::IntakeMapKpa,
                Mode01Pid::ThrottlePositionPct,
                Mode01Pid::ControlModuleVoltageV,
            ],
            Self::Baseline => &[
                // Core analyzer channels (KOEO parity, CL fuel balance, cooling, charging, lambda)
                Mode01Pid::EngineRpm,
                Mode01Pid::FuelSystemStatus,
                Mode01Pid::StftBank1Pct,
                Mode01Pid::LtftBank1Pct,
                Mode01Pid::IntakeMapKpa,
                Mode01Pid::BarometricPressureKpa,
                Mode01Pid::CoolantTempC,
                Mode01Pid::IntakeAirTempC,
                Mode01Pid::AmbientAirTempC,
                Mode01Pid::ControlModuleVoltageV,
                Mode01Pid::WidebandO2B1S1LambdaCurrent,
                Mode01Pid::WidebandO2B1S1LambdaVoltage,
                Mode01Pid::O2SensorB1S1VoltageV,
                // Secondary / optional context channels
                Mode01Pid::MonitorStatusDtcCount,
                Mode01Pid::CalculatedLoadPct,
                Mode01Pid::MafGramsPerSec,
                Mode01Pid::VehicleSpeedKmh,
            ],
            Self::FuelTrim => &[
                // Core analyzer channels (CL trim bins, lambda control, EVAP split, KOEO MAP)
                Mode01Pid::EngineRpm,
                Mode01Pid::FuelSystemStatus,
                Mode01Pid::StftBank1Pct,
                Mode01Pid::LtftBank1Pct,
                Mode01Pid::IntakeMapKpa,
                Mode01Pid::BarometricPressureKpa,
                Mode01Pid::EvapPurgePct,
                Mode01Pid::WidebandO2B1S1LambdaCurrent,
                Mode01Pid::WidebandO2B1S1LambdaVoltage,
                Mode01Pid::O2SensorB1S1VoltageV,
                Mode01Pid::CommandedLambda,
                // Secondary / dual-bank channels (auto-dropped on 4-cyl by SupportedPidSet)
                Mode01Pid::StftBank2Pct,
                Mode01Pid::LtftBank2Pct,
                Mode01Pid::WidebandO2B2S1LambdaCurrent,
                Mode01Pid::WidebandO2B2S1LambdaVoltage,
                Mode01Pid::MafGramsPerSec,
                Mode01Pid::CalculatedLoadPct,
            ],
            Self::Misfire => &[
                // Core analyzer channels (CL trims, timing, MAP, coolant, live MIL/DTC count)
                Mode01Pid::EngineRpm,
                Mode01Pid::FuelSystemStatus,
                Mode01Pid::TimingAdvanceDeg,
                Mode01Pid::StftBank1Pct,
                Mode01Pid::LtftBank1Pct,
                Mode01Pid::IntakeMapKpa,
                Mode01Pid::CoolantTempC,
                Mode01Pid::MonitorStatusDtcCount,
                Mode01Pid::WidebandO2B1S1LambdaCurrent,
                Mode01Pid::WidebandO2B1S1LambdaVoltage,
                Mode01Pid::O2SensorB1S1VoltageV,
                // Secondary context
                Mode01Pid::CalculatedLoadPct,
                Mode01Pid::MafGramsPerSec,
            ],
            Self::BoostFuel => &[
                // Core analyzer channels (KOEO MAP/Baro, boost peak + lambda + FRP, CL trims)
                Mode01Pid::EngineRpm,
                Mode01Pid::IntakeMapKpa,
                Mode01Pid::BarometricPressureKpa,
                Mode01Pid::FuelRailGaugePressureKpa,
                Mode01Pid::FuelRailAbsPressureKpa,
                Mode01Pid::FuelPressureKpa,
                Mode01Pid::WidebandO2B1S1LambdaCurrent,
                Mode01Pid::WidebandO2B1S1LambdaVoltage,
                Mode01Pid::O2SensorB1S1VoltageV,
                Mode01Pid::FuelSystemStatus,
                Mode01Pid::StftBank1Pct,
                Mode01Pid::LtftBank1Pct,
                // Secondary context
                Mode01Pid::CommandedLambda,
                Mode01Pid::ThrottlePositionPct,
                Mode01Pid::IntakeAirTempC,
                Mode01Pid::AbsoluteLoadPct,
                Mode01Pid::CalculatedLoadPct,
            ],
            Self::Evap => &[
                // Core analyzer channels (EVAP purge split, vapor pressure, CL trims, MAP)
                Mode01Pid::EngineRpm,
                Mode01Pid::FuelSystemStatus,
                Mode01Pid::EvapPurgePct,
                Mode01Pid::EvapVaporPressurePa,
                Mode01Pid::StftBank1Pct,
                Mode01Pid::LtftBank1Pct,
                Mode01Pid::IntakeMapKpa,
                Mode01Pid::FuelLevelPct,
                // Secondary context
                Mode01Pid::CoolantTempC,
                Mode01Pid::MonitorStatusDtcCount,
            ],
            Self::Cooling => &[
                // Core analyzer channels (cooling health, KOEO thermal parity, oil temp, voltage)
                Mode01Pid::CoolantTempC,
                Mode01Pid::IntakeAirTempC,
                Mode01Pid::AmbientAirTempC,
                Mode01Pid::EngineRpm,
                Mode01Pid::EngineOilTempC,
                Mode01Pid::ControlModuleVoltageV,
                Mode01Pid::VehicleSpeedKmh,
                // Secondary context
                Mode01Pid::CalculatedLoadPct,
            ],
            Self::Charging => &[
                // Core analyzer channels (charging voltage health, RPM, coolant, MIL/DTC)
                Mode01Pid::ControlModuleVoltageV,
                Mode01Pid::EngineRpm,
                Mode01Pid::CoolantTempC,
                Mode01Pid::MonitorStatusDtcCount,
                Mode01Pid::CalculatedLoadPct,
            ],
            Self::Powertrain => &[
                Mode01Pid::EngineRpm,
                Mode01Pid::VehicleSpeedKmh,
                Mode01Pid::CalculatedLoadPct,
                Mode01Pid::CoolantTempC,
                Mode01Pid::IntakeMapKpa,
                Mode01Pid::IntakeAirTempC,
                Mode01Pid::TimingAdvanceDeg,
                Mode01Pid::ThrottlePositionPct,
                Mode01Pid::FuelRailGaugePressureKpa,
                Mode01Pid::BarometricPressureKpa,
                Mode01Pid::ControlModuleVoltageV,
            ],
            Self::Full => Mode01Pid::all_standard(),
        }
    }
}

/// Column header descriptor for a live telemetry stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveChannelSpec {
    /// Human-readable canonical channel name.
    pub name: String,
    /// Unit string (empty if dimensionless).
    pub unit: String,
}

impl LiveChannelSpec {
    /// Formats a CSV column header (`Name (Unit)` or `Name`).
    #[must_use]
    pub fn csv_header(&self) -> String {
        if self.unit.is_empty() {
            self.name.clone()
        } else {
            format!("{} ({})", self.name, self.unit)
        }
    }
}

/// A single timestamped live telemetry frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveSampleFrame {
    /// Elapsed timestamp in milliseconds since live capture started.
    pub timestamp_ms: u64,
    /// Decoded numeric channel values keyed by canonical channel name.
    pub values: BTreeMap<String, f64>,
}

/// Common pull-based interface implemented by live hardware pollers and session replay.
pub trait LiveSource {
    /// Ordered channel specifications emitted by this source.
    fn channels(&self) -> &[LiveChannelSpec];

    /// Produces the next [`LiveSampleFrame`], or `Ok(None)` when the source ends cleanly.
    ///
    /// # Errors
    /// Returns [`ObdError`] on fatal transport failure.
    fn next_frame(&mut self) -> Result<Option<LiveSampleFrame>, ObdError>;
}

/// Replays numeric channels from any [`veda_core::Session`] (`.TC` or `.CSV`) through the
/// exact same [`LiveSource`] pipeline as live hardware adapters.
#[derive(Debug)]
pub struct ReplaySource {
    channels: Vec<LiveChannelSpec>,
    timestamps_ms: Vec<u64>,
    columns: Vec<Vec<Option<f64>>>,
    cursor: usize,
    speed_multiplier: f64,
}

impl ReplaySource {
    /// Loads a local `.TC` or `.CSV` recording from `path` and wraps it in a [`ReplaySource`].
    ///
    /// # Errors
    /// Returns [`ObdError::Io`] if reading the file fails, or [`ObdError::Protocol`] if parsing fails.
    pub fn from_file(path: &Path, speed_multiplier: f64) -> Result<Self, ObdError> {
        let bytes = fs::read(path)?;
        let is_tc = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("tc"));
        let session = if is_tc {
            parse_tc(&bytes).map_err(|e| ObdError::Protocol(e.to_string()))?
        } else {
            parse_csv(bytes.as_slice()).map_err(|e| ObdError::Protocol(e.to_string()))?
        };
        Ok(Self::from_session(&session, speed_multiplier))
    }

    /// Creates a replay source from `session`.
    ///
    /// - `speed_multiplier = 1.0` replays at real-time intervals.
    /// - `speed_multiplier = 0.0` (or `<= 0.0`) replays immediately with zero sleeps (ideal for CI).
    #[must_use]
    pub fn from_session(session: &Session, speed_multiplier: f64) -> Self {
        let mut channels = Vec::new();
        let mut columns = Vec::new();

        for ch in session.channels() {
            if let Some(vals) = ch.values().as_numeric() {
                channels.push(LiveChannelSpec {
                    name: ch.label().to_owned(),
                    unit: ch.unit().as_str().to_owned(),
                });
                columns.push(vals.iter().map(|v| v.map(f64::from)).collect());
            }
        }

        let timestamps_ms: Vec<u64> = session
            .timestamps_ms()
            .iter()
            .copied()
            .map(u64::from)
            .collect();
        Self {
            channels,
            timestamps_ms,
            columns,
            cursor: 0,
            speed_multiplier,
        }
    }
}

impl LiveSource for ReplaySource {
    fn channels(&self) -> &[LiveChannelSpec] {
        &self.channels
    }

    fn next_frame(&mut self) -> Result<Option<LiveSampleFrame>, ObdError> {
        if self.cursor >= self.timestamps_ms.len() {
            return Ok(None);
        }

        if self.cursor > 0 && self.speed_multiplier > 0.0 {
            let delta_ms =
                self.timestamps_ms[self.cursor].saturating_sub(self.timestamps_ms[self.cursor - 1]);
            if delta_ms > 0 {
                #[allow(clippy::cast_precision_loss)]
                let scaled_ms = (delta_ms as f64) / self.speed_multiplier;
                if scaled_ms >= 1.0 {
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    thread::sleep(Duration::from_millis(scaled_ms.min(5_000.0) as u64));
                }
            }
        }

        let idx = self.cursor;
        self.cursor += 1;

        let base_ts = self.timestamps_ms.first().copied().unwrap_or(0);
        let timestamp_ms = self.timestamps_ms[idx].saturating_sub(base_ts);
        let mut values = BTreeMap::new();
        for (col_idx, spec) in self.channels.iter().enumerate() {
            if let Some(Some(v)) = self.columns.get(col_idx).and_then(|c| c.get(idx))
                && v.is_finite()
            {
                values.insert(spec.name.clone(), *v);
            }
        }

        Ok(Some(LiveSampleFrame {
            timestamp_ms,
            values,
        }))
    }
}

/// Maximum consecutive all-empty polling frames before [`ObdPollingSource`] fails cleanly.
const MAX_CONSECUTIVE_EMPTY_FRAMES: usize = 5;

/// Polls a generic set of Mode 01 PIDs and optional Data Pack [`SignalDefPackEntry`] definitions
/// over any [`ObdTransport`] (`KingPro`, `ELM327`, `STN`).
#[derive(Debug)]
pub struct ObdPollingSource<T: ObdTransport> {
    transport: T,
    pids: Vec<Mode01Pid>,
    signal_defs: Vec<SignalDefPackEntry>,
    channels: Vec<LiveChannelSpec>,
    tx_id: u32,
    rx_id: u32,
    pid_timeout: Duration,
    frame_interval: Duration,
    started_at: Instant,
    last_frame_at: Option<Instant>,
    consecutive_empty_frames: usize,
}

impl<T: ObdTransport> ObdPollingSource<T> {
    /// Creates a new live polling source targeting standard PCM `0x7E0 -> 0x7E8` at `target_hz`.
    #[must_use]
    pub fn new(transport: T, pids: Vec<Mode01Pid>, target_hz: f64) -> Self {
        let channels = pids
            .iter()
            .map(|pid| LiveChannelSpec {
                name: pid.canonical_name().to_owned(),
                unit: pid.unit().to_owned(),
            })
            .collect();
        let clamped_hz = target_hz.clamp(0.2, 20.0);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let interval_ms = (1000.0 / clamped_hz) as u64;
        Self {
            transport,
            pids,
            signal_defs: Vec::new(),
            channels,
            tx_id: PCM_PHYSICAL_TX_ID,
            rx_id: PCM_PHYSICAL_RX_ID,
            pid_timeout: Duration::from_millis(500),
            frame_interval: Duration::from_millis(interval_ms),
            started_at: Instant::now(),
            last_frame_at: None,
            consecutive_empty_frames: 0,
        }
    }

    /// Appends declarative OEM OBD-II / UDS [`SignalDefPackEntry`] channels (for example imported
    /// from an `OBDb` Data Pack) to be polled alongside the Mode 01 preset.
    #[must_use]
    pub fn with_signal_defs(mut self, signal_defs: Vec<SignalDefPackEntry>) -> Self {
        for sig in &signal_defs {
            if !self.channels.iter().any(|ch| ch.name == sig.name) {
                self.channels.push(LiveChannelSpec {
                    name: sig.name.clone(),
                    unit: sig.unit.clone(),
                });
            }
        }
        self.signal_defs = signal_defs;
        self
    }

    /// Consumes the polling source and returns the underlying transport.
    #[must_use]
    pub fn into_inner(self) -> T {
        self.transport
    }
}

impl<T: ObdTransport> LiveSource for ObdPollingSource<T> {
    fn channels(&self) -> &[LiveChannelSpec] {
        &self.channels
    }

    fn next_frame(&mut self) -> Result<Option<LiveSampleFrame>, ObdError> {
        if let Some(prev) = self.last_frame_at {
            let elapsed = prev.elapsed();
            if elapsed < self.frame_interval {
                thread::sleep(self.frame_interval.saturating_sub(elapsed));
            }
        }
        let now = Instant::now();
        self.last_frame_at = Some(now);

        let mut values = BTreeMap::new();
        for &pid in &self.pids {
            match query_mode01_pid(
                &mut self.transport,
                self.tx_id,
                self.rx_id,
                pid,
                self.pid_timeout,
            ) {
                Ok(val) if val.is_finite() => {
                    values.insert(pid.canonical_name().to_owned(), val);
                }
                Err(
                    err @ (ObdError::Io(_)
                    | ObdError::Locked
                    | ObdError::PinMuxRequired
                    | ObdError::Nack { .. }),
                ) => return Err(err),
                Ok(_) | Err(_) => {
                    // Non-finite value, per-PID timeout, or unsupported PID response: skip channel.
                }
            }
        }

        // Deduplicate identical (tx_id, rx_id, service, pid) requests within the same frame so
        // multi-signal UDS 0x22 DIDs only incur a single CAN round-trip.
        let mut did_cache: BTreeMap<(u32, u32, u8, u16), Option<Vec<u8>>> = BTreeMap::new();
        for sig in &self.signal_defs {
            let key = (sig.tx_id, sig.rx_id, sig.service, sig.pid);
            let cached = if let Some(entry) = did_cache.get(&key) {
                entry.as_deref()
            } else {
                let req = sig.build_request_payload();
                match self
                    .transport
                    .request_payload(sig.tx_id, sig.rx_id, &req, self.pid_timeout)
                {
                    Ok(resp) => {
                        did_cache.insert(key, Some(resp));
                        did_cache.get(&key).and_then(Option::as_deref)
                    }
                    Err(
                        err @ (ObdError::Io(_)
                        | ObdError::Locked
                        | ObdError::PinMuxRequired
                        | ObdError::Nack { .. }),
                    ) => return Err(err),
                    Err(_) => {
                        did_cache.insert(key, None);
                        None
                    }
                }
            };
            if let Some(resp) = cached
                && let Some(val) = sig.decode_response(resp)
            {
                values.insert(sig.name.clone(), val);
            }
        }

        if values.is_empty() {
            self.consecutive_empty_frames = self.consecutive_empty_frames.saturating_add(1);
            if self.consecutive_empty_frames >= MAX_CONSECUTIVE_EMPTY_FRAMES {
                return Err(ObdError::Timeout {
                    operation: "live OBD-II polling (5 consecutive empty frames — verify adapter and ignition)",
                });
            }
        } else {
            self.consecutive_empty_frames = 0;
        }

        #[allow(clippy::cast_possible_truncation)]
        let timestamp_ms = self.started_at.elapsed().as_millis() as u64;
        Ok(Some(LiveSampleFrame {
            timestamp_ms,
            values,
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{LiveSource, ObdPollingSource, ReplaySource};
    use crate::error::ObdError;
    use crate::obd::Mode01Pid;
    use crate::transport::ObdTransport;

    struct FailingTransport {
        locked: bool,
    }

    impl ObdTransport for FailingTransport {
        fn request_payload(
            &mut self,
            _tx_id: u32,
            _rx_id: u32,
            _payload: &[u8],
            _timeout: Duration,
        ) -> Result<Vec<u8>, ObdError> {
            if self.locked {
                Err(ObdError::Locked)
            } else {
                Err(ObdError::Timeout {
                    operation: "mock silence",
                })
            }
        }
    }

    #[test]
    fn polling_source_propagates_fatal_errors_and_stops_after_five_empty_frames() {
        let mut locked_src = ObdPollingSource::new(
            FailingTransport { locked: true },
            vec![Mode01Pid::EngineRpm],
            20.0,
        );
        assert!(matches!(locked_src.next_frame(), Err(ObdError::Locked)));

        let mut silent_src = ObdPollingSource::new(
            FailingTransport { locked: false },
            vec![Mode01Pid::EngineRpm],
            20.0,
        );
        for _ in 0..4 {
            assert!(silent_src.next_frame().is_ok());
        }
        assert!(matches!(
            silent_src.next_frame(),
            Err(ObdError::Timeout { .. })
        ));
    }

    #[test]
    fn replays_committed_lsx9_fixture_deterministically() {
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("fixtures")
            .join("sample_lsx9.tc");
        let bytes = std::fs::read(fixture).unwrap_or_default();
        let session = veda_core::parse_tc(&bytes).ok();
        assert!(session.is_some());
        if let Some(sess) = session {
            let mut replay = ReplaySource::from_session(&sess, 0.0);
            assert_ne!(replay.channels(), []);
            let first = replay.next_frame().ok().flatten();
            assert!(first.is_some());
            assert_eq!(first.as_ref().map(|f| f.timestamp_ms), Some(0));
        }
    }

    struct CountingUdsTransport {
        calls: usize,
    }

    impl ObdTransport for CountingUdsTransport {
        fn request_payload(
            &mut self,
            tx_id: u32,
            rx_id: u32,
            payload: &[u8],
            _timeout: Duration,
        ) -> Result<Vec<u8>, ObdError> {
            self.calls = self.calls.saturating_add(1);
            assert_eq!(tx_id, 0x7E0);
            assert_eq!(rx_id, 0x7E8);
            assert_eq!(payload, &[0x22, 0x11, 0x5E]);
            // Positive UDS response: 62 11 5E + 25000 (0x61A8) + -32 (0xFFE0)
            Ok(vec![0x62, 0x11, 0x5E, 0x61, 0xA8, 0xFF, 0xE0])
        }
    }

    #[test]
    fn polling_source_deduplicates_shared_uds_did_and_decodes_both_signals() {
        let sig_a = veda_core::data_pack::SignalDefPackEntry {
            id: "boost".to_owned(),
            name: "Turbo Boost".to_owned(),
            unit: "kPa".to_owned(),
            tx_id: 0x7E0,
            rx_id: 0x7E8,
            service: 0x22,
            pid: 0x115E,
            bit_offset: 0,
            bit_length: 16,
            signed: false,
            little_endian: false,
            scale: 0.01,
            offset: -100.0,
            min: None,
            max: None,
            bus: Some("hs-can".to_owned()),
            domain: Some("boost".to_owned()),
            canonical_role: None,
        };
        let sig_b = veda_core::data_pack::SignalDefPackEntry {
            id: "cam_err".to_owned(),
            name: "Cam Error".to_owned(),
            unit: "deg".to_owned(),
            tx_id: 0x7E0,
            rx_id: 0x7E8,
            service: 0x22,
            pid: 0x115E,
            bit_offset: 16,
            bit_length: 16,
            signed: true,
            little_endian: false,
            scale: 0.0625,
            offset: 0.0,
            min: None,
            max: None,
            bus: Some("hs-can".to_owned()),
            domain: Some("cam_timing".to_owned()),
            canonical_role: None,
        };

        let mut src = ObdPollingSource::new(CountingUdsTransport { calls: 0 }, Vec::new(), 20.0)
            .with_signal_defs(vec![sig_a, sig_b]);
        let frame = src.next_frame().ok().flatten();
        assert!(frame.is_some());
        if let Some(f) = frame {
            assert!((f.values["Turbo Boost"] - 150.0).abs() < 1e-6);
            assert!((f.values["Cam Error"] - (-2.0)).abs() < 1e-6);
        }
        assert_eq!(src.into_inner().calls, 1);
    }
}
