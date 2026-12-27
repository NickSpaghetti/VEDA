#![forbid(unsafe_code)]

//! Universal all-system vehicle ECU module registry and multi-module Health Report model.
//!
//! Covers Powertrain, Chassis & Safety, Body & Comfort, Instrument & Infotainment,
//! Network & Gateway, and Electric/Hybrid modules across manufacturers (`PCM`, `TCM`,
//! `ABS`, `RCM`, `BCM`/`BCMII`, `IPC`, `APIM`, `ACM`, `FCIM`, `RGTM`, `PSCM`, `HVAC`,
//! `GWM`, `SCCM`, `DDM`, `PDM`, `BMS`, `AWD`, `PAM`, `IPMA`, and more).

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::dtc::{ParsedDtc, parse_dtc};
use crate::fault::FaultCode;

/// High-level vehicle system group owning an electronic control unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VehicleModuleGroup {
    /// Engine, transmission, and driveline control computers.
    Powertrain,
    /// Braking, steering, airbag, and active safety computers.
    ChassisAndSafety,
    /// Body electronics, doors, liftgate, lighting, and climate control.
    BodyAndComfort,
    /// Instrument cluster, audio, touchscreen, and center-stack controls.
    InstrumentAndInfotainment,
    /// Central gateway and controller area network bridge modules.
    NetworkAndGateway,
    /// High-voltage battery, inverter, and charging control computers.
    ElectricAndHybrid,
}

impl VehicleModuleGroup {
    /// Returns a Plain English group label with zero abbreviations.
    #[must_use]
    pub const fn label_plain(self) -> &'static str {
        match self {
            Self::Powertrain => "Engine and Drivetrain",
            Self::ChassisAndSafety => "Brakes, Steering, and Airbags",
            Self::BodyAndComfort => "Body, Doors, and Climate",
            Self::InstrumentAndInfotainment => "Dashboard and Infotainment",
            Self::NetworkAndGateway => "Vehicle Network and Gateway",
            Self::ElectricAndHybrid => "Hybrid and Battery Systems",
        }
    }
}

/// Physical vehicle communication bus where a module commonly resides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VehicleBusKind {
    /// High-speed 500 kbps CAN bus (OBD-II pins 6 and 14).
    HsCan,
    /// Medium-speed 125 kbps CAN bus (for example Ford MS-CAN pins 3 and 11).
    MsCan,
    /// Single-wire CAN bus (for example GM SW-CAN pin 1).
    SwCan,
    /// Flexible data-rate CAN-FD bus on newer vehicles.
    CanFd,
}

/// Declarative metadata for one standard vehicle electronic control module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct VehicleModuleSpec {
    /// Primary short module identifier such as `"PCM"`, `"BCMII"`, or `"RCM"`.
    pub code: &'static str,
    /// Alternate OEM abbreviations recognized for this same module.
    pub aliases: &'static [&'static str],
    /// Plain English module name with zero abbreviations.
    pub name_plain: &'static str,
    /// Shop-technician module name.
    pub name_technical: &'static str,
    /// Owning vehicle system group.
    pub group: VehicleModuleGroup,
    /// Common 11-bit ISO 15765-4 / UDS request CAN ID when standardized.
    pub default_can_tx_id: Option<u16>,
    /// Common bus where this module is addressed during all-module scans.
    pub default_bus: VehicleBusKind,
}

