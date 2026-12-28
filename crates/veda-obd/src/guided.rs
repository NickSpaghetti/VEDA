//! Guided diagnostic capture engine: DTC-to-preset recommendation, per-transport poll-rate
//! budgets, automatic Tier-1 Data Pack OEM enrichment with single-bus routing, 5-second KOEO
//! parity evaluation, and live transport poll-rate benchmarking.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use veda_core::data_pack::{DataPack, SignalDefPackEntry};

use crate::error::ObdError;
use crate::obd::{
    Mode01Pid, PCM_PHYSICAL_RX_ID, PCM_PHYSICAL_TX_ID, SupportedPidSet, query_mode01_pid,
    query_supported_mode01_pids,
};
use crate::replay::{LivePreset, LiveSampleFrame};
use crate::transport::{CanBus, ObdTransport};

/// Duration of the guided Key-On Engine-Off (KOEO) sensor parity window at capture start (5s).
pub const KOEO_DURATION_MS: u64 = 5_000;

/// Standard channel-count tiers measured by `veda obd bench-rate`.
pub const BENCH_CHANNEL_TIERS: [usize; 4] = [4, 8, 12, 16];

/// Maximum acceptable KOEO `|MAP - Barometric Pressure|` delta in kPa.
pub const KOEO_MAP_BARO_TOLERANCE_KPA: f64 = 5.0;

/// Maximum acceptable KOEO `|IAT - Ambient Air Temp|` delta in Celsius.
pub const KOEO_IAT_AMBIENT_TOLERANCE_C: f64 = 8.0;

/// Transport profile used to select measured poll-rate budgets and multi-bus capabilities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportProfile {
    /// `KingPro` / `EasyDiag` 4 raw CAN over Bluetooth SPP (`27 01 63 04` + `63 03` per PID).
    KingProRawCan,
    /// Generic ELM327 ASCII command adapter (HS-CAN / legacy protocols, no MS-CAN pin mux).
    Elm327Ascii,
    /// `STN21xx` / STN2255 ASCII command adapter with `STP33` / `STP53` HS/MS-CAN switching.
    StnAscii,
    /// `WiCAN PRO` raw CAN binary streaming adapter (HS/MS/CH/SW-CAN).
    WicanRawCan,
    /// Deterministic file or session replay (no hardware round-trip limit).
    Replay,
}

/// Per-transport channel cap and target polling rate derived from transport round-trip cost.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct TransportPollBudget {
    /// Transport profile identifier.
    pub profile: TransportProfile,
    /// Maximum total channels (Mode 01 + OEM Mode 22) polled per frame to preserve sample rate.
    pub max_channels: usize,
    /// Recommended target frame rate in Hz.
    pub recommended_hz: f64,
    /// Whether this adapter can switch to Ford MS-CAN (125 kbps, pins 3/11).
    pub supports_mscan: bool,
    /// Short engineering note describing round-trip characteristics.
    pub notes: &'static str,
}

impl TransportProfile {
    /// Returns the poll-rate budget and bus capability metadata for this transport.
    #[must_use]
    pub const fn poll_budget(self) -> TransportPollBudget {
        match self {
            Self::KingProRawCan => TransportPollBudget {
                profile: self,
                max_channels: 10,
                recommended_hz: 1.5,
                supports_mscan: true,
                notes: "Measured KingPro raw CAN over BT SPP (HS-CAN 500k): 4ch=3.78Hz (15.1 PIDs/s), 8ch=1.55Hz (12.4 PIDs/s), 12ch=0.96Hz (11.5 PIDs/s), 16ch=0.47Hz (7.5 PIDs/s).",
            },
            Self::Elm327Ascii => TransportPollBudget {
                profile: self,
                max_channels: 8,
                recommended_hz: 2.0,
                supports_mscan: false,
                notes: "Generic ELM327 ASCII exchange over BT/Wi-Fi/USB (no MS-CAN pin mux).",
            },
            Self::StnAscii => TransportPollBudget {
                profile: self,
                max_channels: 12,
                recommended_hz: 3.0,
                supports_mscan: true,
                notes: "STN21xx/STN2255 ASCII adapter with STP33/STP53 HS/MS-CAN switching.",
            },
            Self::WicanRawCan => TransportPollBudget {
                profile: self,
                max_channels: 16,
                recommended_hz: 5.0,
                supports_mscan: true,
                notes: "WiCAN PRO raw CAN binary frames with HS/MS/CH/SW-CAN support.",
            },
            Self::Replay => TransportPollBudget {
                profile: self,
                max_channels: 32,
                recommended_hz: 10.0,
                supports_mscan: true,
                notes: "Local recording replay (unbounded by hardware CAN latency).",
            },
        }
    }
}

/// One generic SAE DTC-family recommendation mapping fault codes to a [`LivePreset`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetRecommendation {
    /// Recommended diagnostic capture preset.
    pub preset: LivePreset,
    /// Matched DTC strings that triggered this recommendation.
    pub matched_dtcs: Vec<String>,
    /// Plain-English explanation of why these channels matter for the matched codes.
    pub reason: String,
}

