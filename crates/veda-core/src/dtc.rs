//! Pure-Rust SAE J2012 / ISO 15031-6 and ISO 14229 UDS Diagnostic Trouble Code
//! (DTC) parser, MIT-safe generic catalog, deterministic Top-12 causal frame-window
//! evaluator, and synthetic `.TC` fault draft generator.
//!
//! Zero `unsafe` code, zero regular expressions, and zero network calls.

use core::fmt;

use serde::{Deserialize, Serialize};

use crate::analysis::{SessionAnalysis, is_closed_loop_frame};
use crate::channel::ChannelValues;
use crate::frame::FrameIndex;
use crate::inspect::{DraftChannel, TcDraftSpec};
use crate::session::Session;

const SYNTHETIC_TOTAL_TRIM_ID: &str = "total_trim";
const WINDOW_PAD_MS: u32 = 2_000;
const WINDOW_MERGE_GAP_MS: u32 = 3_000;

/// SAE J2012 first-character vehicle system domain.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DtcDomain {
    /// Powertrain (`P`).
    #[default]
    Powertrain,
    /// Chassis (`C`).
    Chassis,
    /// Body (`B`).
    Body,
    /// Network and vehicle integration (`U`).
    Network,
}

impl DtcDomain {
    /// Returns the single-letter SAE J2012 domain prefix (`P`, `C`, `B`, or `U`).
    #[must_use]
    pub const fn code_char(self) -> char {
        match self {
            Self::Powertrain => 'P',
            Self::Chassis => 'C',
            Self::Body => 'B',
            Self::Network => 'U',
        }
    }

    /// Returns a human-readable domain label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Powertrain => "Powertrain",
            Self::Chassis => "Chassis",
            Self::Body => "Body",
            Self::Network => "Network",
        }
    }

    const fn from_ascii(b: u8) -> Option<Self> {
        match b {
            b'P' => Some(Self::Powertrain),
            b'C' => Some(Self::Chassis),
            b'B' => Some(Self::Body),
            b'U' => Some(Self::Network),
            _ => None,
        }
    }
}

impl fmt::Display for DtcDomain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// SAE J2012 standard scope classification (Universal Generic vs. OEM-Specific).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DtcScope {
    /// Universal SAE/ISO generic code (`P0xxx`, `P2xxx`, `P3400`..=`P3999`, `C0xxx`, `B0xxx`, `U0xxx`, `U3xxx`).
    #[default]
    Generic,
    /// Manufacturer-specific code (`P1xxx`, `P3000`..=`P3399`, `C1xxx`..=`C2xxx`, `B1xxx`..=`B2xxx`, `U1xxx`..=`U2xxx`).
    OemSpecific,
}

impl DtcScope {
    /// Returns a human-readable scope label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Generic => "Universal Generic",
            Self::OemSpecific => "Manufacturer-Specific",
        }
    }
}

/// ISO 15031-6 subsystem derived from domain and 3rd character.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DtcSubsystem {
    /// Fuel and air metering (`P00xx`, `P01xx`, `P02xx`, `P20xx`..=`P22xx`).
    #[default]
    FuelAndAirMetering,
    /// Ignition system or misfire (`P03xx`, `P23xx`).
    IgnitionAndMisfire,
    /// Auxiliary emission controls (`P04xx`, `P24xx`).
    AuxiliaryEmission,
    /// Vehicle speed, idle control, and auxiliary inputs (`P05xx`, `P25xx`).
    VehicleSpeedAndIdle,
    /// Computer and auxiliary outputs (`P06xx`, `P26xx`).
    ComputerAndOutput,
    /// Transmission and drivetrain (`P07xx`, `P08xx`, `P09xx`, `P27xx`..=`P29xx`).
    Transmission,
    /// Hybrid propulsion and battery management (`P0Axx`..=`P0Cxx`).
    HybridPropulsion,
    /// Chassis braking, steering, and suspension (`Cxxxx`).
    ChassisControl,
    /// Body electrical and comfort modules (`Bxxxx`).
    BodyElectrical,
    /// Controller Area Network and module communication (`Uxxxx`).
    NetworkCommunication,
    /// Manufacturer-defined subsystem.
    ManufacturerDefined,
}

impl DtcSubsystem {
    /// Returns a human-readable subsystem label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::FuelAndAirMetering => "Fuel and Air Metering",
            Self::IgnitionAndMisfire => "Ignition and Misfire",
            Self::AuxiliaryEmission => "Auxiliary Emission Controls",
            Self::VehicleSpeedAndIdle => "Vehicle Speed, Idle, and Voltage",
            Self::ComputerAndOutput => "Computer and Output Circuits",
            Self::Transmission => "Transmission and Drivetrain",
            Self::HybridPropulsion => "Hybrid Propulsion",
            Self::ChassisControl => "Chassis Control",
            Self::BodyElectrical => "Body Electrical",
            Self::NetworkCommunication => "Network Communication",
            Self::ManufacturerDefined => "Manufacturer-Defined Subsystem",
        }
    }
}

