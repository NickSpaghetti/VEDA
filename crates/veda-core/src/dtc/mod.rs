//! Pure-Rust OBD-II and UDS Diagnostic Trouble Code parser and evaluator.
//!
//! Implements SAE J2012, ISO 15031-6, and ISO 14229 UDS parsing, an MIT-safe
//! generic catalog, deterministic Top-12 causal frame-window evaluation, and a
//! synthetic `.TC` fault draft generator with zero `unsafe` code, zero regular
//! expressions, and zero network calls.

mod eval;
mod synth;

use core::fmt;

use serde::{Deserialize, Serialize};

pub use eval::{
    DtcCatalogEntry, DtcCorrelation, DtcCorrelationKind, DtcEvaluation, DtcWindow,
    MultiDtcEvaluation, evaluate_dtc, evaluate_dtcs, parse_dtc_list, search_dtc_catalog,
};
pub use synth::{SyntheticFaultKind, synthesize_fault_draft};

/// SAE J2012 first-character vehicle system domain.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DtcDomain {
    /// Powertrain, prefix `P`.
    #[default]
    Powertrain,
    /// Chassis, prefix `C`.
    Chassis,
    /// Body, prefix `B`.
    Body,
    /// Network and vehicle integration, prefix `U`.
    Network,
}

impl DtcDomain {
    /// Returns the single-letter SAE J2012 domain prefix: `P`, `C`, `B`, or `U`.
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

/// SAE J2012 standard scope classification: Universal Generic or OEM-Specific.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DtcScope {
    /// Universal SAE/ISO generic code: `P0xxx`, `P2xxx`, `P3400`..=`P3999`, `C0xxx`, `B0xxx`, `U0xxx`, `U3xxx`.
    #[default]
    Generic,
    /// Manufacturer-specific code: `P1xxx`, `P3000`..=`P3399`, `C1xxx`..=`C2xxx`, `B1xxx`..=`B2xxx`, `U1xxx`..=`U2xxx`.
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
    /// Fuel and air metering: `P00xx`, `P01xx`, `P02xx`, `P20xx`..=`P22xx`.
    #[default]
    FuelAndAirMetering,
    /// Ignition system or misfire: `P03xx`, `P23xx`.
    IgnitionAndMisfire,
    /// Auxiliary emission controls: `P04xx`, `P24xx`.
    AuxiliaryEmission,
    /// Vehicle speed, idle control, and auxiliary inputs: `P05xx`, `P25xx`.
    VehicleSpeedAndIdle,
    /// Computer and auxiliary outputs: `P06xx`, `P26xx`.
    ComputerAndOutput,
    /// Transmission and drivetrain: `P07xx`, `P08xx`, `P09xx`, `P27xx`..=`P29xx`.
    Transmission,
    /// Hybrid propulsion and battery management: `P0Axx`..=`P0Cxx`.
    HybridPropulsion,
    /// Chassis braking, steering, and suspension: `Cxxxx`.
    ChassisControl,
    /// Body electrical and comfort modules: `Bxxxx`.
    BodyElectrical,
    /// Controller Area Network and module communication: `Uxxxx`.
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

/// Decoded ISO 14229-1 UDS 8-bit DTC status availability mask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "8-bit ISO 14229-1 UDS DTC status mask maps directly to 8 boolean flags"
)]
pub struct UdsStatusFlags {
    /// Bit 0: test failed at the time of the request.
    pub test_failed: bool,
    /// Bit 1: test failed at least once during the current operation cycle.
    pub test_failed_this_cycle: bool,
    /// Bit 2: pending DTC detected on the current or last completed cycle.
    pub pending_dtc: bool,
    /// Bit 3: confirmed DTC stored in non-volatile memory.
    pub confirmed_dtc: bool,
    /// Bit 4: test has not completed since last DTC clear.
    pub test_not_completed_since_clear: bool,
    /// Bit 5: test failed at least once since last DTC clear.
    pub test_failed_since_clear: bool,
    /// Bit 6: test has not completed during the current operation cycle.
    pub test_not_completed_this_cycle: bool,
    /// Bit 7: Malfunction Indicator Lamp (MIL) warning requested.
    pub warning_indicator_requested: bool,
}

impl UdsStatusFlags {
    /// Decodes an ISO 14229-1 UDS status byte into individual flags.
    #[must_use]
    pub const fn from_byte(raw: u8) -> Self {
        Self {
            test_failed: (raw & 0x01) != 0,
            test_failed_this_cycle: (raw & 0x02) != 0,
            pending_dtc: (raw & 0x04) != 0,
            confirmed_dtc: (raw & 0x08) != 0,
            test_not_completed_since_clear: (raw & 0x10) != 0,
            test_failed_since_clear: (raw & 0x20) != 0,
            test_not_completed_this_cycle: (raw & 0x40) != 0,
            warning_indicator_requested: (raw & 0x80) != 0,
        }
    }

