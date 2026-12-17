//! Deterministic Top-12 DTC causal frame-window predicates and sensor recipe catalog.

use serde::{Deserialize, Serialize};

use super::{DtcScope, DtcSubsystem, ParsedDtc, parse_dtc};
use crate::analysis::{SessionAnalysis, is_closed_loop_frame};
use crate::channel::ChannelValues;
use crate::frame::FrameIndex;
use crate::session::Session;

const SYNTHETIC_TOTAL_TRIM_ID: &str = "total_trim";
const WINDOW_PAD_MS: u32 = 2_000;
const WINDOW_MERGE_GAP_MS: u32 = 3_000;

// Single-source-of-truth sensor alias lists shared by recipe matching and predicates.
const ALIAS_TOTAL_TRIM: &[&str] = &[SYNTHETIC_TOTAL_TRIM_ID];
const ALIAS_STFT: &[&str] = &[
    "stft_b1",
    "stft",
    "short term fuel trim",
    "short_term_fuel_trim",
    "stft1",
];
const ALIAS_LTFT: &[&str] = &[
    "ltft_b1",
    "ltft",
    "long term fuel trim",
    "long_term_fuel_trim",
    "ltft1",
];
const ALIAS_RPM: &[&str] = &["rpm", "engine rpm", "engine_rpm", "engine speed"];
const ALIAS_MAP: &[&str] = &[
    "map",
    "intake_map",
    "intake map",
    "manifold absolute pressure",
];
const ALIAS_MAF: &[&str] = &["maf", "mass air flow", "mass_air_flow"];
const ALIAS_BARO: &[&str] = &["baro", "barometric"];
const ALIAS_TARGET_BOOST: &[&str] = &[
    "target boost",
    "boost target",
    "boost_target",
    "desired map",
];
const ALIAS_TPS: &[&str] = &[
    "throttle position",
    "throttle_position",
    "tps",
    "absolute throttle",
];
const ALIAS_TPS_A: &[&str] = &["tps_a", "tps1", "throttle position a", "throttle sensor a"];
const ALIAS_TPS_B: &[&str] = &["tps_b", "tps2", "throttle position b", "throttle sensor b"];
const ALIAS_APP: &[&str] = &["app", "pedal", "accelerator"];
const ALIAS_MISFIRE: &[&str] = &["misfire", "misfire_count", "misfire count", "cyl_misfire"];
const ALIAS_TIMING: &[&str] = &["timing", "spark", "ignition"];
const ALIAS_O2_DOWN: &[&str] = &[
    "o2_b1s2",
    "o2s2",
    "downstream o2",
    "bank 1 sensor 2",
    "o2 b1s2",
];
const ALIAS_O2_UP: &[&str] = &[
    "o2_b1s1",
    "o2s1",
    "upstream o2",
    "bank 1 sensor 1",
    "o2 b1s1",
    "lambda",
];
const ALIAS_ECT: &[&str] = &["ect", "coolant", "engine coolant"];
const ALIAS_VSS: &[&str] = &["vss", "vehicle speed", "vehicle_speed", "speed"];
const ALIAS_IAT: &[&str] = &["iat", "intake air temp"];
const ALIAS_EVAP_PURGE: &[&str] = &["evap", "purge", "evap_purge", "evap purge"];
const ALIAS_FTP: &[&str] = &["ftp", "vapor pressure", "tank pressure", "evap pressure"];
const ALIAS_VOLTAGE: &[&str] = &[
    "voltage",
    "battery",
    "vpwr",
    "module voltage",
    "control module voltage",
];
const ALIAS_FRP: &[&str] = &["frp", "fuel rail", "rail pressure", "fuel_rail_pressure"];

type SensorSlot = (&'static str, &'static [&'static str]);

const SENSORS_FUEL_TRIM: &[SensorSlot] = &[
    ("Total Fuel Trim", ALIAS_TOTAL_TRIM),
    ("Short-Term Fuel Trim", ALIAS_STFT),
    ("Long-Term Fuel Trim", ALIAS_LTFT),
    ("Engine Speed", ALIAS_RPM),
    ("Intake Manifold Pressure", ALIAS_MAP),
    ("Mass Airflow", ALIAS_MAF),
];
const SENSORS_MISFIRE: &[SensorSlot] = &[
    ("Misfire Counter", ALIAS_MISFIRE),
    ("Engine Speed", ALIAS_RPM),
    ("Throttle Position", ALIAS_TPS),
    ("Short-Term Fuel Trim", ALIAS_STFT),
    ("Ignition Timing Advance", ALIAS_TIMING),
];
const SENSORS_CATALYST: &[SensorSlot] = &[
    ("Downstream Oxygen Sensor", ALIAS_O2_DOWN),
    ("Upstream Oxygen Sensor", ALIAS_O2_UP),
    ("Engine Coolant Temperature", ALIAS_ECT),
    ("Engine Speed", ALIAS_RPM),
];
const SENSORS_UNDERBOOST: &[SensorSlot] = &[
    ("Intake Manifold Pressure", ALIAS_MAP),
    ("Barometric Pressure", ALIAS_BARO),
    ("Target Boost Pressure", ALIAS_TARGET_BOOST),
    ("Throttle Position", ALIAS_TPS),
    ("Engine Speed", ALIAS_RPM),
];
const SENSORS_THERMOSTAT: &[SensorSlot] = &[
    ("Engine Coolant Temperature", ALIAS_ECT),
    ("Vehicle Speed", ALIAS_VSS),
    ("Engine Speed", ALIAS_RPM),
    ("Intake Air Temperature", ALIAS_IAT),
];
const SENSORS_EVAP: &[SensorSlot] = &[
    ("Evaporative Purge Duty", ALIAS_EVAP_PURGE),
    ("Fuel Tank Vapor Pressure", ALIAS_FTP),
    ("Total Fuel Trim", ALIAS_TOTAL_TRIM),
    ("Engine Speed", ALIAS_RPM),
];
const SENSORS_MAF_MAP: &[SensorSlot] = &[
    ("Intake Manifold Pressure", ALIAS_MAP),
    ("Barometric Pressure", ALIAS_BARO),
    ("Mass Airflow", ALIAS_MAF),
    ("Engine Speed", ALIAS_RPM),
    ("Throttle Position", ALIAS_TPS),
];
const SENSORS_VOLTAGE: &[SensorSlot] = &[
    ("Battery / Control Module Voltage", ALIAS_VOLTAGE),
    ("Engine Speed", ALIAS_RPM),
];
const SENSORS_THROTTLE_CORR: &[SensorSlot] = &[
    ("Throttle Sensor A", ALIAS_TPS_A),
    ("Throttle Sensor B", ALIAS_TPS_B),
    ("Accelerator Pedal Position", ALIAS_APP),
    ("Engine Speed", ALIAS_RPM),
];
const SENSORS_FUEL_RAIL: &[SensorSlot] = &[
    ("Fuel Rail Pressure", ALIAS_FRP),
    ("Short-Term Fuel Trim", ALIAS_STFT),
    ("Intake Manifold Pressure", ALIAS_MAP),
    ("Engine Speed", ALIAS_RPM),
];

/// One causal frame window matched by a deterministic DTC predicate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DtcWindow {
    /// Inclusive zero-based start frame including `2s` lead-in padding.
    pub start_frame: usize,
    /// Inclusive zero-based end frame including `2s` recovery padding.
    pub end_frame: usize,
    /// Start timestamp in seconds.
    pub start_s: f64,
    /// End timestamp in seconds.
    pub end_s: f64,
    /// Short metric summary such as `"Peak +18.4% total trim"`.
    pub peak_summary: String,
    /// Plain-language sub-pattern tag such as `"Idle vacuum leak pattern"`.
    pub pattern_note: String,
}

/// Complete Code-to-Graph evaluation for a DTC against a [`Session`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DtcEvaluation {
    /// Parsed SAE J2012 / UDS metadata.
    pub parsed: ParsedDtc,
    /// Owner-facing Plain English title with zero abbreviations.
    pub title_plain: String,
    /// Shop-technician title.
    pub title_technical: String,
    /// Owner-facing Plain English explanation with zero abbreviations.
    pub explanation_plain: String,
    /// Shop-technician explanation.
    pub explanation_technical: String,
    /// Deterministic predicate rule evaluated on this recording.
    pub predicate_rule: String,
    /// Optional note explaining OEM-specific or subsystem-fallback behavior.
    pub oem_context_note: Option<String>,
    /// Channel IDs matched in this session for automatic waveform selection.
    pub matched_channel_ids: Vec<String>,
    /// Recipe sensor names not recorded in this session.
    pub missing_sensors: Vec<String>,
    /// Causal frame windows merged and padded by `2s` on each side.
    pub windows: Vec<DtcWindow>,
}