/// Structured result of parsing a 5-character OBD-II or 7-character UDS DTC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ParsedDtc {
    /// Normalized code string (`"P0171"` or `"P0299-13"`).
    pub canonical: String,
    /// 5-character base SAE J2012 code (`"P0171"`).
    pub base_code: String,
    /// First-character domain (`P`, `C`, `B`, `U`).
    pub domain: DtcDomain,
    /// Human-readable domain label.
    pub domain_label: &'static str,
    /// Generic vs. manufacturer-specific scope.
    pub scope: DtcScope,
    /// Human-readable scope label.
    pub scope_label: &'static str,
    /// Decoded subsystem.
    pub subsystem: DtcSubsystem,
    /// Human-readable subsystem label.
    pub subsystem_label: &'static str,
    /// Optional ISO 14229 UDS Failure Type Byte (e.g. `0x13` for `P0299-13`).
    pub failure_type_byte: Option<u8>,
    /// Optional human-readable Failure Type Byte description.
    pub failure_type_label: Option<&'static str>,
}

/// Parses a 5-character OBD-II (`P0171`) or 7-character UDS (`P0299-13`, `P029913`) DTC.
#[must_use]
pub fn parse_dtc(raw: &str) -> Option<ParsedDtc> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Collect ASCII uppercase alphanumeric characters and optional hyphen separator.
    let mut base_bytes = [0u8; 5];
    let mut ftb_bytes = [0u8; 2];
    let mut base_len = 0usize;
    let mut ftb_len = 0usize;
    let mut saw_sep = false;

    for b in trimmed.bytes() {
        if b == b'-' || b == b':' || b == b' ' {
            if base_len == 5 && !saw_sep {
                saw_sep = true;
                continue;
            }
            return None;
        }
        let up = b.to_ascii_uppercase();
        if !up.is_ascii_alphanumeric() {
            return None;
        }
        if base_len < 5 {
            base_bytes[base_len] = up;
            base_len += 1;
        } else if ftb_len < 2 {
            ftb_bytes[ftb_len] = up;
            ftb_len += 1;
        } else {
            return None;
        }
    }

    if base_len != 5 || (ftb_len != 0 && ftb_len != 2) {
        return None;
    }

    let domain = DtcDomain::from_ascii(base_bytes[0])?;
    // Second digit must be 0..=3 per SAE J2012.
    if !matches!(base_bytes[1], b'0'..=b'3') {
        return None;
    }
    // Characters 3..=5 must be valid hex digits (ISO 15031-6 allows 0..9, A..F).
    if !base_bytes[2..5].iter().all(u8::is_ascii_hexdigit) {
        return None;
    }

    let ftb = if ftb_len == 2 {
        let hi = hex_nibble(ftb_bytes[0])?;
        let lo = hex_nibble(ftb_bytes[1])?;
        Some((hi << 4) | lo)
    } else {
        None
    };

    let base_code = String::from_utf8(base_bytes.to_vec()).ok()?;
    let canonical = match ftb {
        Some(byte) => format!("{base_code}-{byte:02X}"),
        None => base_code.clone(),
    };
    let scope = classify_scope(domain, base_bytes[1], base_bytes[2]);
    let subsystem = classify_subsystem(domain, base_bytes[1], base_bytes[2]);
    let failure_type_label = ftb.map(lookup_ftb_label);

    Some(ParsedDtc {
        canonical,
        base_code,
        domain,
        domain_label: domain.label(),
        scope,
        scope_label: scope.label(),
        subsystem,
        subsystem_label: subsystem.label(),
        failure_type_byte: ftb,
        failure_type_label,
    })
}

/// Decodes a raw 2-byte big-endian SAE J2012 / OBD-II Mode 03 wire DTC (`0x0171` -> `P0171`).
#[must_use]
pub fn from_wire_u16(raw: u16) -> Option<ParsedDtc> {
    if raw == 0 {
        return None;
    }
    let domain_char = match (raw >> 14) & 0x03 {
        0 => 'P',
        1 => 'C',
        2 => 'B',
        _ => 'U',
    };
    let d1 = (raw >> 12) & 0x03;
    let d2 = (raw >> 8) & 0x0F;
    let d3 = (raw >> 4) & 0x0F;
    let d4 = raw & 0x0F;
    let text = format!("{domain_char}{d1:X}{d2:X}{d3:X}{d4:X}");
    parse_dtc(&text)
}