/// Recommends one or more generic [`LivePreset`]s from raw OBD-II / UDS DTC strings.
///
/// 100% generic across all makes and models using SAE J2012 code families.
#[must_use]
pub fn recommend_presets_for_dtcs(dtcs: &[&str]) -> Vec<PresetRecommendation> {
    let mut grouped: BTreeMap<&'static str, (LivePreset, Vec<String>, &'static str)> =
        BTreeMap::new();

    for raw in dtcs {
        let code = raw.trim().to_ascii_uppercase();
        if code.len() < 5 {
            continue;
        }
        let Some((preset, reason)) = classify_sae_dtc_family(&code) else {
            continue;
        };
        let entry = grouped
            .entry(preset.as_slug())
            .or_insert_with(|| (preset, Vec::new(), reason));
        if !entry.1.contains(&code) {
            entry.1.push(code);
        }
    }

    if grouped.is_empty() {
        return vec![PresetRecommendation {
            preset: LivePreset::Baseline,
            matched_dtcs: Vec::new(),
            reason: "No specific powertrain DTC family detected; start with Baseline / General Health to check trims, load, temps, and voltage.".to_owned(),
        }];
    }

    let mut recs: Vec<PresetRecommendation> = grouped
        .into_values()
        .map(|(preset, matched_dtcs, reason)| PresetRecommendation {
            preset,
            matched_dtcs,
            reason: reason.to_owned(),
        })
        .collect();
    recs.sort_by(|a, b| {
        b.matched_dtcs
            .len()
            .cmp(&a.matched_dtcs.len())
            .then_with(|| a.preset.as_slug().cmp(b.preset.as_slug()))
    });
    recs
}

fn classify_sae_dtc_family(code: &str) -> Option<(LivePreset, &'static str)> {
    let bytes = code.as_bytes();
    if bytes.len() < 5 || bytes[0] != b'P' {
        return None;
    }
    let num = u16::from_str_radix(&code[1..5], 16).ok()?;
    match num {
        // Fuel trims, O2 sensors, post-cat trim, lean/rich stuck O2
        0x0170..=0x0175 | 0x0130..=0x0167 | 0x2096..=0x2099 | 0x2195..=0x2198 => Some((
            LivePreset::FuelTrim,
            "Tracks short/long-term fuel trims, closed-loop status, MAP/MAF, Baro, and EVAP purge to separate vacuum leaks from fuel delivery or O2 faults.",
        )),
        // Cylinder misfires and ignition coil circuit faults
        0x0300..=0x0312 | 0x0351..=0x0362 => Some((
            LivePreset::Misfire,
            "Captures RPM, load, ignition timing advance, fuel trims, and airflow to catch idle vs. load misfires.",
        )),
        // Turbo boost control & fuel rail pressure
        0x0299 | 0x0234..=0x0246 | 0x0087..=0x0094 | 0x0190..=0x0194 => Some((
            LivePreset::BoostFuel,
            "Logs MAP vs. Baro, throttle, fuel rail pressure, IAT, and trims to spot underboost, overboost, or rail pressure drop.",
        )),
        // Evaporative emissions & purge flow
        0x0440..=0x0457 | 0x0496 => Some((
            LivePreset::Evap,
            "Watches commanded EVAP purge %, vapor pressure, fuel level, and STFT shift during purge activation.",
        )),
        // Coolant temperature, thermostat, and overheating
        0x0115..=0x0128 | 0x0217 => Some((
            LivePreset::Cooling,
            "Monitors coolant temp, IAT, ambient temp, load, and speed to separate thermostat, airflow, and fan issues.",
        )),
        // System voltage and alternator control
        0x0560..=0x0563 | 0x0620..=0x0626 => Some((
            LivePreset::Charging,
            "Records KOEO resting voltage and loaded alternator output against RPM and engine load.",
        )),
        _ => None,
    }
}

/// Reason why a candidate OEM signal was excluded from a [`ResolvedCapturePlan`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedSignalNote {
    /// Signal display name.
    pub name: String,
    /// Plain-English explanation of why this signal was skipped.
    pub reason: String,
}

/// Complete, validated channel and bus plan for a live capture session.
#[derive(Debug, Clone, Serialize)]
pub struct ResolvedCapturePlan {
    /// Selected preset.
    pub preset: LivePreset,
    /// Selected single CAN bus for this capture (no mid-capture round-robin switching).
    pub active_bus: CanBus,
    /// Active transport poll-rate budget.
    pub budget: TransportPollBudget,
    /// Active Mode 01 PIDs after supported-PID intersection.
    pub mode01_pids: Vec<Mode01Pid>,
    /// Mode 01 PIDs dropped because the ECU reported them unsupported (e.g. MAF on speed-density).
    pub skipped_mode01_pids: Vec<String>,
    /// Domain-matched OEM Mode 22 signals included within the transport channel budget.
    pub oem_signals: Vec<SignalDefPackEntry>,
    /// OEM signals skipped due to bus capability, single-bus policy, or channel budget.
    pub skipped_oem_signals: Vec<SkippedSignalNote>,
    /// Plain-English notes explaining fallbacks or tips (e.g. `veda plugin import-obdb`).
    pub notes: Vec<String>,
}