#[derive(Debug, Clone, Copy)]
enum RecipeKind {
    Lean,
    Rich,
    Misfire,
    Catalyst,
    Underboost,
    Thermostat,
    EvapLeak,
    MafMapRange,
    VoltageLow,
    ThrottleCorrelation,
    FuelRailLow,
    SubsystemFallback,
}

struct RecipeSpec {
    kind: RecipeKind,
    title_plain: &'static str,
    title_technical: &'static str,
    explanation_plain: &'static str,
    explanation_technical: &'static str,
    predicate_rule: &'static str,
    sensors: &'static [SensorSlot],
}

#[expect(
    clippy::too_many_lines,
    reason = "single flat table mapping generic OBD-II codes to their MIT-safe diagnostic recipes"
)]
fn lookup_recipe(parsed: &ParsedDtc) -> RecipeSpec {
    match parsed.base_code.as_str() {
        "P0171" | "P0174" => RecipeSpec {
            kind: RecipeKind::Lean,
            title_plain: "Engine running too lean (too much air or too little fuel)",
            title_technical: "System Too Lean (Bank 1 / Bank 2)",
            explanation_plain: "The engine computer is adding a large amount of extra fuel to balance extra unmeasured air entering the engine or weak fuel delivery.",
            explanation_technical: "Closed-loop fuel control is compensating for a lean mixture via sustained positive STFT + LTFT correction.",
            predicate_rule: "Closed-loop frames where Total Fuel Trim >= +15.0% for >= 2.0s",
            sensors: SENSORS_FUEL_TRIM,
        },
        "P0172" | "P0175" => RecipeSpec {
            kind: RecipeKind::Rich,
            title_plain: "Engine running too rich (too much fuel or too little air)",
            title_technical: "System Too Rich (Bank 1 / Bank 2)",
            explanation_plain: "The engine computer is pulling back fuel because the mixture has excess fuel, such as a leaking injector, stuck purge valve, or biased airflow sensor.",
            explanation_technical: "Closed-loop fuel control is compensating for a rich mixture via sustained negative STFT + LTFT correction.",
            predicate_rule: "Closed-loop frames where Total Fuel Trim <= -15.0% for >= 2.0s",
            sensors: SENSORS_FUEL_TRIM,
        },
        "P0300" | "P0301" | "P0302" | "P0303" | "P0304" | "P0305" | "P0306" | "P0307" | "P0308" => {
            RecipeSpec {
                kind: RecipeKind::Misfire,
                title_plain: "Engine cylinder misfire detected",
                title_technical: "Random / Multiple or Cylinder-Specific Misfire Detected",
                explanation_plain: "One or more cylinders failed to burn air and fuel smoothly, causing rough running or sudden drops in engine speed.",
                explanation_technical: "Crankshaft speed deceleration or misfire counter increments exceeded threshold.",
                predicate_rule: "Misfire counter increments, or steady-throttle RPM drop spikes >= 120 RPM",
                sensors: SENSORS_MISFIRE,
            }
        }
        "P0420" | "P0430" => RecipeSpec {
            kind: RecipeKind::Catalyst,
            title_plain: "Catalytic converter efficiency below target",
            title_technical: "Catalyst System Efficiency Below Threshold",
            explanation_plain: "The rear exhaust oxygen sensor is swinging up and down like the front sensor instead of staying steady, showing reduced catalytic converter oxygen storage.",
            explanation_technical: "Warm steady-cruise downstream O2 voltage swings >= 0.35 V mirroring upstream O2 switching.",
            predicate_rule: "Warm steady cruise where downstream O2 peak-to-peak swing >= 0.35 V",
            sensors: SENSORS_CATALYST,
        },
        "P0299" => RecipeSpec {
            kind: RecipeKind::Underboost,
            title_plain: "Turbocharger or supercharger boost pressure lower than expected",
            title_technical: "Turbocharger / Supercharger Underboost Condition",
            explanation_plain: "Under strong acceleration, intake air pressure did not build as high as expected, pointing to a boost leak, stuck wastegate, or weak turbocharger control.",
            explanation_technical: "Sustained high-load manifold gauge pressure (MAP - Baro) lagged expected boost target.",
            predicate_rule: "High throttle/load (RPM >= 2000) where MAP - Baro lags boost threshold for >= 1.5s",
            sensors: SENSORS_UNDERBOOST,
        },
        "P0128" => RecipeSpec {
            kind: RecipeKind::Thermostat,
            title_plain: "Engine coolant stayed cooler than normal operating temperature",
            title_technical: "Coolant Thermostat Below Regulating Temperature",
            explanation_plain: "The engine did not warm up to normal operating temperature or cooled down while cruising, which commonly points to a thermostat stuck open.",
            explanation_technical: "ECT remained below 80 C after extended runtime or dropped >= 6 C under cruise airflow.",
            predicate_rule: "ECT < 80 C after > 300s runtime, or >= 6 C coolant drop while cruising",
            sensors: SENSORS_THERMOSTAT,
        },
        "P0455" | "P0456" => RecipeSpec {
            kind: RecipeKind::EvapLeak,
            title_plain: "Fuel vapor containment system leak detected",
            title_technical: "EVAP Emission System Leak Detected (Gross / Very Small)",
            explanation_plain: "The fuel tank vapor system did not hold vacuum properly during a purge or seal test, such as a loose fuel cap, cracked hose, or leaking valve.",
            explanation_technical: "Fuel tank vapor pressure failed to pull vacuum or decayed rapidly during EVAP purge.",
            predicate_rule: "EVAP purge active with flat vapor pressure or rapid vacuum decay",
            sensors: SENSORS_EVAP,
        },
        "P0101" | "P0106" => RecipeSpec {
            kind: RecipeKind::MafMapRange,
            title_plain: "Intake airflow or pressure sensor reading out of expected range",
            title_technical: "MAF / MAP Circuit Range and Performance",
            explanation_plain: "The intake pressure or airflow sensor disagreed with outside air pressure before starting or stayed flat while engine speed changed.",
            explanation_technical: "KOEO |MAP - Baro| > 10 kPa or flatlined MAF/MAP signal across RPM transitions.",
            predicate_rule: "KOEO |MAP - Baro| > 10 kPa, or sensor flatlined across >= 600 RPM change",
            sensors: SENSORS_MAF_MAP,
        },
        "P0562" => RecipeSpec {
            kind: RecipeKind::VoltageLow,
            title_plain: "Vehicle electrical system voltage dropped too low while running",
            title_technical: "System Voltage Low",
            explanation_plain: "Battery and charging voltage dropped below normal running levels while the engine was running, pointing to a weak alternator, belt slip, or poor ground.",
            explanation_technical: "Control module / battery voltage fell below 12.4 V with engine speed > 500 RPM.",
            predicate_rule: "Voltage < 12.4 V while RPM > 500 for >= 1.0s",
            sensors: SENSORS_VOLTAGE,
        },
        "P2135" => RecipeSpec {
            kind: RecipeKind::ThrottleCorrelation,
            title_plain: "Dual throttle position sensors disagreed with each other",
            title_technical: "Throttle / Pedal Position Sensor A/B Voltage Correlation",
            explanation_plain: "The two redundant throttle sensors reported different positions at the same time, which can trigger reduced engine power safety mode.",
            explanation_technical: "Throttle sensor track A and track B diverged by more than 5.0%.",
            predicate_rule: "|Throttle Sensor A - Throttle Sensor B| > 5.0%",
            sensors: SENSORS_THROTTLE_CORR,
        },
        "P0087" => RecipeSpec {
            kind: RecipeKind::FuelRailLow,
            title_plain: "Fuel rail pressure dropped too low under load",
            title_technical: "Fuel Rail / System Pressure Too Low",
            explanation_plain: "Fuel pressure feeding the injectors sagged while the engine was asking for power, while the computer tried to add extra fuel to compensate.",
            explanation_technical: "Fuel rail pressure sagged under load while STFT rose above +10%.",
            predicate_rule: "Fuel rail pressure sag under load (>= 25% below baseline) while STFT > +10%",
            sensors: SENSORS_FUEL_RAIL,
        },
        _ => RecipeSpec {
            kind: RecipeKind::SubsystemFallback,
            title_plain: "Subsystem diagnostic channel view",
            title_technical: "Generic / OEM Subsystem Fallback",
            explanation_plain: "Showing the primary sensors for this vehicle subsystem so you can inspect the recording directly.",
            explanation_technical: "No embedded causal predicate for this specific code; displaying subsystem diagnostic channels.",
            predicate_rule: "Subsystem channel auto-selection (no code-specific frame predicate)",
            sensors: fallback_sensors_for_subsystem(parsed.subsystem),
        },
    }
}