/// Decodes a raw 3-byte ISO 14229 UDS DTC (`(b0, b1, ftb)` -> `P0299-13`).
#[must_use]
pub fn from_wire_uds(b0: u8, b1: u8, ftb: u8) -> Option<ParsedDtc> {
    let base_u16 = u16::from_be_bytes([b0, b1]);
    let base = from_wire_u16(base_u16)?;
    let with_ftb = format!("{}-{ftb:02X}", base.base_code);
    parse_dtc(&with_ftb)
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

const fn classify_scope(domain: DtcDomain, d1: u8, d2: u8) -> DtcScope {
    match (domain, d1) {
        (DtcDomain::Powertrain, b'3') => {
            if matches!(d2, b'4'..=b'9' | b'A'..=b'F') {
                DtcScope::Generic
            } else {
                DtcScope::OemSpecific
            }
        }
        (DtcDomain::Powertrain, b'0' | b'2')
        | (DtcDomain::Network, b'0' | b'3')
        | (DtcDomain::Chassis | DtcDomain::Body, b'0') => DtcScope::Generic,
        _ => DtcScope::OemSpecific,
    }
}

const fn classify_subsystem(domain: DtcDomain, d1: u8, d2: u8) -> DtcSubsystem {
    match domain {
        DtcDomain::Chassis => DtcSubsystem::ChassisControl,
        DtcDomain::Body => DtcSubsystem::BodyElectrical,
        DtcDomain::Network => DtcSubsystem::NetworkCommunication,
        DtcDomain::Powertrain => {
            if d1 == b'1' {
                return match d2 {
                    b'0' | b'1' | b'2' => DtcSubsystem::FuelAndAirMetering,
                    b'3' => DtcSubsystem::IgnitionAndMisfire,
                    b'4' => DtcSubsystem::AuxiliaryEmission,
                    b'5' => DtcSubsystem::VehicleSpeedAndIdle,
                    b'6' => DtcSubsystem::ComputerAndOutput,
                    b'7' | b'8' | b'9' => DtcSubsystem::Transmission,
                    _ => DtcSubsystem::ManufacturerDefined,
                };
            }
            match d2 {
                b'0' | b'1' | b'2' => DtcSubsystem::FuelAndAirMetering,
                b'3' => DtcSubsystem::IgnitionAndMisfire,
                b'4' => DtcSubsystem::AuxiliaryEmission,
                b'5' => DtcSubsystem::VehicleSpeedAndIdle,
                b'6' => DtcSubsystem::ComputerAndOutput,
                b'7' | b'8' | b'9' => DtcSubsystem::Transmission,
                b'A' | b'B' | b'C' => DtcSubsystem::HybridPropulsion,
                _ => DtcSubsystem::ManufacturerDefined,
            }
        }
    }
}

const fn lookup_ftb_label(ftb: u8) -> &'static str {
    match ftb {
        0x00 => "No Sub-Type Information",
        0x01 => "General Electrical Failure",
        0x11 => "Circuit Short to Ground",
        0x12 => "Circuit Short to Battery",
        0x13 => "Circuit Open",
        0x14 => "Circuit Short to Ground or Open",
        0x15 => "Circuit Short to Battery or Open",
        0x16 => "Circuit Voltage Below Threshold",
        0x17 => "Circuit Voltage Above Threshold",
        0x1C => "Circuit Voltage Out of Range",
        0x21 => "Signal Amplitude Below Minimum",
        0x22 => "Signal Amplitude Above Maximum",
        0x24 => "Signal Stuck High",
        0x29 => "Signal Invalid",
        0x2F => "Signal Erratic",
        0x62 => "Signal Compare Failure",
        0x64 => "Signal Plausibility Failure",
        0x72 => "Actuator Stuck Open",
        0x73 => "Actuator Stuck Closed",
        0x87 => "Missing Message",
        0x92 => "Performance or Incorrect Operation",
        0x96 => "Component Internal Failure",
        _ => "ISO 14229 Failure Type Byte",
    }
}

/// One causal frame window matched by a deterministic DTC predicate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DtcWindow {
    /// Inclusive zero-based start frame (with `2s` lead-in padding).
    pub start_frame: usize,
    /// Inclusive zero-based end frame (with `2s` recovery padding).
    pub end_frame: usize,
    /// Start timestamp in seconds.
    pub start_s: f64,
    /// End timestamp in seconds.
    pub end_s: f64,
    /// Short metric summary (e.g. `"Peak +18.4% total trim"`).
    pub peak_summary: String,
    /// Plain-language sub-pattern tag (e.g. `"Idle vacuum leak pattern"`).
    pub pattern_note: String,
}

/// Complete Code-to-Graph evaluation for a DTC against a [`Session`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DtcEvaluation {
    /// Parsed SAE J2012 / UDS metadata.
    pub parsed: ParsedDtc,
    /// Owner-facing Plain English title (zero abbreviations).
    pub title_plain: String,
    /// Shop-technician title.
    pub title_technical: String,
    /// Owner-facing Plain English explanation (zero abbreviations).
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
    /// Causal frame windows (merged and padded by `2s` on each side).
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
    sensors: &'static [(&'static str, &'static [&'static str])],
}

const SENSORS_FUEL_TRIM: &[(&str, &[&str])] = &[
    ("Total Fuel Trim", &[SYNTHETIC_TOTAL_TRIM_ID]),
    (
        "Short-Term Fuel Trim",
        &[
            "stft_b1",
            "stft",
            "short term fuel trim",
            "short_term_fuel_trim",
            "stft1",
        ],
    ),
    (
        "Long-Term Fuel Trim",
        &[
            "ltft_b1",
            "ltft",
            "long term fuel trim",
            "long_term_fuel_trim",
            "ltft1",
        ],
    ),
    (
        "Engine Speed",
        &["rpm", "engine rpm", "engine_rpm", "engine speed"],
    ),
    (
        "Intake Manifold Pressure",
        &[
            "map",
            "intake_map",
            "intake map",
            "manifold absolute pressure",
        ],
    ),
    ("Mass Airflow", &["maf", "mass air flow", "mass_air_flow"]),
];