/// Resolves a generic [`LivePreset`] against ECU supported-PID bitmasks, transport capabilities,
/// and an optional Tier-1 Data Pack using a single-bus-per-capture policy.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "sequential bitmask filtering, role deduplication, budget prioritization, capability notices, and OEM enrichment"
)]
pub fn build_capture_plan(
    preset: LivePreset,
    transport: TransportProfile,
    requested_bus: Option<CanBus>,
    supported_pids: Option<&SupportedPidSet>,
    data_pack: Option<&DataPack>,
) -> ResolvedCapturePlan {
    let budget = transport.poll_budget();
    let mut notes = Vec::new();

    // 1. Intersect Mode 01 preset PIDs with ECU-supported bitmasks when available.
    let (mut mode01_pids, mut skipped_mode01_pids) = match supported_pids {
        Some(mask) => {
            let (ok, dropped) = mask.filter_pids(preset.pids());
            let dropped_names: Vec<String> = dropped
                .iter()
                .map(|p| p.canonical_name().to_owned())
                .collect();
            if !dropped_names.is_empty() {
                notes.push(format!(
                    "Skipped {} unsupported Mode 01 PID(s): {}.",
                    dropped_names.len(),
                    dropped_names.join(", ")
                ));
            }
            // If every single PID was filtered (for example a quirky ECU reporting 0 mask), keep preset.
            if ok.is_empty() {
                (preset.pids().to_vec(), Vec::new())
            } else {
                (ok, dropped_names)
            }
        }
        None => (preset.pids().to_vec(), Vec::new()),
    };

    // 1b. Smart role deduplication: prefer wideband O2 (0x34 > 0x24) over narrowband (0x14),
    // and prefer gauge FRP (0x23) over fallback rail pressure PIDs so poll slots are never wasted.
    mode01_pids = deduplicate_sensor_roles(mode01_pids);

    // 1c. Prioritize core analyzer-required PIDs before trimming to transport poll-rate budget.
    prioritize_core_analyzer_pids(preset, &mut mode01_pids);
    if mode01_pids.len() > budget.max_channels {
        let trimmed: Vec<String> = mode01_pids
            .drain(budget.max_channels..)
            .map(|p| p.canonical_name().to_owned())
            .collect();
        if !trimmed.is_empty() {
            notes.push(format!(
                "Trimmed {} secondary channel(s) to stay within the {}-channel poll-rate budget: {}.",
                trimmed.len(),
                budget.max_channels,
                trimmed.join(", ")
            ));
            skipped_mode01_pids.extend(trimmed);
        }
    }

    // 1d. Upfront pre-drive capability notices if ECU/budget dropped a PID needed by an analyzer check.
    append_capability_notices(preset, &mode01_pids, &mut notes);

    // 2. Resolve single active CAN bus (no mid-capture bus switching).
    let active_bus = match requested_bus {
        Some(CanBus::MsCan125k) if !budget.supports_mscan => {
            notes.push(
                "Requested MS-CAN, but this adapter cannot switch to MS-CAN (pins 3/11). Falling back to HS-CAN Mode 01."
                    .to_owned(),
            );
            CanBus::HsCan500k
        }
        Some(bus) => bus,
        None => CanBus::HsCan500k,
    };

    // 3. Domain-match OEM [[signal_defs]] from the installed Tier-1 Data Pack within remaining budget.
    let mut oem_signals = Vec::new();
    let mut skipped_oem_signals = Vec::new();

    if let Some(pack) = data_pack {
        let domains = preset.domains();
        let active_bus_slug = active_bus.as_slug();
        let remaining_slots = budget.max_channels.saturating_sub(mode01_pids.len());

        for sig in &pack.signal_defs {
            let domain_matches = sig
                .domain
                .as_deref()
                .is_some_and(|d| domains.iter().any(|want| want.eq_ignore_ascii_case(d)));
            if !domain_matches {
                continue;
            }
            let sig_bus = sig.effective_bus();
            if !sig_bus.eq_ignore_ascii_case(active_bus_slug) {
                let reason = if sig_bus.eq_ignore_ascii_case("ms-can") && !budget.supports_mscan {
                    "Requires MS-CAN (pins 3/11), which this adapter does not support; falling back to HS-CAN Mode 01.".to_owned()
                } else {
                    format!(
                        "Targets {sig_bus}, but capture is running on {active_bus_slug} (single-bus per capture preserves sample rate)."
                    )
                };
                skipped_oem_signals.push(SkippedSignalNote {
                    name: sig.name.clone(),
                    reason,
                });
                continue;
            }
            if oem_signals.len() >= remaining_slots {
                skipped_oem_signals.push(SkippedSignalNote {
                    name: sig.name.clone(),
                    reason: format!(
                        "Skipped to stay within the {}-channel poll-rate budget for this transport.",
                        budget.max_channels
                    ),
                });
                continue;
            }
            oem_signals.push(sig.clone());
        }
    } else {
        notes.push(
            "No OEM Data Pack active. Import one with `veda plugin import-obdb` to automatically add manufacturer Mode 22 channels."
                .to_owned(),
        );
    }

    ResolvedCapturePlan {
        preset,
        active_bus,
        budget,
        mode01_pids,
        skipped_mode01_pids,
        oem_signals,
        skipped_oem_signals,
        notes,
    }
}