const fn fallback_sensors_for_subsystem(subsystem: DtcSubsystem) -> &'static [SensorSlot] {
    match subsystem {
        DtcSubsystem::FuelAndAirMetering => SENSORS_FUEL_TRIM,
        DtcSubsystem::IgnitionAndMisfire => SENSORS_MISFIRE,
        DtcSubsystem::AuxiliaryEmission => SENSORS_EVAP,
        DtcSubsystem::VehicleSpeedAndIdle | DtcSubsystem::ComputerAndOutput => SENSORS_VOLTAGE,
        _ => SENSORS_MAF_MAP,
    }
}

/// Evaluates any valid 5-character OBD-II or 7-character UDS DTC against `session` and `analysis`.
///
/// Returns `None` if `raw_code` is not a syntactically valid SAE J2012 / UDS trouble code.
#[must_use]
pub fn evaluate_dtc(
    session: &Session,
    analysis: &SessionAnalysis,
    raw_code: &str,
) -> Option<DtcEvaluation> {
    let parsed = parse_dtc(raw_code)?;
    let recipe = lookup_recipe(&parsed);

    let mut matched_channel_ids = Vec::new();
    let mut missing_sensors = Vec::new();
    let has_total_trim = find_channel_id(session, ALIAS_STFT).is_some()
        && find_channel_id(session, ALIAS_LTFT).is_some();

    for (display_name, aliases) in recipe.sensors {
        if aliases.contains(&SYNTHETIC_TOTAL_TRIM_ID) {
            if has_total_trim {
                push_unique(&mut matched_channel_ids, SYNTHETIC_TOTAL_TRIM_ID.to_owned());
            } else {
                missing_sensors.push((*display_name).to_owned());
            }
            continue;
        }
        if let Some(ch_id) = find_channel_id(session, aliases) {
            push_unique(&mut matched_channel_ids, ch_id);
        } else {
            missing_sensors.push((*display_name).to_owned());
        }
    }

    let raw_hits = match recipe.kind {
        RecipeKind::Lean => eval_fuel_trim(session, true),
        RecipeKind::Rich => eval_fuel_trim(session, false),
        RecipeKind::Misfire => eval_misfire(session),
        RecipeKind::Catalyst => eval_catalyst(session),
        RecipeKind::Underboost => eval_underboost(session, analysis),
        RecipeKind::Thermostat => eval_thermostat(session),
        RecipeKind::EvapLeak => eval_evap(session),
        RecipeKind::MafMapRange => eval_maf_map(session, analysis),
        RecipeKind::VoltageLow => eval_voltage_low(session),
        RecipeKind::ThrottleCorrelation => eval_throttle_correlation(session),
        RecipeKind::FuelRailLow => eval_fuel_rail_low(session),
        RecipeKind::SubsystemFallback => Vec::new(),
    };

    let windows = merge_and_pad_windows(session, &raw_hits);

    let oem_context_note = if parsed.scope == DtcScope::OemSpecific {
        Some(format!(
            "{} is a manufacturer-specific {} code ({}). Exact definitions vary by vehicle make and model; showing {} channels automatically.",
            parsed.canonical,
            parsed.domain_label.to_ascii_lowercase(),
            parsed.subsystem_label,
            parsed.subsystem_label
        ))
    } else if matches!(recipe.kind, RecipeKind::SubsystemFallback) {
        Some(format!(
            "{} is a valid {} code in {}. No built-in frame predicate exists yet; showing {} channels automatically.",
            parsed.canonical,
            parsed.scope_label.to_ascii_lowercase(),
            parsed.subsystem_label,
            parsed.subsystem_label
        ))
    } else {
        None
    };

    let mut title_plain = recipe.title_plain.to_owned();
    let mut title_technical = recipe.title_technical.to_owned();
    if let Some(ftb_label) = parsed.failure_type_label {
        use core::fmt::Write;
        let _ = write!(&mut title_plain, " ({ftb_label})");
        let _ = write!(&mut title_technical, " ({ftb_label})");
    }

    Some(DtcEvaluation {
        parsed,
        title_plain,
        title_technical,
        explanation_plain: recipe.explanation_plain.to_owned(),
        explanation_technical: recipe.explanation_technical.to_owned(),
        predicate_rule: recipe.predicate_rule.to_owned(),
        oem_context_note,
        matched_channel_ids,
        missing_sensors,
        windows,
    })
}

struct RawHit {
    start_frame: usize,
    end_frame: usize,
    peak_summary: String,
    pattern_note: String,
}