const SENSORS_MISFIRE: &[(&str, &[&str])] = &[
    (
        "Misfire Counter",
        &["misfire", "misfire_count", "misfire count", "cyl_misfire"],
    ),
    (
        "Engine Speed",
        &["rpm", "engine rpm", "engine_rpm", "engine speed"],
    ),
    (
        "Throttle Position",
        &[
            "throttle position",
            "throttle_position",
            "tps",
            "absolute throttle",
        ],
    ),
    (
        "Short-Term Fuel Trim",
        &[
            "stft_b1",
            "stft",
            "short term fuel trim",
            "short_term_fuel_trim",
        ],
    ),
    ("Ignition Timing Advance", &["timing", "spark", "ignition"]),
];

const SENSORS_CATALYST: &[(&str, &[&str])] = &[
    (
        "Downstream Oxygen Sensor",
        &[
            "o2_b1s2",
            "o2s2",
            "downstream o2",
            "bank 1 sensor 2",
            "o2 b1s2",
        ],
    ),
    (
        "Upstream Oxygen Sensor",
        &[
            "o2_b1s1",
            "o2s1",
            "upstream o2",
            "bank 1 sensor 1",
            "o2 b1s1",
            "lambda",
        ],
    ),
    (
        "Engine Coolant Temperature",
        &["ect", "coolant", "engine coolant"],
    ),
    (
        "Engine Speed",
        &["rpm", "engine rpm", "engine_rpm", "engine speed"],
    ),
];

const SENSORS_UNDERBOOST: &[(&str, &[&str])] = &[
    (
        "Intake Manifold Pressure",
        &[
            "map",
            "intake_map",
            "intake map",
            "manifold absolute pressure",
        ],
    ),
    ("Barometric Pressure", &["baro", "barometric"]),
    (
        "Target Boost Pressure",
        &[
            "target boost",
            "boost target",
            "boost_target",
            "desired map",
        ],
    ),
    (
        "Throttle Position",
        &[
            "throttle position",
            "throttle_position",
            "tps",
            "absolute throttle",
        ],
    ),
    (
        "Engine Speed",
        &["rpm", "engine rpm", "engine_rpm", "engine speed"],
    ),
];

const SENSORS_THERMOSTAT: &[(&str, &[&str])] = &[
    (
        "Engine Coolant Temperature",
        &["ect", "coolant", "engine coolant"],
    ),
    (
        "Vehicle Speed",
        &["vss", "vehicle speed", "vehicle_speed", "speed"],
    ),
    (
        "Engine Speed",
        &["rpm", "engine rpm", "engine_rpm", "engine speed"],
    ),
    ("Intake Air Temperature", &["iat", "intake air temp"]),
];

const SENSORS_EVAP: &[(&str, &[&str])] = &[
    (
        "Evaporative Purge Duty",
        &["evap", "purge", "evap_purge", "evap purge"],
    ),
    (
        "Fuel Tank Vapor Pressure",
        &["ftp", "vapor pressure", "tank pressure", "evap pressure"],
    ),
    ("Total Fuel Trim", &[SYNTHETIC_TOTAL_TRIM_ID]),
    (
        "Engine Speed",
        &["rpm", "engine rpm", "engine_rpm", "engine speed"],
    ),
];

const SENSORS_MAF_MAP: &[(&str, &[&str])] = &[
    (
        "Intake Manifold Pressure",
        &[
            "map",
            "intake_map",
            "intake map",
            "manifold absolute pressure",
        ],
    ),
    ("Barometric Pressure", &["baro", "barometric"]),
    ("Mass Airflow", &["maf", "mass air flow", "mass_air_flow"]),
    (
        "Engine Speed",
        &["rpm", "engine rpm", "engine_rpm", "engine speed"],
    ),
    (
        "Throttle Position",
        &[
            "throttle position",
            "throttle_position",
            "tps",
            "absolute throttle",
        ],
    ),
];

const SENSORS_VOLTAGE: &[(&str, &[&str])] = &[
    (
        "Battery / Control Module Voltage",
        &[
            "voltage",
            "battery",
            "vpwr",
            "module voltage",
            "control module voltage",
        ],
    ),
    (
        "Engine Speed",
        &["rpm", "engine rpm", "engine_rpm", "engine speed"],
    ),
];

const SENSORS_THROTTLE_CORR: &[(&str, &[&str])] = &[
    (
        "Throttle Sensor A",
        &[
            "tps_a",
            "tps1",
            "throttle position a",
            "throttle sensor a",
            "throttle position",
        ],
    ),
    (
        "Throttle Sensor B",
        &[
            "tps_b",
            "tps2",
            "throttle position b",
            "throttle sensor b",
            "relative throttle",
        ],
    ),
    (
        "Accelerator Pedal Position",
        &["app", "pedal", "accelerator"],
    ),
    (
        "Engine Speed",
        &["rpm", "engine rpm", "engine_rpm", "engine speed"],
    ),
];