/// Deduplicates overlapping sensor roles so poll slots are never wasted on redundant PIDs.
///
/// - Bank 1 Sensor 1 O2: prefers `0x34` (wideband current) > `0x24` (wideband voltage) > `0x14` (narrowband).
/// - Bank 2 Sensor 1 O2: prefers `0x38` (wideband current) > `0x28` (wideband voltage) > `0x18` (narrowband).
/// - Fuel Rail Pressure: prefers `0x23` (gauge FRP) > `0x59` (absolute FRP) > `0x22` (relative FRP) > `0x0A` (fuel pressure).
fn deduplicate_sensor_roles(pids: Vec<Mode01Pid>) -> Vec<Mode01Pid> {
    let best_b1_o2 = [
        Mode01Pid::WidebandO2B1S1LambdaCurrent,
        Mode01Pid::WidebandO2B1S1LambdaVoltage,
        Mode01Pid::O2SensorB1S1VoltageV,
    ]
    .into_iter()
    .find(|want| pids.contains(want));

    let best_b2_o2 = [
        Mode01Pid::WidebandO2B2S1LambdaCurrent,
        Mode01Pid::WidebandO2B2S1LambdaVoltage,
        Mode01Pid::O2SensorB2S1VoltageV,
    ]
    .into_iter()
    .find(|want| pids.contains(want));

    let best_frp = [
        Mode01Pid::FuelRailGaugePressureKpa,
        Mode01Pid::FuelRailAbsPressureKpa,
        Mode01Pid::FuelRailRelPressureKpa,
        Mode01Pid::FuelPressureKpa,
    ]
    .into_iter()
    .find(|want| pids.contains(want));

    pids.into_iter()
        .filter(|&p| {
            if matches!(
                p,
                Mode01Pid::WidebandO2B1S1LambdaCurrent
                    | Mode01Pid::WidebandO2B1S1LambdaVoltage
                    | Mode01Pid::O2SensorB1S1VoltageV
            ) {
                return best_b1_o2 == Some(p);
            }
            if matches!(
                p,
                Mode01Pid::WidebandO2B2S1LambdaCurrent
                    | Mode01Pid::WidebandO2B2S1LambdaVoltage
                    | Mode01Pid::O2SensorB2S1VoltageV
            ) {
                return best_b2_o2 == Some(p);
            }
            if matches!(
                p,
                Mode01Pid::FuelRailGaugePressureKpa
                    | Mode01Pid::FuelRailAbsPressureKpa
                    | Mode01Pid::FuelRailRelPressureKpa
                    | Mode01Pid::FuelPressureKpa
            ) {
                return best_frp == Some(p);
            }
            true
        })
        .collect()
}

/// Returns `true` when `pid` is required by `veda-core::analyze_session` or
/// `evaluate_first_look_health_with_profile` for `preset`'s diagnostic domain.
const fn is_core_analyzer_pid(preset: LivePreset, pid: Mode01Pid) -> bool {
    match preset {
        LivePreset::Baseline => matches!(
            pid,
            Mode01Pid::EngineRpm
                | Mode01Pid::FuelSystemStatus
                | Mode01Pid::StftBank1Pct
                | Mode01Pid::LtftBank1Pct
                | Mode01Pid::IntakeMapKpa
                | Mode01Pid::BarometricPressureKpa
                | Mode01Pid::CoolantTempC
                | Mode01Pid::IntakeAirTempC
                | Mode01Pid::AmbientAirTempC
                | Mode01Pid::ControlModuleVoltageV
                | Mode01Pid::WidebandO2B1S1LambdaCurrent
                | Mode01Pid::WidebandO2B1S1LambdaVoltage
                | Mode01Pid::O2SensorB1S1VoltageV
        ),
        LivePreset::FuelTrim => matches!(
            pid,
            Mode01Pid::EngineRpm
                | Mode01Pid::FuelSystemStatus
                | Mode01Pid::StftBank1Pct
                | Mode01Pid::LtftBank1Pct
                | Mode01Pid::IntakeMapKpa
                | Mode01Pid::BarometricPressureKpa
                | Mode01Pid::EvapPurgePct
                | Mode01Pid::WidebandO2B1S1LambdaCurrent
                | Mode01Pid::WidebandO2B1S1LambdaVoltage
                | Mode01Pid::O2SensorB1S1VoltageV
        ),
        LivePreset::Misfire => matches!(
            pid,
            Mode01Pid::EngineRpm
                | Mode01Pid::FuelSystemStatus
                | Mode01Pid::TimingAdvanceDeg
                | Mode01Pid::StftBank1Pct
                | Mode01Pid::LtftBank1Pct
                | Mode01Pid::IntakeMapKpa
                | Mode01Pid::CoolantTempC
                | Mode01Pid::MonitorStatusDtcCount
        ),
        LivePreset::BoostFuel => matches!(
            pid,
            Mode01Pid::EngineRpm
                | Mode01Pid::IntakeMapKpa
                | Mode01Pid::BarometricPressureKpa
                | Mode01Pid::FuelRailGaugePressureKpa
                | Mode01Pid::FuelRailAbsPressureKpa
                | Mode01Pid::FuelRailRelPressureKpa
                | Mode01Pid::FuelPressureKpa
                | Mode01Pid::WidebandO2B1S1LambdaCurrent
                | Mode01Pid::WidebandO2B1S1LambdaVoltage
                | Mode01Pid::O2SensorB1S1VoltageV
                | Mode01Pid::FuelSystemStatus
                | Mode01Pid::StftBank1Pct
                | Mode01Pid::LtftBank1Pct
        ),
        LivePreset::Evap => matches!(
            pid,
            Mode01Pid::EngineRpm
                | Mode01Pid::FuelSystemStatus
                | Mode01Pid::EvapPurgePct
                | Mode01Pid::EvapVaporPressurePa
                | Mode01Pid::StftBank1Pct
                | Mode01Pid::LtftBank1Pct
                | Mode01Pid::IntakeMapKpa
                | Mode01Pid::FuelLevelPct
        ),
        LivePreset::Cooling => matches!(
            pid,
            Mode01Pid::CoolantTempC
                | Mode01Pid::IntakeAirTempC
                | Mode01Pid::AmbientAirTempC
                | Mode01Pid::EngineRpm
                | Mode01Pid::EngineOilTempC
                | Mode01Pid::ControlModuleVoltageV
                | Mode01Pid::VehicleSpeedKmh
        ),
        LivePreset::Charging => matches!(
            pid,
            Mode01Pid::ControlModuleVoltageV
                | Mode01Pid::EngineRpm
                | Mode01Pid::CoolantTempC
                | Mode01Pid::MonitorStatusDtcCount
        ),
        LivePreset::Basic | LivePreset::Powertrain | LivePreset::Full => true,
    }
}