fn eval_fuel_trim(session: &Session, lean: bool) -> Vec<RawHit> {
    let total = extract_total_trim(session);
    if total.is_empty() {
        return Vec::new();
    }
    let rpm = find_series(session, ALIAS_RPM);
    let mut flags = vec![false; session.frame_count()];
    for (i, flag) in flags.iter_mut().enumerate() {
        if !is_closed_loop_frame(session, FrameIndex::new(i)) {
            continue;
        }
        if let Some(val) = total.get(i).copied().flatten() {
            *flag = if lean { val >= 15.0 } else { val <= -15.0 };
        }
    }
    collect_sustained_runs(session, &flags, 2_000, |s, e| {
        let mut peak = 0.0_f64;
        let mut rpm_sum = 0.0_f64;
        let mut rpm_n = 0usize;
        for i in s..=e {
            if let Some(v) = total.get(i).copied().flatten()
                && v.abs() > peak.abs()
            {
                peak = v;
            }
            if let Some(r) = rpm.get(i).copied().flatten() {
                rpm_sum += r;
                rpm_n += 1;
            }
        }
        let mean_rpm = if rpm_n > 0 {
            rpm_sum / f64::from(u32::try_from(rpm_n).unwrap_or(1))
        } else {
            0.0
        };
        let pattern = if lean {
            if mean_rpm > 0.0 && mean_rpm < 1_100.0 {
                "Idle vacuum leak pattern (elevated trim at low RPM)"
            } else {
                "Under-load fuel delivery or airflow bias pattern"
            }
        } else {
            "Sustained negative fuel correction (rich mixture)"
        };
        (format!("Peak {peak:+.1}% total trim"), pattern.to_owned())
    })
}

fn eval_misfire(session: &Session) -> Vec<RawHit> {
    let n = session.frame_count();
    let misfire = find_series(session, ALIAS_MISFIRE);
    if misfire.iter().any(Option::is_some) {
        let mut flags = vec![false; n];
        let mut prev: Option<f64> = None;
        for (i, flag) in flags.iter_mut().enumerate() {
            if let Some(cur) = misfire.get(i).copied().flatten() {
                if let Some(p) = prev
                    && cur > p
                {
                    *flag = true;
                }
                prev = Some(cur);
            }
        }
        return collect_sustained_runs(session, &flags, 0, |s, e| {
            let max_cnt = (s..=e)
                .filter_map(|i| misfire.get(i).copied().flatten())
                .fold(0.0_f64, f64::max);
            (
                format!("Misfire count reached {max_cnt:.0}"),
                "Direct misfire counter increments".to_owned(),
            )
        });
    }

    let rpm = find_series(session, ALIAS_RPM);
    let tps = find_series(session, ALIAS_TPS);
    let mut flags = vec![false; n];
    for (i, flag) in flags.iter_mut().enumerate().skip(1) {
        let (Some(prev_r), Some(cur_r)) = (
            rpm.get(i - 1).copied().flatten(),
            rpm.get(i).copied().flatten(),
        ) else {
            continue;
        };
        let steady_tps = match (
            tps.get(i - 1).copied().flatten(),
            tps.get(i).copied().flatten(),
        ) {
            (Some(a), Some(b)) => (a - b).abs() <= 3.0,
            _ => true,
        };
        if prev_r > 600.0 && (prev_r - cur_r) >= 120.0 && steady_tps {
            *flag = true;
        }
    }
    collect_sustained_runs(session, &flags, 0, |s, e| {
        let mut max_drop = 0.0_f64;
        for i in s.max(1)..=e {
            if let (Some(a), Some(b)) = (
                rpm.get(i - 1).copied().flatten(),
                rpm.get(i).copied().flatten(),
            ) {
                max_drop = max_drop.max(a - b);
            }
        }
        (
            format!("Sudden {max_drop:.0} RPM drop"),
            "Steady-throttle RPM drop signature (no misfire counter PID)".to_owned(),
        )
    })
}

fn eval_catalyst(session: &Session) -> Vec<RawHit> {
    let n = session.frame_count();
    let o2_down = find_series(session, ALIAS_O2_DOWN);
    if !o2_down.iter().any(Option::is_some) {
        return Vec::new();
    }
    let ect = find_series(session, ALIAS_ECT);
    let rpm = find_series(session, ALIAS_RPM);

    let mut flags = vec![false; n];
    for (i, flag) in flags.iter_mut().enumerate() {
        let warm = ect.get(i).copied().flatten().is_none_or(|c| c >= 70.0);
        let cruise = rpm
            .get(i)
            .copied()
            .flatten()
            .is_none_or(|r| (1_200.0..=3_500.0).contains(&r));
        if !warm || !cruise {
            continue;
        }
        let lo = i.saturating_sub(2);
        let hi = (i + 2).min(n.saturating_sub(1));
        let mut min_v = f64::INFINITY;
        let mut max_v = f64::NEG_INFINITY;
        for j in lo..=hi {
            if let Some(v) = o2_down.get(j).copied().flatten() {
                min_v = min_v.min(v);
                max_v = max_v.max(v);
            }
        }
        if min_v.is_finite() && (max_v - min_v) >= 0.35 {
            *flag = true;
        }
    }

    collect_sustained_runs(session, &flags, 1_500, |s, e| {
        let mut min_v = f64::INFINITY;
        let mut max_v = f64::NEG_INFINITY;
        for i in s..=e {
            if let Some(v) = o2_down.get(i).copied().flatten() {
                min_v = min_v.min(v);
                max_v = max_v.max(v);
            }
        }
        let swing = if min_v.is_finite() {
            max_v - min_v
        } else {
            0.0
        };
        (
            format!("Downstream O2 swing {swing:.2} V"),
            "Downstream sensor mirroring upstream switching under warm cruise".to_owned(),
        )
    })
}

fn eval_underboost(session: &Session, analysis: &SessionAnalysis) -> Vec<RawHit> {
    let n = session.frame_count();
    let map = find_series(session, ALIAS_MAP);
    if !map.iter().any(Option::is_some) {
        return Vec::new();
    }
    let baro_series = find_series(session, ALIAS_BARO);
    let fallback_baro = analysis
        .koeo_map_baro
        .as_ref()
        .map_or(101.3, |k| k.reference_mean);
    let target_boost = find_series(session, ALIAS_TARGET_BOOST);
    let tps = find_series(session, ALIAS_TPS);
    let rpm = find_series(session, ALIAS_RPM);

    let mut flags = vec![false; n];
    for (i, flag) in flags.iter_mut().enumerate() {
        let Some(map_kpa) = map.get(i).copied().flatten() else {
            continue;
        };
        let rpm_val = rpm.get(i).copied().flatten().unwrap_or(0.0);
        let tps_val = tps.get(i).copied().flatten().unwrap_or(0.0);
        if rpm_val < 2_000.0 || tps_val < 65.0 {
            continue;
        }
        let baro_kpa = baro_series
            .get(i)
            .copied()
            .flatten()
            .unwrap_or(fallback_baro);
        let gauge = map_kpa - baro_kpa;
        *flag = if let Some(tgt) = target_boost.get(i).copied().flatten() {
            map_kpa + 20.0 < tgt
        } else {
            gauge < 15.0
        };
    }

    collect_sustained_runs(session, &flags, 1_500, |s, e| {
        let mut min_gauge = f64::INFINITY;
        for i in s..=e {
            if let Some(m) = map.get(i).copied().flatten() {
                let b = baro_series
                    .get(i)
                    .copied()
                    .flatten()
                    .unwrap_or(fallback_baro);
                min_gauge = min_gauge.min(m - b);
            }
        }
        let g = if min_gauge.is_finite() {
            min_gauge
        } else {
            0.0
        };
        (
            format!("Gauge pressure {g:+.1} kPa under load"),
            "High throttle demand with boost below expected target".to_owned(),
        )
    })
}