const SENSORS_FUEL_RAIL: &[(&str, &[&str])] = &[
    (
        "Fuel Rail Pressure",
        &["frp", "fuel rail", "rail pressure", "fuel_rail_pressure"],
    ),
    (
        "Short-Term Fuel Trim",
        &[
            "stft_b1",
            "stft",
            "short term fuel trim",
            "short_term_fuel_trim",
        ],
    ),
    (
        "Intake Manifold Pressure",
        &[
            "map",
            "intake_map",
            "intake map",
            "manifold absolute pressure",
        ],
    ),
    (
        "Engine Speed",
        &["rpm", "engine rpm", "engine_rpm", "engine speed"],
    ),
];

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

const fn fallback_sensors_for_subsystem(
    subsystem: DtcSubsystem,
) -> &'static [(&'static str, &'static [&'static str])] {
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
    let has_total_trim = has_synthetic_total_trim(session);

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
    let rpm = find_series(
        session,
        &["rpm", "engine rpm", "engine_rpm", "engine speed"],
    );
    let n = session.frame_count();
    let mut flags = vec![false; n];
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
    let misfire = find_series(
        session,
        &["misfire", "misfire_count", "misfire count", "cyl_misfire"],
    );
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

    // Fallback when no misfire counter PID exists: steady-throttle sudden RPM drops >= 120 RPM.
    let rpm = find_series(
        session,
        &["rpm", "engine rpm", "engine_rpm", "engine speed"],
    );
    let tps = find_series(
        session,
        &[
            "throttle position",
            "throttle_position",
            "tps",
            "absolute throttle",
        ],
    );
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
    let o2_down = find_series(
        session,
        &[
            "o2_b1s2",
            "o2s2",
            "downstream o2",
            "bank 1 sensor 2",
            "o2 b1s2",
        ],
    );
    if !o2_down.iter().any(Option::is_some) {
        return Vec::new();
    }
    let ect = find_series(session, &["ect", "coolant", "engine coolant"]);
    let rpm = find_series(
        session,
        &["rpm", "engine rpm", "engine_rpm", "engine speed"],
    );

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
    let map = find_series(
        session,
        &[
            "map",
            "intake_map",
            "intake map",
            "manifold absolute pressure",
        ],
    );
    if !map.iter().any(Option::is_some) {
        return Vec::new();
    }
    let baro_series = find_series(session, &["baro", "barometric"]);
    let fallback_baro = analysis
        .koeo_map_baro
        .as_ref()
        .map_or(101.3, |k| k.reference_mean);
    let target_boost = find_series(
        session,
        &[
            "target boost",
            "boost target",
            "boost_target",
            "desired map",
        ],
    );
    let tps = find_series(
        session,
        &[
            "throttle position",
            "throttle_position",
            "tps",
            "absolute throttle",
        ],
    );
    let rpm = find_series(
        session,
        &["rpm", "engine rpm", "engine_rpm", "engine speed"],
    );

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
        let under = if let Some(tgt) = target_boost.get(i).copied().flatten() {
            map_kpa + 20.0 < tgt
        } else {
            gauge < 15.0
        };
        *flag = under;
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
    let n = session.frame_count();
    let ect = find_series(session, &["ect", "coolant", "engine coolant"]);
    if !ect.iter().any(Option::is_some) {
        return Vec::new();
    }
    let rpm = find_series(
        session,
        &["rpm", "engine rpm", "engine_rpm", "engine speed"],
    );
    let vss = find_series(session, &["vss", "vehicle speed", "vehicle_speed", "speed"]);

    let mut max_ect_seen = f64::NEG_INFINITY;
    let mut flags = vec![false; n];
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
    let n = session.frame_count();
    let purge = find_series(session, &["evap", "purge", "evap_purge", "evap purge"]);
    let ftp = find_series(
        session,
        &["ftp", "vapor pressure", "tank pressure", "evap pressure"],
    );
    if !purge.iter().any(Option::is_some) || !ftp.iter().any(Option::is_some) {
        return Vec::new();
    }
    let mut flags = vec![false; n];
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
        let end_frame = koeo.sample_count.saturating_sub(1);
        hits.push(RawHit {
            start_frame: 0,
            end_frame,
            peak_summary: format!("KOEO MAP/Baro delta {:.1} kPa", koeo.abs_delta),
            pattern_note: "Intake pressure disagreed with barometric pressure before cranking"
                .to_owned(),
        });
    }
    let n = session.frame_count();
    let rpm = find_series(
        session,
        &["rpm", "engine rpm", "engine_rpm", "engine speed"],
    );
    let maf = find_series(session, &["maf", "mass air flow", "mass_air_flow"]);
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
    let n = session.frame_count();
    let volt = find_series(
        session,
        &[
            "voltage",
            "battery",
            "vpwr",
            "module voltage",
            "control module voltage",
        ],
    );
    if !volt.iter().any(Option::is_some) {
        return Vec::new();
    }
    let rpm = find_series(
        session,
        &["rpm", "engine rpm", "engine_rpm", "engine speed"],
    );
    let mut flags = vec![false; n];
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
    let n = session.frame_count();
    let tps_a = find_series(
        session,
        &["tps_a", "tps1", "throttle position a", "throttle sensor a"],
    );
    let tps_b = find_series(
        session,
        &["tps_b", "tps2", "throttle position b", "throttle sensor b"],
    );
    if !tps_a.iter().any(Option::is_some) || !tps_b.iter().any(Option::is_some) {
        return Vec::new();
    }
    let mut flags = vec![false; n];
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
    let n = session.frame_count();
    let frp = find_series(
        session,
        &["frp", "fuel rail", "rail pressure", "fuel_rail_pressure"],
    );
    let stft = find_series(
        session,
        &[
            "stft_b1",
            "stft",
            "short term fuel trim",
            "short_term_fuel_trim",
        ],
    );
    if !frp.iter().any(Option::is_some) {
        return Vec::new();
    }
    let baseline = frp.iter().filter_map(|v| *v).fold(0.0_f64, f64::max);
    if baseline <= 0.0 {
        return Vec::new();
    }
    let sag_thresh = baseline * 0.75;
    let mut flags = vec![false; n];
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