static VEHICLE_MODULES: &[VehicleModuleSpec] = &[
    VehicleModuleSpec {
        code: "PCM",
        aliases: &["ECM", "ECU", "DME", "ENGINE"],
        name_plain: "Engine and Transmission Computer",
        name_technical: "Powertrain Control Module",
        group: VehicleModuleGroup::Powertrain,
        default_can_tx_id: Some(0x7E0),
        default_bus: VehicleBusKind::HsCan,
    },
    VehicleModuleSpec {
        code: "TCM",
        aliases: &["TCU", "EGS", "TRANS"],
        name_plain: "Transmission Computer",
        name_technical: "Transmission Control Module",
        group: VehicleModuleGroup::Powertrain,
        default_can_tx_id: Some(0x7E1),
        default_bus: VehicleBusKind::HsCan,
    },
    VehicleModuleSpec {
        code: "AWD",
        aliases: &["PTU", "TCC", "4WD"],
        name_plain: "All-Wheel Drive Computer",
        name_technical: "All-Wheel Drive Module",
        group: VehicleModuleGroup::Powertrain,
        default_can_tx_id: Some(0x703),
        default_bus: VehicleBusKind::HsCan,
    },
    VehicleModuleSpec {
        code: "ABS",
        aliases: &["ESC", "ESP", "DSC", "VSC"],
        name_plain: "Anti-Lock Braking Computer",
        name_technical: "Anti-Lock Braking System Module",
        group: VehicleModuleGroup::ChassisAndSafety,
        default_can_tx_id: Some(0x760),
        default_bus: VehicleBusKind::HsCan,
    },
    VehicleModuleSpec {
        code: "RCM",
        aliases: &["SRS", "AIRBAG", "ORC", "SDM"],
        name_plain: "Airbag and Seatbelt Safety Computer",
        name_technical: "Restraint Control Module",
        group: VehicleModuleGroup::ChassisAndSafety,
        default_can_tx_id: Some(0x737),
        default_bus: VehicleBusKind::HsCan,
    },
    VehicleModuleSpec {
        code: "PSCM",
        aliases: &["EPS", "EPAS"],
        name_plain: "Electric Power Steering Computer",
        name_technical: "Power Steering Control Module",
        group: VehicleModuleGroup::ChassisAndSafety,
        default_can_tx_id: Some(0x730),
        default_bus: VehicleBusKind::HsCan,
    },
    VehicleModuleSpec {
        code: "PAM",
        aliases: &["PDC", "PARK"],
        name_plain: "Parking Sensor Computer",
        name_technical: "Parking Aid Module",
        group: VehicleModuleGroup::ChassisAndSafety,
        default_can_tx_id: Some(0x736),
        default_bus: VehicleBusKind::MsCan,
    },
    VehicleModuleSpec {
        code: "IPMA",
        aliases: &["ADAS", "FCM"],
        name_plain: "Forward Camera Safety Computer",
        name_technical: "Image Processing Module A",
        group: VehicleModuleGroup::ChassisAndSafety,
        default_can_tx_id: Some(0x706),
        default_bus: VehicleBusKind::HsCan,
    },
    VehicleModuleSpec {
        code: "BCM",
        aliases: &["BCMII", "BCMB", "GEM", "SJB", "FEM", "BDC"],
        name_plain: "Body Electrical Computer",
        name_technical: "Body Control Module",
        group: VehicleModuleGroup::BodyAndComfort,
        default_can_tx_id: Some(0x726),
        default_bus: VehicleBusKind::HsCan,
    },
    VehicleModuleSpec {
        code: "RGTM",
        aliases: &["PLG", "LTM", "TRUNK"],
        name_plain: "Power Liftgate and Trunk Computer",
        name_technical: "Rear Gate and Trunk Module",
        group: VehicleModuleGroup::BodyAndComfort,
        default_can_tx_id: Some(0x775),
        default_bus: VehicleBusKind::MsCan,
    },
    VehicleModuleSpec {
        code: "HVAC",
        aliases: &["DATC", "EATC", "CLIMATE"],
        name_plain: "Heating and Air Conditioning Computer",
        name_technical: "Heating Ventilation and Air Conditioning Module",
        group: VehicleModuleGroup::BodyAndComfort,
        default_can_tx_id: Some(0x733),
        default_bus: VehicleBusKind::MsCan,
    },
    VehicleModuleSpec {
        code: "DDM",
        aliases: &["DRV_DOOR"],
        name_plain: "Driver Door Computer",
        name_technical: "Driver Door Module",
        group: VehicleModuleGroup::BodyAndComfort,
        default_can_tx_id: Some(0x740),
        default_bus: VehicleBusKind::MsCan,
    },
    VehicleModuleSpec {
        code: "PDM",
        aliases: &["PASS_DOOR"],
        name_plain: "Passenger Door Computer",
        name_technical: "Passenger Door Module",
        group: VehicleModuleGroup::BodyAndComfort,
        default_can_tx_id: Some(0x741),
        default_bus: VehicleBusKind::MsCan,
    },
    VehicleModuleSpec {
        code: "SCCM",
        aliases: &["SAS", "CLOCKSPRING"],
        name_plain: "Steering Column Switches Computer",
        name_technical: "Steering Column Control Module",
        group: VehicleModuleGroup::BodyAndComfort,
        default_can_tx_id: Some(0x724),
        default_bus: VehicleBusKind::HsCan,
    },
    VehicleModuleSpec {
        code: "IPC",
        aliases: &["IC", "KOMBI", "CLUSTER"],
        name_plain: "Dashboard Instrument Cluster",
        name_technical: "Instrument Panel Control Module",
        group: VehicleModuleGroup::InstrumentAndInfotainment,
        default_can_tx_id: Some(0x720),
        default_bus: VehicleBusKind::HsCan,
    },
    VehicleModuleSpec {
        code: "APIM",
        aliases: &["SYNC", "HU", "INFOTAINMENT"],
        name_plain: "Touchscreen and Infotainment Computer",
        name_technical: "Accessory Protocol Interface Module",
        group: VehicleModuleGroup::InstrumentAndInfotainment,
        default_can_tx_id: Some(0x7D0),
        default_bus: VehicleBusKind::HsCan,
    },
    VehicleModuleSpec {
        code: "ACM",
        aliases: &["RADIO", "AUDIO", "AMP"],
        name_plain: "Radio and Audio Computer",
        name_technical: "Audio Control Module",
        group: VehicleModuleGroup::InstrumentAndInfotainment,
        default_can_tx_id: Some(0x727),
        default_bus: VehicleBusKind::MsCan,
    },
    VehicleModuleSpec {
        code: "FCIM",
        aliases: &["FCDIM", "BEZEL"],
        name_plain: "Center Dashboard Buttons Computer",
        name_technical: "Front Controls Interface Module",
        group: VehicleModuleGroup::InstrumentAndInfotainment,
        default_can_tx_id: Some(0x7A7),
        default_bus: VehicleBusKind::MsCan,
    },
    VehicleModuleSpec {
        code: "GWM",
        aliases: &["CGW", "GATEWAY", "SGW"],
        name_plain: "Central Vehicle Network Gateway",
        name_technical: "Gateway Module",
        group: VehicleModuleGroup::NetworkAndGateway,
        default_can_tx_id: Some(0x716),
        default_bus: VehicleBusKind::HsCan,
    },
    VehicleModuleSpec {
        code: "BMS",
        aliases: &["BECM", "HVBM"],
        name_plain: "High-Voltage Battery Computer",
        name_technical: "Battery Energy Control Module",
        group: VehicleModuleGroup::ElectricAndHybrid,
        default_can_tx_id: Some(0x7E4),
        default_bus: VehicleBusKind::HsCan,
    },
];