fn eval_thermostat(session: &Session) -> Vec<RawHit> {
    let ect = find_series(session, ALIAS_ECT);
    if !ect.iter().any(Option::is_some) {
        return Vec::new();
    }
    let rpm = find_series(session, ALIAS_RPM);
    let vss = find_series(session, ALIAS_VSS);

    let mut max_ect_seen = f64::NEG_INFINITY;
    let mut flags = vec![false; session.frame_count()];
    for (i, flag) in flags.iter_mut().enumerate() {
        let Some(c) = ect.get(i).copied().flatten() else {
            continue;
        };
        let ts_ms = session.timestamp_ms(FrameIndex::new(i)).unwrap_or(0);
        let cruising = vss.get(i).copied().flatten().is_some_and(|v| v >= 60.0)
            || rpm.get(i).copied().flatten().is_some_and(|r| r >= 2_000.0);
        if (ts_ms >= 300_000 && c < 80.0)
            || (cruising && max_ect_seen >= 75.0 && (max_ect_seen - c) >= 6.0)
        {
            *flag = true;
        }
        if c > max_ect_seen {
            max_ect_seen = c;
        }
    }

    collect_sustained_runs(session, &flags, 1_500, |s, e| {
        let min_c = (s..=e)
            .filter_map(|i| ect.get(i).copied().flatten())
            .fold(f64::INFINITY, f64::min);
        let display = if min_c.is_finite() { min_c } else { 0.0 };
        (
            format!("Coolant dropped to {display:.1} C"),
            "Coolant below regulating temperature or cooling under cruise airflow".to_owned(),
        )
    })
}

fn eval_evap(session: &Session) -> Vec<RawHit> {
    let purge = find_series(session, ALIAS_EVAP_PURGE);
    let ftp = find_series(session, ALIAS_FTP);
    if !purge.iter().any(Option::is_some) || !ftp.iter().any(Option::is_some) {
        return Vec::new();
    }
    let mut flags = vec![false; session.frame_count()];
    for (i, flag) in flags.iter_mut().enumerate() {
        if let (Some(p), Some(v)) = (
            purge.get(i).copied().flatten(),
            ftp.get(i).copied().flatten(),
        ) && p >= 20.0
            && v.abs() <= 0.15
        {
            *flag = true;
        }
    }
    collect_sustained_runs(session, &flags, 1_500, |s, e| {
        let max_p = (s..=e)
            .filter_map(|i| purge.get(i).copied().flatten())
            .fold(0.0_f64, f64::max);
        (
            format!("Purge {max_p:.0}% with no tank vacuum"),
            "Vapor pressure failed to pull vacuum during active purge".to_owned(),
        )
    })
}

fn eval_maf_map(session: &Session, analysis: &SessionAnalysis) -> Vec<RawHit> {
    let mut hits = Vec::new();
    if let Some(koeo) = &analysis.koeo_map_baro
        && koeo.abs_delta > 10.0
    {
        hits.push(RawHit {
            start_frame: 0,
            end_frame: koeo.sample_count.saturating_sub(1),
            peak_summary: format!("KOEO MAP/Baro delta {:.1} kPa", koeo.abs_delta),
            pattern_note: "Intake pressure disagreed with barometric pressure before cranking"
                .to_owned(),
        });
    }
    let n = session.frame_count();
    let rpm = find_series(session, ALIAS_RPM);
    let maf = find_series(session, ALIAS_MAF);
    if maf.iter().any(Option::is_some) && n >= 4 {
        let mut flags = vec![false; n];
        for (i, flag) in flags.iter_mut().enumerate().skip(3) {
            let r_lo = (i - 3..=i)
                .filter_map(|j| rpm.get(j).copied().flatten())
                .fold(f64::INFINITY, f64::min);
            let r_hi = (i - 3..=i)
                .filter_map(|j| rpm.get(j).copied().flatten())
                .fold(f64::NEG_INFINITY, f64::max);
            let m_lo = (i - 3..=i)
                .filter_map(|j| maf.get(j).copied().flatten())
                .fold(f64::INFINITY, f64::min);
            let m_hi = (i - 3..=i)
                .filter_map(|j| maf.get(j).copied().flatten())
                .fold(f64::NEG_INFINITY, f64::max);
            if r_lo.is_finite()
                && m_lo.is_finite()
                && (r_hi - r_lo) >= 600.0
                && (m_hi - m_lo) <= 0.15
            {
                *flag = true;
            }
        }
        hits.extend(collect_sustained_runs(session, &flags, 1_000, |_, _| {
            (
                "Flatlined MAF signal".to_owned(),
                "Mass airflow stayed constant across > 600 RPM change".to_owned(),
            )
        }));
    }
    hits
}

fn eval_voltage_low(session: &Session) -> Vec<RawHit> {
    let volt = find_series(session, ALIAS_VOLTAGE);
    if !volt.iter().any(Option::is_some) {
        return Vec::new();
    }
    let rpm = find_series(session, ALIAS_RPM);
    let mut flags = vec![false; session.frame_count()];
    for (i, flag) in flags.iter_mut().enumerate() {
        let r = rpm.get(i).copied().flatten().unwrap_or(0.0);
        if r > 500.0
            && let Some(v) = volt.get(i).copied().flatten()
            && v < 12.4
        {
            *flag = true;
        }
    }
    collect_sustained_runs(session, &flags, 1_000, |s, e| {
        let min_v = (s..=e)
            .filter_map(|i| volt.get(i).copied().flatten())
            .fold(f64::INFINITY, f64::min);
        let v = if min_v.is_finite() { min_v } else { 0.0 };
        (
            format!("Lowest voltage {v:.2} V"),
            "Charging voltage dropped below 12.4 V while engine running".to_owned(),
        )
    })
}

fn eval_throttle_correlation(session: &Session) -> Vec<RawHit> {
    let tps_a = find_series(session, ALIAS_TPS_A);
    let tps_b = find_series(session, ALIAS_TPS_B);
    if !tps_a.iter().any(Option::is_some) || !tps_b.iter().any(Option::is_some) {
        return Vec::new();
    }
    let mut flags = vec![false; session.frame_count()];
    for (i, flag) in flags.iter_mut().enumerate() {
        if let (Some(a), Some(b)) = (
            tps_a.get(i).copied().flatten(),
            tps_b.get(i).copied().flatten(),
        ) && (a - b).abs() > 5.0
        {
            *flag = true;
        }
    }
    collect_sustained_runs(session, &flags, 500, |s, e| {
        let mut max_div = 0.0_f64;
        for i in s..=e {
            if let (Some(a), Some(b)) = (
                tps_a.get(i).copied().flatten(),
                tps_b.get(i).copied().flatten(),
            ) {
                max_div = max_div.max((a - b).abs());
            }
        }
        (
            format!("Max divergence {max_div:.1}%"),
            "Dual throttle sensor tracks diverged beyond 5% tolerance".to_owned(),
        )
    })
}

fn eval_fuel_rail_low(session: &Session) -> Vec<RawHit> {
    let frp = find_series(session, ALIAS_FRP);
    let stft = find_series(session, ALIAS_STFT);
    if !frp.iter().any(Option::is_some) {
        return Vec::new();
    }
    let baseline = frp.iter().filter_map(|v| *v).fold(0.0_f64, f64::max);
    if baseline <= 0.0 {
        return Vec::new();
    }
    let sag_thresh = baseline * 0.75;
    let mut flags = vec![false; session.frame_count()];
    for (i, flag) in flags.iter_mut().enumerate() {
        if let Some(p) = frp.get(i).copied().flatten() {
            let trim_high = stft.get(i).copied().flatten().is_none_or(|s| s > 10.0);
            if p <= sag_thresh && trim_high {
                *flag = true;
            }
        }
    }
    collect_sustained_runs(session, &flags, 1_000, |s, e| {
        let min_p = (s..=e)
            .filter_map(|i| frp.get(i).copied().flatten())
            .fold(f64::INFINITY, f64::min);
        let p = if min_p.is_finite() { min_p } else { 0.0 };
        (
            format!("Rail pressure sagged to {p:.0} kPa"),
            "Fuel rail pressure dropped >= 25% below baseline with positive STFT".to_owned(),
        )
    })
}