/// Stable-partitions core analyzer-required PIDs ahead of secondary PIDs so budget
/// trimming never drops a required diagnostic channel before optional ones.
fn prioritize_core_analyzer_pids(preset: LivePreset, pids: &mut Vec<Mode01Pid>) {
    let mut core = Vec::with_capacity(pids.len());
    let mut secondary = Vec::new();
    for pid in pids.drain(..) {
        if is_core_analyzer_pid(preset, pid) {
            core.push(pid);
        } else {
            secondary.push(pid);
        }
    }
    pids.extend(core);
    pids.extend(secondary);
}

/// Appends upfront pre-drive capability notes when the ECU or poll budget omitted a
/// PID that one of `veda-core`'s deterministic checks depends on.
fn append_capability_notices(preset: LivePreset, pids: &[Mode01Pid], notes: &mut Vec<String>) {
    let has = |p: Mode01Pid| pids.contains(&p);
    let has_lambda = has(Mode01Pid::WidebandO2B1S1LambdaCurrent)
        || has(Mode01Pid::WidebandO2B1S1LambdaVoltage)
        || has(Mode01Pid::O2SensorB1S1VoltageV)
        || has(Mode01Pid::CommandedLambda);
    let has_frp = has(Mode01Pid::FuelRailGaugePressureKpa)
        || has(Mode01Pid::FuelRailAbsPressureKpa)
        || has(Mode01Pid::FuelRailRelPressureKpa)
        || has(Mode01Pid::FuelPressureKpa);

    if matches!(
        preset,
        LivePreset::Baseline | LivePreset::FuelTrim | LivePreset::BoostFuel
    ) && !(has(Mode01Pid::IntakeMapKpa) && has(Mode01Pid::BarometricPressureKpa))
    {
        notes.push(
            "Pre-drive notice: ECU or budget omitted MAP (0x0B) or Baro (0x33); KOEO MAP parity check will be unavailable."
                .to_owned(),
        );
    }
    if matches!(preset, LivePreset::Baseline | LivePreset::Cooling)
        && !(has(Mode01Pid::IntakeAirTempC) && has(Mode01Pid::AmbientAirTempC))
    {
        notes.push(
            "Pre-drive notice: ECU or budget omitted IAT (0x0F) or Ambient Temp (0x46); KOEO thermal parity check will be unavailable."
                .to_owned(),
        );
    }
    if matches!(
        preset,
        LivePreset::Baseline | LivePreset::FuelTrim | LivePreset::BoostFuel
    ) && !has_lambda
    {
        notes.push(
            "Pre-drive notice: ECU or budget omitted Bank 1 O2 / Lambda; Lambda control check will be unavailable."
                .to_owned(),
        );
    }
    if preset == LivePreset::BoostFuel && !has_frp {
        notes.push(
            "Pre-drive notice: ECU or budget omitted Fuel Rail Pressure; FRP load stability check will be unavailable."
                .to_owned(),
        );
    }
    if matches!(preset, LivePreset::Evap | LivePreset::FuelTrim) && !has(Mode01Pid::EvapPurgePct) {
        notes.push(
            "Pre-drive notice: ECU or budget omitted Commanded EVAP Purge (0x2E); EVAP trim split check will be unavailable."
                .to_owned(),
        );
    }
}