    /// Returns concise Plain English labels for active flags.
    #[must_use]
    pub fn labels_plain(self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.warning_indicator_requested {
            out.push("Check Engine Light On");
        }
        if self.confirmed_dtc {
            out.push("Confirmed");
        }
        if self.pending_dtc {
            out.push("Pending");
        }
        if self.test_failed {
            out.push("Active Now");
        } else if self.test_failed_this_cycle {
            out.push("Failed This Drive");
        } else if self.test_failed_since_clear {
            out.push("Failed Since Last Clear");
        }
        out
    }

    /// Returns standard ISO 14229-1 technical flag names for active bits.
    #[must_use]
    pub fn labels_technical(self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.warning_indicator_requested {
            out.push("warningIndicatorRequested");
        }
        if self.confirmed_dtc {
            out.push("confirmedDTC");
        }
        if self.pending_dtc {
            out.push("pendingDTC");
        }
        if self.test_failed {
            out.push("testFailed");
        }
        if self.test_failed_this_cycle {
            out.push("testFailedThisOperationCycle");
        }
        if self.test_failed_since_clear {
            out.push("testFailedSinceLastClear");
        }
        if self.test_not_completed_this_cycle {
            out.push("testNotCompletedThisOperationCycle");
        }
        if self.test_not_completed_since_clear {
            out.push("testNotCompletedSinceLastClear");
        }
        out
    }
}

/// Structured result of parsing a 5-character OBD-II, 7-character UDS, or 9-character UDS+status DTC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ParsedDtc {
    /// Normalized code string such as `"P0171"`, `"P0299-13"`, or `"P0234:00-EC"`.
    pub canonical: String,
    /// 5-character base SAE J2012 code such as `"P0171"`.
    pub base_code: String,
    /// First-character domain: `P`, `C`, `B`, or `U`.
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
    /// Optional ISO 14229 UDS Failure Type Byte, such as `0x13` for `P0299-13`.
    pub failure_type_byte: Option<u8>,
    /// Optional human-readable Failure Type Byte description.
    pub failure_type_label: Option<&'static str>,
    /// Optional ISO 14229-1 UDS status byte, such as `0xEC` for `P0234:00-EC`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_byte: Option<u8>,
    /// Decoded ISO 14229-1 UDS status flags when `status_byte` is present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_flags: Option<UdsStatusFlags>,
}

/// Parses a 5-character OBD-II, 7-character UDS, or 9-character UDS+status trouble code.
///
/// Accepts formats such as `P0171`, `P0299-13`, `P029913`, and `P0234:00-EC`.
#[must_use]
pub fn parse_dtc(raw: &str) -> Option<ParsedDtc> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut base_bytes = [0u8; 5];
    let mut ftb_bytes = [0u8; 2];
    let mut status_bytes = [0u8; 2];
    let mut base_len = 0usize;
    let mut ftb_len = 0usize;
    let mut status_len = 0usize;
    let mut saw_ftb_sep = false;
    let mut saw_status_sep = false;

    for b in trimmed.bytes() {
        if b == b'-' || b == b':' || b == b' ' {
            if base_len == 5 && ftb_len == 0 && !saw_ftb_sep {
                saw_ftb_sep = true;
                continue;
            }
            if base_len == 5 && ftb_len == 2 && status_len == 0 && !saw_status_sep {
                saw_status_sep = true;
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
        } else if status_len < 2 {
            status_bytes[status_len] = up;
            status_len += 1;
        } else {
            return None;
        }
    }

    if base_len != 5 || (ftb_len != 0 && ftb_len != 2) || (status_len != 0 && status_len != 2) {
        return None;
    }

    let domain = DtcDomain::from_ascii(base_bytes[0])?;
    if !matches!(base_bytes[1], b'0'..=b'3') {
        return None;
    }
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

    let status_byte = if status_len == 2 {
        let hi = hex_nibble(status_bytes[0])?;
        let lo = hex_nibble(status_bytes[1])?;
        Some((hi << 4) | lo)
    } else {
        None
    };

    let base_code = String::from_utf8(base_bytes.to_vec()).ok()?;
    let canonical = match (ftb, status_byte) {
        (Some(f), Some(st)) => format!("{base_code}:{f:02X}-{st:02X}"),
        (Some(f), None) => format!("{base_code}-{f:02X}"),
        (None, _) => base_code.clone(),
    };
    let scope = classify_scope(domain, base_bytes[1], base_bytes[2]);
    let subsystem = classify_subsystem(domain, base_bytes[1], base_bytes[2]);
    let failure_type_label = ftb.map(lookup_ftb_label);
    let status_flags = status_byte.map(UdsStatusFlags::from_byte);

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
        status_byte,
        status_flags,
    })
}

/// Decodes a raw 2-byte big-endian SAE J2012 Mode 03 wire DTC.
///
/// For example, `0x0171` decodes to `P0171`.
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

/// Decodes a raw 3-byte ISO 14229 UDS DTC from `(b0, b1, ftb)`.
///
/// Combines the 2-byte base code with the Failure Type Byte, such as `P0299-13`.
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