fn collect_sustained_runs<F>(
    session: &Session,
    flags: &[bool],
    min_duration_ms: u32,
    describe: F,
) -> Vec<RawHit>
where
    F: Fn(usize, usize) -> (String, String),
{
    let mut hits = Vec::new();
    let mut i = 0usize;
    let n = flags.len();
    while i < n {
        if !flags[i] {
            i += 1;
            continue;
        }
        let start = i;
        while i + 1 < n && flags[i + 1] {
            i += 1;
        }
        let end = i;
        let t0 = session.timestamp_ms(FrameIndex::new(start)).unwrap_or(0);
        let t1 = session.timestamp_ms(FrameIndex::new(end)).unwrap_or(t0);
        if t1.saturating_sub(t0) >= min_duration_ms {
            let (peak_summary, pattern_note) = describe(start, end);
            hits.push(RawHit {
                start_frame: start,
                end_frame: end,
                peak_summary,
                pattern_note,
            });
        }
        i += 1;
    }
    hits
}

fn merge_and_pad_windows(session: &Session, hits: &[RawHit]) -> Vec<DtcWindow> {
    let n = session.frame_count();
    if hits.is_empty() || n == 0 {
        return Vec::new();
    }
    let last_frame = n.saturating_sub(1);
    let mut merged: Vec<DtcWindow> = Vec::new();

    for hit in hits {
        let raw_start_ms = session
            .timestamp_ms(FrameIndex::new(hit.start_frame))
            .unwrap_or(0);
        let raw_end_ms = session
            .timestamp_ms(FrameIndex::new(hit.end_frame))
            .unwrap_or(raw_start_ms);

        let pad_start_ms = raw_start_ms.saturating_sub(WINDOW_PAD_MS);
        let pad_end_ms = raw_end_ms.saturating_add(WINDOW_PAD_MS);

        let mut sf = hit.start_frame;
        while sf > 0
            && session
                .timestamp_ms(FrameIndex::new(sf - 1))
                .is_some_and(|t| t >= pad_start_ms)
        {
            sf -= 1;
        }
        let mut ef = hit.end_frame;
        while ef < last_frame
            && session
                .timestamp_ms(FrameIndex::new(ef + 1))
                .is_some_and(|t| t <= pad_end_ms)
        {
            ef += 1;
        }

        let start_s = f64::from(session.timestamp_ms(FrameIndex::new(sf)).unwrap_or(0)) / 1000.0;
        let end_s = f64::from(session.timestamp_ms(FrameIndex::new(ef)).unwrap_or(0)) / 1000.0;

        if let Some(prev) = merged.last_mut() {
            let prev_end_ms = session
                .timestamp_ms(FrameIndex::new(prev.end_frame))
                .unwrap_or(0);
            let cur_start_ms = session.timestamp_ms(FrameIndex::new(sf)).unwrap_or(0);
            if cur_start_ms <= prev_end_ms.saturating_add(WINDOW_MERGE_GAP_MS) {
                prev.end_frame = prev.end_frame.max(ef);
                prev.end_s = prev.end_s.max(end_s);
                continue;
            }
        }

        merged.push(DtcWindow {
            start_frame: sf,
            end_frame: ef,
            start_s,
            end_s,
            peak_summary: hit.peak_summary.clone(),
            pattern_note: hit.pattern_note.clone(),
        });
    }

    merged
}

fn push_unique(list: &mut Vec<String>, item: String) {
    if !list.iter().any(|existing| existing == &item) {
        list.push(item);
    }
}

fn find_channel_id(session: &Session, aliases: &[&str]) -> Option<String> {
    for ch in session.channels() {
        let id_low = ch.id().as_str().to_ascii_lowercase();
        let lbl_low = ch.label().to_ascii_lowercase();
        if aliases
            .iter()
            .any(|a| id_low == *a || lbl_low == *a || lbl_low.contains(a) || id_low.contains(a))
        {
            return Some(ch.id().as_str().to_owned());
        }
    }
    None
}

fn find_series(session: &Session, aliases: &[&str]) -> Vec<Option<f64>> {
    let Some(id) = find_channel_id(session, aliases) else {
        return Vec::new();
    };
    let Some(ch) = session.channel_by_str(&id) else {
        return Vec::new();
    };
    match ch.values() {
        ChannelValues::Numeric(vals) => vals.iter().map(|v| v.map(f64::from)).collect(),
        ChannelValues::Categorical(_) => Vec::new(),
    }
}

fn extract_total_trim(session: &Session) -> Vec<Option<f64>> {
    let stft = find_series(session, ALIAS_STFT);
    let ltft = find_series(session, ALIAS_LTFT);
    if stft.is_empty() || ltft.is_empty() {
        return Vec::new();
    }
    (0..session.frame_count())
        .map(|i| {
            match (
                stft.get(i).copied().flatten(),
                ltft.get(i).copied().flatten(),
            ) {
                (Some(s), Some(l)) => Some(s + l),
                _ => None,
            }
        })
        .collect()
}

/// One searchable generic OBD-II catalog entry for Workbench autocomplete.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DtcCatalogEntry {
    /// Canonical 5-character OBD-II code such as `"P0171"`.
    pub code: &'static str,
    /// Owner-facing Plain English title with zero abbreviations.
    pub title_plain: &'static str,
    /// Shop-technician title.
    pub title_technical: &'static str,
    /// Subsystem label such as `"Fuel and Air Metering"`.
    pub subsystem_label: &'static str,
    /// Space-separated lowercase symptom keywords for search.
    #[serde(skip_serializing)]
    pub keywords: &'static str,
}