/// Live KOEO parity readout computed during the first 5 seconds of a guided capture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KoeoParityReadout {
    /// Remaining milliseconds in the 5-second KOEO window (`0` once complete).
    pub remaining_ms: u64,
    /// `true` if `Engine Speed` is `0` (or absent) during KOEO; `false` if engine is already running.
    pub engine_off: bool,
    /// `|MAP - Baro|` in kPa when both channels are present.
    pub map_baro_delta_kpa: Option<f64>,
    /// `true` when `map_baro_delta_kpa <= 5.0 kPa`.
    pub map_baro_ok: Option<bool>,
    /// `|IAT - Ambient|` in Celsius when both channels are present.
    pub iat_ambient_delta_c: Option<f64>,
    /// `true` when `iat_ambient_delta_c <= 8.0 C`.
    pub iat_ambient_ok: Option<bool>,
}

/// Current guided capture phase emitted for each live frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum GuidedCapturePhase {
    /// Initial 5-second Key-On Engine-Off parity check.
    KoeoParity(KoeoParityReadout),
    /// Active driving cue after KOEO finishes.
    DriveCue {
        /// 0-based cue index.
        step_index: usize,
        /// Total cues for the active preset.
        total_steps: usize,
        /// Plain-English driving instruction.
        cue: String,
    },
}

/// Evaluates the current [`GuidedCapturePhase`] from a live [`LiveSampleFrame`] and [`LivePreset`].
#[must_use]
pub fn evaluate_guided_phase(preset: LivePreset, frame: &LiveSampleFrame) -> GuidedCapturePhase {
    if frame.timestamp_ms < KOEO_DURATION_MS {
        let rpm = frame
            .values
            .get(Mode01Pid::EngineRpm.canonical_name())
            .copied()
            .unwrap_or(0.0);
        let map = frame
            .values
            .get(Mode01Pid::IntakeMapKpa.canonical_name())
            .copied();
        let baro = frame
            .values
            .get(Mode01Pid::BarometricPressureKpa.canonical_name())
            .copied();
        let iat = frame
            .values
            .get(Mode01Pid::IntakeAirTempC.canonical_name())
            .copied();
        let amb = frame
            .values
            .get(Mode01Pid::AmbientAirTempC.canonical_name())
            .copied();

        let map_baro_delta_kpa = map.zip(baro).map(|(m, b)| (m - b).abs());
        let map_baro_ok = map_baro_delta_kpa.map(|d| d <= KOEO_MAP_BARO_TOLERANCE_KPA);
        let iat_ambient_delta_c = iat.zip(amb).map(|(i, a)| (i - a).abs());
        let iat_ambient_ok = iat_ambient_delta_c.map(|d| d <= KOEO_IAT_AMBIENT_TOLERANCE_C);

        return GuidedCapturePhase::KoeoParity(KoeoParityReadout {
            remaining_ms: KOEO_DURATION_MS.saturating_sub(frame.timestamp_ms),
            engine_off: rpm < 100.0,
            map_baro_delta_kpa,
            map_baro_ok,
            iat_ambient_delta_c,
            iat_ambient_ok,
        });
    }

    let cues = preset.drive_cues();
    let elapsed_after_koeo_sec = (frame.timestamp_ms - KOEO_DURATION_MS) / 1_000;
    #[allow(clippy::cast_possible_truncation)]
    let step_index = ((elapsed_after_koeo_sec / 30) as usize).min(cues.len().saturating_sub(1));
    GuidedCapturePhase::DriveCue {
        step_index,
        total_steps: cues.len(),
        cue: cues
            .get(step_index)
            .copied()
            .unwrap_or("Continue steady driving to complete capture.")
            .to_owned(),
    }
}

/// One measured channel-count tier from `veda obd bench-rate`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RateBenchTier {
    /// Number of Mode 01 PIDs polled per frame (`4`, `8`, `12`, or `16`).
    pub channel_count: usize,
    /// Number of full frames completed.
    pub frames_completed: usize,
    /// Number of individual PID queries that returned `Ok`.
    pub pids_ok: usize,
    /// Total elapsed wall time in milliseconds.
    pub elapsed_ms: u64,
    /// Average milliseconds per complete frame.
    pub avg_frame_ms: f64,
    /// Achieved complete frames per second.
    pub frames_per_sec: f64,
    /// Achieved individual PID responses per second.
    pub pids_per_sec: f64,
}

/// Full structured report emitted by `veda obd bench-rate`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RateBenchReport {
    /// Adapter slug benchmarked (`kingpro`, `elm327`, or `replay`).
    pub adapter: String,
    /// Target bus slug (`hs-can` or `ms-can`).
    pub bus: String,
    /// Measured results at 4, 8, 12, and 16 channels.
    pub tiers: Vec<RateBenchTier>,
}