/// Returns all built-in universal vehicle ECU module definitions.
#[must_use]
pub const fn all_vehicle_modules() -> &'static [VehicleModuleSpec] {
    VEHICLE_MODULES
}

/// Looks up a [`VehicleModuleSpec`] by canonical code or alias, case-insensitively.
#[must_use]
pub fn lookup_vehicle_module(raw: &str) -> Option<&'static VehicleModuleSpec> {
    let up = raw.trim().to_ascii_uppercase();
    if up.is_empty() {
        return None;
    }
    VEHICLE_MODULES.iter().find(|spec| {
        spec.code == up
            || spec.aliases.contains(&up.as_str())
            || spec.name_technical.eq_ignore_ascii_case(raw.trim())
    })
}

/// One ECU module entry inside an all-system Health Report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModuleHealthEntry {
    /// Canonical module code such as `"PCM"`, `"BCM"`, `"RCM"`, or `"ABS"`.
    pub code: String,
    /// Plain English module name.
    pub name_plain: String,
    /// Shop-technician module name.
    pub name_technical: String,
    /// System group label in Plain English.
    pub group_plain: &'static str,
    /// Number of fault codes reported by this module.
    pub dtc_count: usize,
    /// Whether this module reported zero fault codes (`Normal`) or one or more (`Abnormal`).
    pub is_normal: bool,
    /// Parsed OBD-II / UDS fault codes belonging to this module.
    pub parsed_dtcs: Vec<ParsedDtc>,
}

/// Builds a deterministic all-system Health Report grouping faults across ECU modules.
///
/// Abnormal modules (with one or more DTCs) sort first, followed by normal modules
/// listed in `scanned_modules`.
#[must_use]
pub fn build_module_health_report(
    faults: &[FaultCode],
    scanned_modules: &[&str],
) -> Vec<ModuleHealthEntry> {
    let mut grouped: BTreeMap<String, Vec<ParsedDtc>> = BTreeMap::new();
    for mod_code in scanned_modules {
        let canonical = lookup_vehicle_module(mod_code).map_or_else(
            || mod_code.trim().to_ascii_uppercase(),
            |m| m.code.to_owned(),
        );
        if !canonical.is_empty() {
            grouped.entry(canonical).or_default();
        }
    }

    for fault in faults {
        let raw_mod = fault.module().unwrap_or("PCM");
        let canonical = lookup_vehicle_module(raw_mod).map_or_else(
            || raw_mod.trim().to_ascii_uppercase(),
            |m| m.code.to_owned(),
        );
        let entry = grouped.entry(canonical).or_default();
        if let Some(parsed) = parse_dtc(fault.code()) {
            entry.push(parsed);
        }
    }

    let mut entries: Vec<ModuleHealthEntry> = grouped
        .into_iter()
        .map(|(code, parsed_dtcs)| {
            let (name_plain, name_technical, group_plain) = lookup_vehicle_module(&code)
                .map_or_else(
                    || {
                        (
                            format!("{code} Vehicle Computer"),
                            format!("{code} Module"),
                            "Other Vehicle Systems",
                        )
                    },
                    |spec| {
                        (
                            spec.name_plain.to_owned(),
                            spec.name_technical.to_owned(),
                            spec.group.label_plain(),
                        )
                    },
                );
            let dtc_count = parsed_dtcs.len();
            ModuleHealthEntry {
                code,
                name_plain,
                name_technical,
                group_plain,
                dtc_count,
                is_normal: dtc_count == 0,
                parsed_dtcs,
            }
        })
        .collect();

    entries.sort_by(|a, b| {
        a.is_normal
            .cmp(&b.is_normal)
            .then_with(|| a.code.cmp(&b.code))
    });
    entries
}