/// Built-in MIT-safe generic OBD-II catalog for instant autocomplete search.
const GENERIC_DTC_CATALOG: &[DtcCatalogEntry] = &[
    DtcCatalogEntry {
        code: "P0171",
        title_plain: "Engine running too lean on bank 1 (too much air or too little fuel)",
        title_technical: "System Too Lean (Bank 1)",
        subsystem_label: "Fuel and Air Metering",
        keywords: "lean vacuum leak fuel trim stft ltft bank 1 intake",
    },
    DtcCatalogEntry {
        code: "P0174",
        title_plain: "Engine running too lean on bank 2 (too much air or too little fuel)",
        title_technical: "System Too Lean (Bank 2)",
        subsystem_label: "Fuel and Air Metering",
        keywords: "lean vacuum leak fuel trim stft ltft bank 2 intake",
    },
    DtcCatalogEntry {
        code: "P0172",
        title_plain: "Engine running too rich on bank 1 (too much fuel or too little air)",
        title_technical: "System Too Rich (Bank 1)",
        subsystem_label: "Fuel and Air Metering",
        keywords: "rich injector leaking fuel trim stft ltft bank 1 black smoke",
    },
    DtcCatalogEntry {
        code: "P0175",
        title_plain: "Engine running too rich on bank 2 (too much fuel or too little air)",
        title_technical: "System Too Rich (Bank 2)",
        subsystem_label: "Fuel and Air Metering",
        keywords: "rich injector leaking fuel trim stft ltft bank 2",
    },
    DtcCatalogEntry {
        code: "P0300",
        title_plain: "Random or multiple engine cylinder misfires detected",
        title_technical: "Random / Multiple Cylinder Misfire Detected",
        subsystem_label: "Ignition System or Misfire",
        keywords: "misfire rough idle hesitation shaking spark coil plug",
    },
    DtcCatalogEntry {
        code: "P0301",
        title_plain: "Cylinder 1 misfire detected",
        title_technical: "Cylinder 1 Misfire Detected",
        subsystem_label: "Ignition System or Misfire",
        keywords: "misfire cylinder 1 spark coil plug",
    },
    DtcCatalogEntry {
        code: "P0302",
        title_plain: "Cylinder 2 misfire detected",
        title_technical: "Cylinder 2 Misfire Detected",
        subsystem_label: "Ignition System or Misfire",
        keywords: "misfire cylinder 2 spark coil plug",
    },
    DtcCatalogEntry {
        code: "P0303",
        title_plain: "Cylinder 3 misfire detected",
        title_technical: "Cylinder 3 Misfire Detected",
        subsystem_label: "Ignition System or Misfire",
        keywords: "misfire cylinder 3 spark coil plug",
    },
    DtcCatalogEntry {
        code: "P0304",
        title_plain: "Cylinder 4 misfire detected",
        title_technical: "Cylinder 4 Misfire Detected",
        subsystem_label: "Ignition System or Misfire",
        keywords: "misfire cylinder 4 spark coil plug",
    },
    DtcCatalogEntry {
        code: "P0299",
        title_plain: "Turbocharger or supercharger boost pressure lower than expected",
        title_technical: "Turbocharger / Supercharger Underboost Condition",
        subsystem_label: "Fuel and Air Metering",
        keywords: "boost underboost turbo supercharger wastegate charge pipe leak power loss",
    },
    DtcCatalogEntry {
        code: "P0420",
        title_plain: "Catalytic converter efficiency below target on bank 1",
        title_technical: "Catalyst System Efficiency Below Threshold (Bank 1)",
        subsystem_label: "Auxiliary Emission Controls",
        keywords: "catalyst catalytic converter o2 oxygen sensor exhaust bank 1",
    },
    DtcCatalogEntry {
        code: "P0430",
        title_plain: "Catalytic converter efficiency below target on bank 2",
        title_technical: "Catalyst System Efficiency Below Threshold (Bank 2)",
        subsystem_label: "Auxiliary Emission Controls",
        keywords: "catalyst catalytic converter o2 oxygen sensor exhaust bank 2",
    },
    DtcCatalogEntry {
        code: "P0128",
        title_plain: "Engine coolant stayed cooler than normal operating temperature",
        title_technical: "Coolant Thermostat Below Regulating Temperature",
        subsystem_label: "Fuel and Air Metering",
        keywords: "thermostat coolant temperature ect cold warm up",
    },
    DtcCatalogEntry {
        code: "P0455",
        title_plain: "Large fuel vapor containment system leak detected",
        title_technical: "EVAP Emission System Leak Detected (Gross Leak)",
        subsystem_label: "Auxiliary Emission Controls",
        keywords: "evap fuel cap gas cap vapor purge leak",
    },
    DtcCatalogEntry {
        code: "P0456",
        title_plain: "Very small fuel vapor containment system leak detected",
        title_technical: "EVAP Emission System Leak Detected (Very Small Leak)",
        subsystem_label: "Auxiliary Emission Controls",
        keywords: "evap fuel cap gas cap vapor purge small leak",
    },
    DtcCatalogEntry {
        code: "P0101",
        title_plain: "Mass airflow sensor reading out of expected range",
        title_technical: "Mass or Volume Air Flow Circuit Range / Performance",
        subsystem_label: "Fuel and Air Metering",
        keywords: "maf mass airflow intake sensor air flow",
    },
    DtcCatalogEntry {
        code: "P0106",
        title_plain: "Intake manifold pressure sensor reading out of expected range",
        title_technical: "Manifold Absolute Pressure / Barometric Pressure Circuit Range",
        subsystem_label: "Fuel and Air Metering",
        keywords: "map baro manifold pressure sensor intake koeo",
    },
    DtcCatalogEntry {
        code: "P0562",
        title_plain: "Vehicle electrical system voltage dropped too low while running",
        title_technical: "System Voltage Low",
        subsystem_label: "Vehicle Speed Control and Idle Control System",
        keywords: "voltage battery alternator charging low power electrical",
    },
    DtcCatalogEntry {
        code: "P2135",
        title_plain: "Dual throttle position sensors disagreed with each other",
        title_technical: "Throttle / Pedal Position Sensor A/B Voltage Correlation",
        subsystem_label: "Fuel and Air Metering",
        keywords: "throttle tps pedal correlation limp mode reduced power",
    },
    DtcCatalogEntry {
        code: "P0087",
        title_plain: "Fuel rail pressure dropped too low under load",
        title_technical: "Fuel Rail / System Pressure Too Low",
        subsystem_label: "Fuel and Air Metering",
        keywords: "fuel rail pressure hpfp pump low pressure sag",
    },
];

/// Searches the built-in generic OBD-II catalog by code prefix or keyword.
///
/// Matching is case-insensitive and uses direct string scanning without regex.
#[must_use]
pub fn search_dtc_catalog(query: &str, limit: usize) -> Vec<DtcCatalogEntry> {
    if limit == 0 {
        return Vec::new();
    }
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return GENERIC_DTC_CATALOG.iter().take(limit).cloned().collect();
    }

    let mut ranked: Vec<(u8, &DtcCatalogEntry)> = Vec::new();
    for entry in GENERIC_DTC_CATALOG {
        let code_low = entry.code.to_ascii_lowercase();
        let score = if code_low == needle {
            0
        } else if code_low.starts_with(&needle) {
            1
        } else if entry.keywords.contains(&needle) {
            2
        } else if entry.title_technical.to_ascii_lowercase().contains(&needle)
            || entry.title_plain.to_ascii_lowercase().contains(&needle)
            || entry.subsystem_label.to_ascii_lowercase().contains(&needle)
        {
            3
        } else {
            continue;
        };
        ranked.push((score, entry));
    }

    ranked.sort_by_key(|(score, _)| *score);
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, entry)| entry.clone())
        .collect()
}

/// Splits a delimited trouble code list into valid codes and invalid tokens.
///
/// Accepts comma, semicolon, or whitespace delimiters, preserves input order,
/// and deduplicates valid canonical codes into `(valid_canonical_codes, invalid_tokens)`.
#[must_use]
pub fn parse_dtc_list(raw: &str) -> (Vec<String>, Vec<String>) {
    let mut valid = Vec::new();
    let mut invalid = Vec::new();
    for token in raw.split(|c: char| c == ',' || c == ';' || c.is_ascii_whitespace()) {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(parsed) = parse_dtc(trimmed) {
            push_unique(&mut valid, parsed.canonical);
        } else {
            push_unique(&mut invalid, trimmed.to_ascii_uppercase());
        }
    }
    (valid, invalid)
}

/// Relationship between two trouble codes' causal fault windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DtcCorrelationKind {
    /// Both trouble codes triggered during an overlapping time span.
    Overlapping,
    /// The primary code triggered shortly before the secondary code.
    ///
    /// Indicates a potential root cause preceding a downstream symptom.
    Preceding,
}