/// Runs a live poll-rate benchmark at 4, 8, 12, and 16 Mode 01 PIDs over `transport`.
///
/// Queries ECU supported-PID bitmasks (`01 00/20/40/60`) first and cycles through confirmed
/// supported PIDs so unsupported-PID timeouts never skew the transport round-trip measurement.
///
/// # Errors
/// Returns [`ObdError`] immediately on fatal transport errors (`Io`, `Locked`, `PinMuxRequired`, `Nack`).
pub fn run_poll_rate_benchmark<T: ObdTransport>(
    transport: &mut T,
    adapter: &str,
    bus: CanBus,
    frames_per_tier: usize,
    pid_timeout: Duration,
) -> Result<RateBenchReport, ObdError> {
    let full = LivePreset::Full.pids();
    let supported_pool: Vec<Mode01Pid> = match query_supported_mode01_pids(
        transport,
        PCM_PHYSICAL_TX_ID,
        PCM_PHYSICAL_RX_ID,
        pid_timeout,
    ) {
        Ok(mask) => {
            let (ok, _skipped) = mask.filter_pids(full);
            if ok.is_empty() { full.to_vec() } else { ok }
        }
        Err(
            err @ (ObdError::Io(_)
            | ObdError::Locked
            | ObdError::PinMuxRequired
            | ObdError::Nack { .. }),
        ) => return Err(err),
        Err(_) => full.to_vec(),
    };
    let frames = frames_per_tier.max(1);
    let mut tiers = Vec::with_capacity(BENCH_CHANNEL_TIERS.len());

    for tier_size in BENCH_CHANNEL_TIERS {
        let started = Instant::now();
        let mut pids_ok: usize = 0;

        for _ in 0..frames {
            for idx in 0..tier_size {
                let pid = supported_pool[idx % supported_pool.len()];
                match query_mode01_pid(
                    transport,
                    PCM_PHYSICAL_TX_ID,
                    PCM_PHYSICAL_RX_ID,
                    pid,
                    pid_timeout,
                ) {
                    Ok(_) => pids_ok = pids_ok.saturating_add(1),
                    Err(
                        err @ (ObdError::Io(_)
                        | ObdError::Locked
                        | ObdError::PinMuxRequired
                        | ObdError::Nack { .. }),
                    ) => return Err(err),
                    Err(_) => {}
                }
            }
        }

        let elapsed = started.elapsed();
        let elapsed_secs = elapsed.as_secs_f64().max(1e-6);
        #[allow(clippy::cast_possible_truncation)]
        let elapsed_ms = elapsed.as_millis() as u64;
        #[allow(clippy::cast_precision_loss)]
        let frames_f = frames as f64;
        #[allow(clippy::cast_precision_loss)]
        let pids_ok_f = pids_ok as f64;

        tiers.push(RateBenchTier {
            channel_count: tier_size,
            frames_completed: frames,
            pids_ok,
            elapsed_ms,
            avg_frame_ms: (elapsed_secs * 1000.0) / frames_f,
            frames_per_sec: frames_f / elapsed_secs,
            pids_per_sec: pids_ok_f / elapsed_secs,
        });
    }

    Ok(RateBenchReport {
        adapter: adapter.to_owned(),
        bus: bus.as_slug().to_owned(),
        tiers,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::time::Duration;

    use veda_core::obdb::import_obdb_json;

    use super::{
        GuidedCapturePhase, TransportProfile, build_capture_plan, evaluate_guided_phase,
        recommend_presets_for_dtcs, run_poll_rate_benchmark,
    };
    use crate::error::ObdError;
    use crate::obd::{Mode01Pid, SupportedPidSet};
    use crate::replay::{LivePreset, LiveSampleFrame};
    use crate::transport::{CanBus, ObdTransport};

    #[test]
    fn recommends_generic_presets_from_sae_dtc_families() {
        let recs = recommend_presets_for_dtcs(&["P0171", "P0174", "P0302", "P0299"]);
        assert_eq!(recs.len(), 3);
        assert_eq!(recs[0].preset, LivePreset::FuelTrim);
        assert_eq!(recs[0].matched_dtcs, vec!["P0171", "P0174"]);
        assert!(recs.iter().any(|r| r.preset == LivePreset::Misfire));
        assert!(recs.iter().any(|r| r.preset == LivePreset::BoostFuel));

        let fallback = recommend_presets_for_dtcs(&[]);
        assert_eq!(fallback.len(), 1);
        assert_eq!(fallback[0].preset, LivePreset::Baseline);
    }

    #[test]
    fn capture_plan_filters_unsupported_maf_enriches_oem_and_handles_mscan_fallback()
    -> Result<(), String> {
        let obdb = r#"{
          "commands": [
            {
              "hdr": "7E0",
              "rax": "7E8",
              "cmd": { "22": "115E" },
              "signals": [
                {
                  "id": "BOOST_ACT",
                  "path": "Engine",
                  "name": "Turbo Boost Actual",
                  "fmt": { "bix": 0, "len": 16, "mul": 0.01, "add": -100, "unit": "kpa" }
                }
              ]
            },
            {
              "hdr": "726",
              "bus": "ms-can",
              "cmd": { "22": "DD01" },
              "signals": [
                {
                  "id": "BCM_VOLT",
                  "path": "Body",
                  "name": "Battery Voltage",
                  "fmt": { "bix": 0, "len": 8, "mul": 0.1, "unit": "volts" }
                }
              ]
            }
          ]
        }"#;
        let pack = import_obdb_json(obdb, "test-pack", "Test Pack", None)?.pack;

        // Speed-density ECU: supports MAP (0x0B), RPM (0x0C), Load (0x04), Coolant (0x05),
        // STFT1 (0x06), LTFT1 (0x07), IAT (0x0F), Baro (0x33), Voltage (0x42), NO MAF (0x10).
        let mut bank0: u32 = 0;
        for pid in [0x04_u8, 0x05, 0x06, 0x07, 0x0B, 0x0C, 0x0F, 0x11] {
            bank0 |= 1_u32 << (31 - (pid - 1));
        }
        let bank1: u32 = (1_u32 << (31 - (0x23 - 0x21))) | (1_u32 << (31 - (0x33 - 0x21)));
        let supported = SupportedPidSet::from_banks([bank0, bank1, 0, 0]);

        let plan = build_capture_plan(
            LivePreset::BoostFuel,
            TransportProfile::StnAscii,
            None,
            Some(&supported),
            Some(&pack),
        );
        assert_eq!(plan.active_bus, CanBus::HsCan500k);
        assert_eq!(plan.oem_signals.len(), 1);
        assert_eq!(plan.oem_signals[0].id, "boost_act");

        // Plain ELM327 cannot reach MS-CAN Charging signal -> falls back to HS-CAN with note.
        let elm_plan = build_capture_plan(
            LivePreset::Charging,
            TransportProfile::Elm327Ascii,
            Some(CanBus::MsCan125k),
            None,
            Some(&pack),
        );
        assert_eq!(elm_plan.active_bus, CanBus::HsCan500k);
        assert_eq!(elm_plan.oem_signals.len(), 0);
        assert_eq!(elm_plan.skipped_oem_signals.len(), 1);
        assert!(elm_plan.notes.iter().any(|n| n.contains("MS-CAN")));
        Ok(())
    }

    #[test]
    fn guided_phase_evaluates_koeo_parity_then_advances_to_drive_cues() {
        let mut values = BTreeMap::new();
        values.insert(Mode01Pid::EngineRpm.canonical_name().to_owned(), 0.0);
        values.insert(Mode01Pid::IntakeMapKpa.canonical_name().to_owned(), 100.0);
        values.insert(
            Mode01Pid::BarometricPressureKpa.canonical_name().to_owned(),
            101.0,
        );
        let koeo_frame = LiveSampleFrame {
            timestamp_ms: 2_000,
            values: values.clone(),
        };
        let phase = evaluate_guided_phase(LivePreset::BoostFuel, &koeo_frame);
        assert!(matches!(
            phase,
            GuidedCapturePhase::KoeoParity(ref r)
                if r.remaining_ms == 3_000 && r.engine_off && r.map_baro_ok == Some(true)
        ));

        let drive_frame = LiveSampleFrame {
            timestamp_ms: 12_000,
            values,
        };
        let drive_phase = evaluate_guided_phase(LivePreset::BoostFuel, &drive_frame);
        assert!(matches!(
            drive_phase,
            GuidedCapturePhase::DriveCue { step_index: 0, .. }
        ));
    }

    struct TwoPidMockTransport;

    impl ObdTransport for TwoPidMockTransport {
        fn request_payload(
            &mut self,
            _tx_id: u32,
            _rx_id: u32,
            payload: &[u8],
            _timeout: Duration,
        ) -> Result<Vec<u8>, ObdError> {
            let pid = payload.get(1).copied().unwrap_or(0x0C);
            if pid == 0x00 {
                // Only Coolant (0x05) and RPM (0x0C) supported; no bank 0x20.
                let mask: u32 = (1_u32 << (31 - (0x05 - 1))) | (1_u32 << (31 - (0x0C - 1)));
                let [b0, b1, b2, b3] = mask.to_be_bytes();
                return Ok(vec![0x41, 0x00, b0, b1, b2, b3]);
            }
            if pid == 0x05 || pid == 0x0C {
                return Ok(vec![0x41, pid, 0x0B, 0xB8]);
            }
            Err(ObdError::Timeout {
                operation: "unsupported pid",
            })
        }
    }

    #[test]
    fn poll_rate_benchmark_measures_all_four_channel_tiers() -> Result<(), ObdError> {
        let report = run_poll_rate_benchmark(
            &mut TwoPidMockTransport,
            "replay",
            CanBus::HsCan500k,
            2,
            Duration::from_millis(50),
        )?;
        assert_eq!(report.tiers.len(), 4);
        assert_eq!(report.tiers[0].channel_count, 4);
        assert_eq!(report.tiers[0].pids_ok, 8);
        assert_eq!(report.tiers[3].channel_count, 16);
        assert_eq!(report.tiers[3].pids_ok, 32);
        assert!(report.tiers[3].pids_per_sec > 0.0);
        Ok(())
    }
}