fn has_synthetic_total_trim(session: &Session) -> bool {
    find_channel_id(
        session,
        &[
            "stft_b1",
            "stft",
            "short term fuel trim",
            "short_term_fuel_trim",
            "stft1",
        ],
    )
    .is_some()
        && find_channel_id(
            session,
            &[
                "ltft_b1",
                "ltft",
                "long term fuel trim",
                "long_term_fuel_trim",
                "ltft1",
            ],
        )
        .is_some()
}

fn extract_total_trim(session: &Session) -> Vec<Option<f64>> {
    let stft = find_series(
        session,
        &[
            "stft_b1",
            "stft",
            "short term fuel trim",
            "short_term_fuel_trim",
            "stft1",
        ],
    );
    let ltft = find_series(
        session,
        &[
            "ltft_b1",
            "ltft",
            "long term fuel trim",
            "long_term_fuel_trim",
            "ltft1",
        ],
    );
    let n = session.frame_count();
    if stft.is_empty() || ltft.is_empty() {
        return Vec::new();
    }
    (0..n)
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

/// Built-in deterministic synthetic fault templates for `/inspector` and regression tests.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyntheticFaultKind {
    /// `P0171` lean idle vacuum leak (+18% total trim during idle window).
    #[default]
    P0171LeanIdle,
    /// `P0172` rich mixture (-18% total trim window).
    P0172RichMixture,
    /// `P0299` underboost under high throttle/RPM load.
    P0299Underboost,
    /// `P0300` misfire counter increments + RPM drop.
    P0300Misfire,
    /// `P0420` downstream O2 mirroring upstream during warm cruise.
    P0420Catalyst,
    /// `P0128` thermostat stuck open (coolant drop under cruise airflow).
    P0128Thermostat,
    /// `P0562` charging voltage sag below 12.4 V while running.
    P0562LowVoltage,
    /// `P0087` fuel rail pressure sag under load with elevated STFT.
    P0087LowRailPressure,
    /// `P2135` dual throttle sensor track divergence > 5%.
    P2135ThrottleCorrelation,
}

impl SyntheticFaultKind {
    /// All built-in synthetic fault kinds in display order.
    pub const ALL: &'static [Self] = &[
        Self::P0171LeanIdle,
        Self::P0172RichMixture,
        Self::P0299Underboost,
        Self::P0300Misfire,
        Self::P0420Catalyst,
        Self::P0128Thermostat,
        Self::P0562LowVoltage,
        Self::P0087LowRailPressure,
        Self::P2135ThrottleCorrelation,
    ];

    /// Canonical 5-character DTC code for this synthetic fault.
    #[must_use]
    pub const fn dtc_code(self) -> &'static str {
        match self {
            Self::P0171LeanIdle => "P0171",
            Self::P0172RichMixture => "P0172",
            Self::P0299Underboost => "P0299",
            Self::P0300Misfire => "P0300",
            Self::P0420Catalyst => "P0420",
            Self::P0128Thermostat => "P0128",
            Self::P0562LowVoltage => "P0562",
            Self::P0087LowRailPressure => "P0087",
            Self::P2135ThrottleCorrelation => "P2135",
        }
    }

    /// Plain-language display label for UI dropdowns (zero em-dashes).
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::P0171LeanIdle => "P0171 | Lean Idle Vacuum Leak",
            Self::P0172RichMixture => "P0172 | Rich Fuel Mixture",
            Self::P0299Underboost => "P0299 | Turbocharger Underboost",
            Self::P0300Misfire => "P0300 | Engine Misfire",
            Self::P0420Catalyst => "P0420 | Catalyst Efficiency",
            Self::P0128Thermostat => "P0128 | Stuck-Open Thermostat",
            Self::P0562LowVoltage => "P0562 | Low Charging Voltage",
            Self::P0087LowRailPressure => "P0087 | Low Fuel Rail Pressure",
            Self::P2135ThrottleCorrelation => "P2135 | Throttle Sensor Correlation",
        }
    }

    /// Parses a code or key string (e.g. `"P0171"` or `"p0299"`) into a [`SyntheticFaultKind`].
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_uppercase().as_str() {
            "P0171" | "P0171_LEAN_IDLE" => Some(Self::P0171LeanIdle),
            "P0172" | "P0172_RICH_MIXTURE" => Some(Self::P0172RichMixture),
            "P0299" | "P0299_UNDERBOOST" => Some(Self::P0299Underboost),
            "P0300" | "P0300_MISFIRE" => Some(Self::P0300Misfire),
            "P0420" | "P0420_CATALYST" => Some(Self::P0420Catalyst),
            "P0128" | "P0128_THERMOSTAT" => Some(Self::P0128Thermostat),
            "P0562" | "P0562_LOW_VOLTAGE" => Some(Self::P0562LowVoltage),
            "P0087" | "P0087_LOW_RAIL_PRESSURE" => Some(Self::P0087LowRailPressure),
            "P2135" | "P2135_THROTTLE_CORRELATION" => Some(Self::P2135ThrottleCorrelation),
            _ => None,
        }
    }
}