/// Cross-code causal window correlation between two evaluated DTCs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DtcCorrelation {
    /// Leading or first canonical DTC code.
    pub primary_code: String,
    /// Concurrent or following canonical DTC code.
    pub secondary_code: String,
    /// Whether the fault windows overlapped or occurred sequentially.
    pub kind: DtcCorrelationKind,
    /// Inclusive zero-based start frame of the combined correlated span.
    pub start_frame: usize,
    /// Inclusive zero-based end frame of the combined correlated span.
    pub end_frame: usize,
    /// Start timestamp in seconds of the correlated span.
    pub start_s: f64,
    /// End timestamp in seconds of the correlated span.
    pub end_s: f64,
    /// Non-negative lead time in seconds from `primary_code` to `secondary_code`.
    pub lead_seconds: f64,
    /// Plain English correlation summary with zero abbreviations.
    pub summary_plain: String,
    /// Shop-technician correlation summary.
    pub summary_technical: String,
}

/// Combined multi-DTC evaluation across all requested trouble codes.
///
/// Unites matched channels, missing sensors, per-code evaluations, and
/// cross-code fault-window correlations.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MultiDtcEvaluation {
    /// Individual per-code evaluations in input order.
    pub evaluations: Vec<DtcEvaluation>,
    /// Deduplicated union of matched channel IDs across all active codes.
    pub matched_channel_ids: Vec<String>,
    /// Deduplicated union of missing sensor names across all active codes.
    pub missing_sensors: Vec<String>,
    /// Detected overlapping or sequential fault-window correlations across codes.
    pub correlations: Vec<DtcCorrelation>,
}

const MAX_SEQUENTIAL_GAP_S: f64 = 15.0;

/// Evaluates multiple OBD-II or UDS trouble codes together against `session`.
///
/// Unites matched channels, detects overlapping or sequential causal fault
/// windows, and returns `None` if `codes` contains no valid trouble codes.
#[must_use]
pub fn evaluate_dtcs(
    session: &Session,
    analysis: &SessionAnalysis,
    codes: &[String],
) -> Option<MultiDtcEvaluation> {
    let mut evaluations = Vec::new();
    let mut seen_codes = Vec::new();
    let mut matched_channel_ids = Vec::new();
    let mut missing_sensors = Vec::new();

    for raw in codes {
        let Some(eval) = evaluate_dtc(session, analysis, raw) else {
            continue;
        };
        if seen_codes.iter().any(|c| c == &eval.parsed.canonical) {
            continue;
        }
        seen_codes.push(eval.parsed.canonical.clone());
        for ch in &eval.matched_channel_ids {
            push_unique(&mut matched_channel_ids, ch.clone());
        }
        for missing in &eval.missing_sensors {
            push_unique(&mut missing_sensors, missing.clone());
        }
        evaluations.push(eval);
    }

    if evaluations.is_empty() {
        return None;
    }

    let correlations = correlate_dtc_windows(&evaluations);

    Some(MultiDtcEvaluation {
        evaluations,
        matched_channel_ids,
        missing_sensors,
        correlations,
    })
}

fn correlate_dtc_windows(evaluations: &[DtcEvaluation]) -> Vec<DtcCorrelation> {
    let mut correlations = Vec::new();

    for i in 0..evaluations.len() {
        for j in (i + 1)..evaluations.len() {
            let eval_a = &evaluations[i];
            let eval_b = &evaluations[j];
            if eval_a.windows.is_empty() || eval_b.windows.is_empty() {
                continue;
            }
            if let Some(best) = best_window_correlation(eval_a, eval_b) {
                correlations.push(best);
            }
        }
    }

    correlations
}

fn best_window_correlation(
    eval_a: &DtcEvaluation,
    eval_b: &DtcEvaluation,
) -> Option<DtcCorrelation> {
    let mut best: Option<(u8, f64, DtcCorrelation)> = None;

    for wa in &eval_a.windows {
        for wb in &eval_b.windows {
            let (first_code, first_w, second_code, second_w) = if wa.start_frame <= wb.start_frame {
                (&eval_a.parsed.canonical, wa, &eval_b.parsed.canonical, wb)
            } else {
                (&eval_b.parsed.canonical, wb, &eval_a.parsed.canonical, wa)
            };

            if let Some((rank, dist, corr)) =
                classify_window_pair(first_code, first_w, second_code, second_w)
            {
                let replace = match &best {
                    None => true,
                    Some((best_rank, best_dist, _)) => {
                        rank < *best_rank || (rank == *best_rank && dist < *best_dist)
                    }
                };
                if replace {
                    best = Some((rank, dist, corr));
                }
            }
        }
    }

    best.map(|(_, _, corr)| corr)
}

fn classify_window_pair(
    first_code: &str,
    first_w: &DtcWindow,
    second_code: &str,
    second_w: &DtcWindow,
) -> Option<(u8, f64, DtcCorrelation)> {
    let overlaps =
        first_w.start_frame <= second_w.end_frame && second_w.start_frame <= first_w.end_frame;
    let gap_s = (second_w.start_s - first_w.end_s).max(0.0);
    let lead_s = (second_w.start_s - first_w.start_s).max(0.0);

    if overlaps && lead_s >= 0.5 {
        let start_frame = first_w.start_frame.min(second_w.start_frame);
        let end_frame = first_w.end_frame.max(second_w.end_frame);
        let start_s = first_w.start_s.min(second_w.start_s);
        let end_s = first_w.end_s.max(second_w.end_s);
        Some((
            0,
            lead_s,
            DtcCorrelation {
                primary_code: first_code.to_owned(),
                secondary_code: second_code.to_owned(),
                kind: DtcCorrelationKind::Preceding,
                start_frame,
                end_frame,
                start_s,
                end_s,
                lead_seconds: lead_s,
                summary_plain: format!(
                    "{first_code} started {lead_s:.1} seconds before {second_code} and overlapped (possible root cause leading into downstream symptom)"
                ),
                summary_technical: format!(
                    "{first_code} preceded {second_code} by {lead_s:.1}s with overlapping fault windows ({start_s:.1}s to {end_s:.1}s)"
                ),
            },
        ))
    } else if overlaps {
        let start_frame = first_w.start_frame.max(second_w.start_frame);
        let end_frame = first_w.end_frame.min(second_w.end_frame);
        let start_s = first_w.start_s.max(second_w.start_s);
        let end_s = first_w.end_s.min(second_w.end_s);
        Some((
            1,
            0.0,
            DtcCorrelation {
                primary_code: first_code.to_owned(),
                secondary_code: second_code.to_owned(),
                kind: DtcCorrelationKind::Overlapping,
                start_frame,
                end_frame,
                start_s,
                end_s,
                lead_seconds: 0.0,
                summary_plain: format!(
                    "{first_code} and {second_code} happened at the same time from {start_s:.1} seconds to {end_s:.1} seconds"
                ),
                summary_technical: format!(
                    "Concurrent {first_code} + {second_code} fault window overlap ({start_s:.1}s to {end_s:.1}s)"
                ),
            },
        ))
    } else if gap_s <= MAX_SEQUENTIAL_GAP_S {
        let start_frame = first_w.start_frame;
        let end_frame = second_w.end_frame;
        let start_s = first_w.start_s;
        let end_s = second_w.end_s;
        Some((
            2,
            gap_s,
            DtcCorrelation {
                primary_code: first_code.to_owned(),
                secondary_code: second_code.to_owned(),
                kind: DtcCorrelationKind::Preceding,
                start_frame,
                end_frame,
                start_s,
                end_s,
                lead_seconds: lead_s,
                summary_plain: format!(
                    "{first_code} happened {gap_s:.1} seconds before {second_code} (possible sequence from root cause to follow-on fault)"
                ),
                summary_technical: format!(
                    "Sequential fault progression: {first_code} followed {gap_s:.1}s later by {second_code} ({start_s:.1}s to {end_s:.1}s)"
                ),
            },
        ))
    } else {
        None
    }
}