/// Builds a valid, deterministic [`TcDraftSpec`] containing a normal driving
/// baseline, an injected causal fault window guaranteed to trip `evaluate_dtc`,
/// and a clean recovery tail.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "deterministic synthetic waveform tables for 9 fault templates"
)]
pub fn synthesize_fault_draft(kind: SyntheticFaultKind) -> TcDraftSpec {
    // 18 frames at 1000ms intervals: frames 0..6 normal, 6..12 fault window, 12..18 recovery.
    let n = 18usize;
    let is_fault = |i: usize| (6..12).contains(&i);

    let channels = match kind {
        SyntheticFaultKind::P0171LeanIdle => vec![
            DraftChannel {
                name: "Engine RPM".to_owned(),
                unit: "rpm".to_owned(),
                values: (0..n)
                    .map(|i| if is_fault(i) { "740" } else { "2100" }.to_owned())
                    .collect(),
            },
            DraftChannel {
                name: "Intake MAP".to_owned(),
                unit: "kPa".to_owned(),
                values: (0..n)
                    .map(|i| if is_fault(i) { "36.5" } else { "58.0" }.to_owned())
                    .collect(),
            },
            DraftChannel {
                name: "Short Term Fuel Trim".to_owned(),
                unit: "%".to_owned(),
                values: (0..n)
                    .map(|i| if is_fault(i) { "12.8" } else { "1.2" }.to_owned())
                    .collect(),
            },
            DraftChannel {
                name: "Long Term Fuel Trim".to_owned(),
                unit: "%".to_owned(),
                values: (0..n)
                    .map(|i| if is_fault(i) { "6.2" } else { "1.5" }.to_owned())
                    .collect(),
            },
            DraftChannel {
                name: "Fuel System Status".to_owned(),
                unit: String::new(),
                values: vec!["CL".to_owned(); n],
            },
        ],
        SyntheticFaultKind::P0172RichMixture => vec![
            DraftChannel {
                name: "Engine RPM".to_owned(),
                unit: "rpm".to_owned(),
                values: vec!["1650".to_owned(); n],
            },
            DraftChannel {
                name: "Short Term Fuel Trim".to_owned(),
                unit: "%".to_owned(),
                values: (0..n)
                    .map(|i| if is_fault(i) { "-12.5" } else { "-0.8" }.to_owned())
                    .collect(),
            },
            DraftChannel {
                name: "Long Term Fuel Trim".to_owned(),
                unit: "%".to_owned(),
                values: (0..n)
                    .map(|i| if is_fault(i) { "-6.5" } else { "-1.0" }.to_owned())
                    .collect(),
            },
            DraftChannel {
                name: "Fuel System Status".to_owned(),
                unit: String::new(),
                values: vec!["CL".to_owned(); n],
            },
        ],
        SyntheticFaultKind::P0299Underboost => vec![
            DraftChannel {
                name: "Engine RPM".to_owned(),
                unit: "rpm".to_owned(),
                values: (0..n)
                    .map(|i| if is_fault(i) { "3400" } else { "1850" }.to_owned())
                    .collect(),
            },
            DraftChannel {
                name: "Throttle Position".to_owned(),
                unit: "%".to_owned(),
                values: (0..n)
                    .map(|i| if is_fault(i) { "86.0" } else { "24.0" }.to_owned())
                    .collect(),
            },
            DraftChannel {
                name: "Barometric Pressure".to_owned(),
                unit: "kPa".to_owned(),
                values: vec!["100.0".to_owned(); n],
            },
            DraftChannel {
                name: "Intake MAP".to_owned(),
                unit: "kPa".to_owned(),
                values: (0..n)
                    .map(|i| if is_fault(i) { "107.0" } else { "62.0" }.to_owned())
                    .collect(),
            },
            DraftChannel {
                name: "Target Boost Pressure".to_owned(),
                unit: "kPa".to_owned(),
                values: (0..n)
                    .map(|i| if is_fault(i) { "175.0" } else { "95.0" }.to_owned())
                    .collect(),
            },
        ],
        SyntheticFaultKind::P0300Misfire => vec![
            DraftChannel {
                name: "Engine RPM".to_owned(),
                unit: "rpm".to_owned(),
                values: (0..n)
                    .map(|i| {
                        if is_fault(i) && i % 2 == 1 {
                            "1820"
                        } else {
                            "2050"
                        }
                        .to_owned()
                    })
                    .collect(),
            },
            DraftChannel {
                name: "Misfire Counter".to_owned(),
                unit: "count".to_owned(),
                values: (0..n)
                    .map(|i| {
                        if i < 6 {
                            "0".to_owned()
                        } else if i < 12 {
                            format!("{}", (i - 5) * 3)
                        } else {
                            "18".to_owned()
                        }
                    })
                    .collect(),
            },
            DraftChannel {
                name: "Throttle Position".to_owned(),
                unit: "%".to_owned(),
                values: vec!["28.0".to_owned(); n],
            },
        ],
        SyntheticFaultKind::P0420Catalyst => vec![
            DraftChannel {
                name: "Engine RPM".to_owned(),
                unit: "rpm".to_owned(),
                values: vec!["2200".to_owned(); n],
            },
            DraftChannel {
                name: "Engine Coolant Temp".to_owned(),
                unit: "C".to_owned(),
                values: vec!["90.0".to_owned(); n],
            },
            DraftChannel {
                name: "Upstream O2 B1S1".to_owned(),
                unit: "V".to_owned(),
                values: (0..n)
                    .map(|i| if i % 2 == 0 { "0.14" } else { "0.82" }.to_owned())
                    .collect(),
            },
            DraftChannel {
                name: "Downstream O2 B1S2".to_owned(),
                unit: "V".to_owned(),
                values: (0..n)
                    .map(|i| {
                        if is_fault(i) {
                            if i % 2 == 0 { "0.16" } else { "0.78" }
                        } else {
                            "0.68"
                        }
                        .to_owned()
                    })
                    .collect(),
            },
        ],
        SyntheticFaultKind::P0128Thermostat => vec![
            DraftChannel {
                name: "Engine RPM".to_owned(),
                unit: "rpm".to_owned(),
                values: vec!["2400".to_owned(); n],
            },
            DraftChannel {
                name: "Vehicle Speed".to_owned(),
                unit: "km/h".to_owned(),
                values: vec!["100".to_owned(); n],
            },
            DraftChannel {
                name: "Engine Coolant Temp".to_owned(),
                unit: "C".to_owned(),
                values: (0..n)
                    .map(|i| {
                        if i < 6 {
                            "86.0"
                        } else if is_fault(i) {
                            "72.0"
                        } else {
                            "84.0"
                        }
                        .to_owned()
                    })
                    .collect(),
            },
        ],
        SyntheticFaultKind::P0562LowVoltage => vec![
            DraftChannel {
                name: "Engine RPM".to_owned(),
                unit: "rpm".to_owned(),
                values: vec!["1800".to_owned(); n],
            },
            DraftChannel {
                name: "Control Module Voltage".to_owned(),
                unit: "V".to_owned(),
                values: (0..n)
                    .map(|i| if is_fault(i) { "11.65" } else { "14.15" }.to_owned())
                    .collect(),
            },
        ],
        SyntheticFaultKind::P0087LowRailPressure => vec![
            DraftChannel {
                name: "Engine RPM".to_owned(),
                unit: "rpm".to_owned(),
                values: (0..n)
                    .map(|i| if is_fault(i) { "3600" } else { "1900" }.to_owned())
                    .collect(),
            },
            DraftChannel {
                name: "Fuel Rail Pressure".to_owned(),
                unit: "kPa".to_owned(),
                values: (0..n)
                    .map(|i| if is_fault(i) { "4200" } else { "11500" }.to_owned())
                    .collect(),
            },
            DraftChannel {
                name: "Short Term Fuel Trim".to_owned(),
                unit: "%".to_owned(),
                values: (0..n)
                    .map(|i| if is_fault(i) { "16.5" } else { "1.0" }.to_owned())
                    .collect(),
            },
        ],
        SyntheticFaultKind::P2135ThrottleCorrelation => vec![
            DraftChannel {
                name: "Engine RPM".to_owned(),
                unit: "rpm".to_owned(),
                values: vec!["1950".to_owned(); n],
            },
            DraftChannel {
                name: "Throttle Sensor A".to_owned(),
                unit: "%".to_owned(),
                values: (0..n)
                    .map(|i| if is_fault(i) { "44.0" } else { "22.0" }.to_owned())
                    .collect(),
            },
            DraftChannel {
                name: "Throttle Sensor B".to_owned(),
                unit: "%".to_owned(),
                values: (0..n)
                    .map(|i| if is_fault(i) { "31.5" } else { "22.1" }.to_owned())
                    .collect(),
            },
        ],
    };

    TcDraftSpec {
        magic: "LSX9".to_owned(),
        dongle_serial: "0000000000000000".to_owned(),
        vin: String::new(),
        channels,
    }
}
