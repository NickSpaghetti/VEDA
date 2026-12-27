#![forbid(unsafe_code)]

//! Vehicle build profile models, archetype presets, and baseline comparisons.
//!
//! Covers zero-Googling archetype presets, Known-Good Baseline readiness
//! evaluation, and baseline drift comparison. All physical targets use
//! canonical SI units: `kPa`, `lambda`, `rpm`, and `degC`, matching the 3NF
//! `vehicle_build_profiles` and `vehicle_baselines` tables so stock and
//! modified builds are evaluated against accurate targets rather than generic
//! guesses.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::analysis::{
    CanonicalChannel, DrivingPhase, SessionAnalysis, classify_driving_phases,
    resolve_canonical_channel,
};
use crate::frame::FrameIndex;
use crate::health::{HealthStatus, evaluate_first_look_health_with_profile};
use crate::session::Session;
use crate::unit::Unit;

/// Primary fuel type for a vehicle build profile.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FuelType {
    /// Standard pump gasoline, typically 87 to 93 AKI.
    #[default]
    Gasoline,
    /// High-ethanol blend at roughly 85% ethanol.
    E85,
    /// Flex-fuel sensor-equipped build.
    FlexFuel,
    /// Compression-ignition diesel.
    Diesel,
    /// High-octane unleaded or leaded race fuel.
    RaceGas,
    /// Methanol fuel system.
    Methanol,
    /// Compressed natural gas.
    Cng,
    /// Liquefied petroleum gas.
    Lpg,
}

impl FuelType {
    /// Canonical database / wire string identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Gasoline => "gasoline",
            Self::E85 => "e85",
            Self::FlexFuel => "flex_fuel",
            Self::Diesel => "diesel",
            Self::RaceGas => "race_gas",
            Self::Methanol => "methanol",
            Self::Cng => "cng",
            Self::Lpg => "lpg",
        }
    }

    /// Parses a canonical fuel type string.
    #[must_use]
    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "gasoline" => Some(Self::Gasoline),
            "e85" => Some(Self::E85),
            "flex_fuel" => Some(Self::FlexFuel),
            "diesel" => Some(Self::Diesel),
            "race_gas" => Some(Self::RaceGas),
            "methanol" => Some(Self::Methanol),
            "cng" => Some(Self::Cng),
            "lpg" => Some(Self::Lpg),
            _ => None,
        }
    }

    /// Human-readable label with zero abbreviations for UI forms.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Gasoline => "Pump Gasoline",
            Self::E85 => "E85 Ethanol",
            Self::FlexFuel => "Flex Fuel",
            Self::Diesel => "Diesel",
            Self::RaceGas => "Race Gasoline",
            Self::Methanol => "Methanol",
            Self::Cng => "Compressed Natural Gas",
            Self::Lpg => "Propane / Autogas",
        }
    }
}

/// Engine induction configuration.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InductionType {
    /// Naturally aspirated.
    #[default]
    Na,
    /// Single turbocharger.
    Turbo,
    /// Twin turbochargers.
    TwinTurbo,
    /// Mechanical supercharger.
    Supercharged,
    /// Supercharger plus turbocharger.
    Twincharged,
}

impl InductionType {
    /// Canonical database / wire string identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Na => "na",
            Self::Turbo => "turbo",
            Self::TwinTurbo => "twin_turbo",
            Self::Supercharged => "supercharged",
            Self::Twincharged => "twincharged",
        }
    }

    /// Parses a canonical induction type string.
    #[must_use]
    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "na" => Some(Self::Na),
            "turbo" => Some(Self::Turbo),
            "twin_turbo" => Some(Self::TwinTurbo),
            "supercharged" => Some(Self::Supercharged),
            "twincharged" => Some(Self::Twincharged),
            _ => None,
        }
    }

    /// Human-readable label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Na => "Naturally Aspirated",
            Self::Turbo => "Single Turbocharged",
            Self::TwinTurbo => "Twin Turbocharged",
            Self::Supercharged => "Supercharged",
            Self::Twincharged => "Twincharged",
        }
    }

    /// Returns `true` if the build uses forced induction.
    #[must_use]
    pub const fn is_forced_induction(self) -> bool {
        !matches!(self, Self::Na)
    }
}

/// Fuel delivery architecture.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FuelingArchitecture {
    /// Port fuel injection, typically 250 to 450 kPa rail pressure.
    #[default]
    Pfi,
    /// Gasoline direct injection, typically 3,000 to 25,000 kPa rail pressure.
    Gdi,
    /// Combined port + direct injection.
    DualPfiGdi,
    /// Common-rail direct-injection diesel, typically 30,000 to 250,000 kPa.
    DieselCrdi,
    /// Throttle-body injection.
    Tbi,
    /// Carbureted fuel system.
    Carbureted,
}

impl FuelingArchitecture {
    /// Canonical database / wire string identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pfi => "pfi",
            Self::Gdi => "gdi",
            Self::DualPfiGdi => "dual_pfi_gdi",
            Self::DieselCrdi => "diesel_crdi",
            Self::Tbi => "tbi",
            Self::Carbureted => "carbureted",
        }
    }

    /// Parses a canonical fueling architecture string.
    #[must_use]
    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pfi" => Some(Self::Pfi),
            "gdi" => Some(Self::Gdi),
            "dual_pfi_gdi" => Some(Self::DualPfiGdi),
            "diesel_crdi" => Some(Self::DieselCrdi),
            "tbi" => Some(Self::Tbi),
            "carbureted" => Some(Self::Carbureted),
            _ => None,
        }
    }

    /// Human-readable label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Pfi => "Port Fuel Injection",
            Self::Gdi => "Gasoline Direct Injection",
            Self::DualPfiGdi => "Dual Port and Direct Injection",
            Self::DieselCrdi => "Common-Rail Diesel Injection",
            Self::Tbi => "Throttle-Body Injection",
            Self::Carbureted => "Carbureted",
        }
    }

    /// Returns `true` if this architecture uses high-pressure direct injection.
    #[must_use]
    pub const fn is_high_pressure_di(self) -> bool {
        matches!(self, Self::Gdi | Self::DualPfiGdi | Self::DieselCrdi)
    }
}

/// Provenance of a vehicle build profile.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileSource {
    /// Entered or customized manually by the user.
    #[default]
    Manual,
    /// Populated from a built-in zero-Googling archetype preset.
    ArchetypePreset,
    /// Initial hint derived from offline VIN decode.
    VinHint,
    /// Populated from an optional external TOML vehicle spec Data Pack.
    DataPack,
}

impl ProfileSource {
    /// Canonical database / wire string identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::ArchetypePreset => "archetype_preset",
            Self::VinHint => "vin_hint",
            Self::DataPack => "data_pack",
        }
    }

    /// Parses a canonical profile source string.
    #[must_use]
    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "manual" => Some(Self::Manual),
            "archetype_preset" => Some(Self::ArchetypePreset),
            "vin_hint" => Some(Self::VinHint),
            "data_pack" => Some(Self::DataPack),
            _ => None,
        }
    }
}

/// Canonical SI vehicle build profile targets mirroring 3NF `vehicle_build_profiles`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VehicleBuildProfile {
    /// Human-readable revision label such as `"Stock"` or `"Stage 1 Pump 93"`.
    pub label: String,
    /// Primary fuel type.
    pub fuel_type: FuelType,
    /// Optional North American AKI octane rating in `80..=120`.
    pub fuel_octane_aki: Option<i32>,
    /// Optional ethanol percentage in `0.0..=100.0`.
    pub ethanol_content_pct: Option<f64>,
    /// Induction architecture.
    pub induction_type: InductionType,
    /// Fueling architecture.
    pub fueling_architecture: FuelingArchitecture,
    /// Origin of this profile.
    pub profile_source: ProfileSource,
    /// Preset or Data Pack key when `profile_source` is `ArchetypePreset` or `DataPack`.
    pub preset_key: Option<String>,
    /// Optional Data Pack version string.
    pub preset_version: Option<String>,
    /// Gauge boost target above barometric pressure in `kPa`, or `None` for NA.
    pub target_boost_gauge_kpa: Option<f64>,
    /// Target cruise `lambda` equivalence ratio where `1.00` is stoichiometric.
    pub target_cruise_lambda: Option<f64>,
    /// Target wide-open-throttle `lambda` equivalence ratio.
    pub target_wot_lambda: Option<f64>,
    /// Target base / warm-idle fuel rail pressure in `kPa`.
    pub target_frp_idle_kpa: Option<f64>,
    /// Target wide-open-throttle fuel rail pressure in `kPa`.
    pub target_frp_wot_kpa: Option<f64>,
    /// Target warm closed-loop idle speed in `rpm`.
    pub idle_rpm_target: Option<i32>,
    /// Engine redline / fuel-cut ceiling in `rpm`.
    pub redline_rpm: Option<i32>,
    /// Thermostat opening temperature in degrees Celsius.
    pub thermostat_open_c: Option<f64>,
    /// Safe intake air temperature ceiling in degrees Celsius.
    pub max_iat_c: Option<f64>,
    /// Optional build notes such as mod list, injector size, and tuner notes.
    pub notes: Option<String>,
}

impl VehicleBuildProfile {
    /// Validates domain and cross-column invariants for this build profile.
    ///
    /// Mirrors the 3NF `CHECK` constraints so invalid profiles are rejected with
    /// a clear user message before hitting the database.
    ///
    /// # Errors
    ///
    /// Returns a human-readable validation error string if any invariant fails.
    #[expect(
        clippy::too_many_lines,
        reason = "flat domain and cross-column invariant checks mirroring 3NF CHECK constraints"
    )]
    pub fn validate(&self) -> Result<(), String> {
        if self.label.trim().is_empty() {
            return Err("Build profile label is required.".to_owned());
        }
        if let Some(oct) = self.fuel_octane_aki
            && !(80..=120).contains(&oct)
        {
            return Err("Fuel octane must be between 80 and 120 AKI.".to_owned());
        }
        if let Some(eth) = self.ethanol_content_pct
            && (!eth.is_finite() || !(0.0..=100.0).contains(&eth))
        {
            return Err("Ethanol percentage must be between 0 and 100.".to_owned());
        }
        if let Some(boost) = self.target_boost_gauge_kpa {
            if !self.induction_type.is_forced_induction() {
                return Err(
                    "Naturally aspirated builds cannot set a boost pressure target.".to_owned(),
                );
            }
            if !boost.is_finite() || !(0.0..=600.0).contains(&boost) {
                return Err("Target boost must be between 0 and 600 kilopascals.".to_owned());
            }
        }
        if let Some(c_lam) = self.target_cruise_lambda
            && (!c_lam.is_finite() || !(0.70..=1.50).contains(&c_lam))
        {
            return Err("Target cruise lambda must be between 0.70 and 1.50.".to_owned());
        }
        if let Some(w_lam) = self.target_wot_lambda
            && (!w_lam.is_finite() || !(0.55..=1.25).contains(&w_lam))
        {
            return Err("Target full-throttle lambda must be between 0.55 and 1.25.".to_owned());
        }
        if let (Some(c_lam), Some(w_lam)) = (self.target_cruise_lambda, self.target_wot_lambda)
            && w_lam > c_lam
        {
            return Err(
                "Target full-throttle lambda cannot be leaner than cruise lambda.".to_owned(),
            );
        }
        if let Some(frp_i) = self.target_frp_idle_kpa
            && (!frp_i.is_finite() || frp_i <= 0.0 || frp_i > 300_000.0)
        {
            return Err("Base fuel pressure must be between 1 and 300,000 kilopascals.".to_owned());
        }
        if let Some(frp_w) = self.target_frp_wot_kpa
            && (!frp_w.is_finite() || frp_w <= 0.0 || frp_w > 300_000.0)
        {
            return Err(
                "Full-throttle fuel pressure must be between 1 and 300,000 kilopascals.".to_owned(),
            );
        }
        if let (Some(frp_i), Some(frp_w)) = (self.target_frp_idle_kpa, self.target_frp_wot_kpa)
            && frp_w < frp_i
        {
            return Err(
                "Full-throttle fuel pressure cannot be lower than base idle fuel pressure."
                    .to_owned(),
            );
        }
        if let Some(idle) = self.idle_rpm_target
            && !(300..=2_500).contains(&idle)
        {
            return Err("Target idle speed must be between 300 and 2,500 RPM.".to_owned());
        }
        if let Some(red) = self.redline_rpm
            && !(2_000..=20_000).contains(&red)
        {
            return Err("Redline must be between 2,000 and 20,000 RPM.".to_owned());
        }
        if let (Some(idle), Some(red)) = (self.idle_rpm_target, self.redline_rpm)
            && red <= idle
        {
            return Err("Redline must be higher than target idle speed.".to_owned());
        }
        if let Some(t) = self.thermostat_open_c
            && (!t.is_finite() || !(50.0..=120.0).contains(&t))
        {
            return Err(
                "Thermostat opening temperature must be between 50 and 120 degrees Celsius."
                    .to_owned(),
            );
        }
        if let Some(iat) = self.max_iat_c
            && (!iat.is_finite() || !(20.0..=150.0).contains(&iat))
        {
            return Err(
                "Maximum intake air temperature must be between 20 and 150 degrees Celsius."
                    .to_owned(),
            );
        }
        match self.profile_source {
            ProfileSource::ArchetypePreset | ProfileSource::DataPack => {
                if self
                    .preset_key
                    .as_deref()
                    .is_none_or(|k| k.trim().is_empty())
                {
                    return Err("Preset profiles require a non-empty preset key.".to_owned());
                }
            }
            ProfileSource::Manual | ProfileSource::VinHint => {
                if self.preset_key.is_some() || self.preset_version.is_some() {
                    return Err("Manual profiles must not carry an external preset key.".to_owned());
                }
            }
        }
        Ok(())
    }
}

/// Built-in zero-Googling archetype preset descriptor.
#[derive(Debug, Clone, Serialize)]
pub struct ArchetypePreset {
    /// Stable preset key stored in `vehicle_build_profiles.preset_key`.
    pub key: &'static str,
    /// Display name shown in the one-click preset picker.
    pub name: &'static str,
    /// Plain English explanation of which vehicles match this preset.
    pub summary: &'static str,
    /// Pre-populated canonical SI build profile.
    pub profile: VehicleBuildProfile,
}

/// Returns the built-in zero-Googling vehicle build archetype presets.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "declarative catalog of 6 built-in zero-Googling vehicle build presets"
)]
pub fn archetype_presets() -> Vec<ArchetypePreset> {
    vec![
        ArchetypePreset {
            key: "archetype/stock-na-pump",
            name: "Stock Naturally Aspirated (Pump Gas)",
            summary: "Everyday non-turbo gasoline engine with port fuel injection.",
            profile: VehicleBuildProfile {
                label: "Stock Naturally Aspirated".to_owned(),
                fuel_type: FuelType::Gasoline,
                fuel_octane_aki: Some(87),
                ethanol_content_pct: Some(10.0),
                induction_type: InductionType::Na,
                fueling_architecture: FuelingArchitecture::Pfi,
                profile_source: ProfileSource::ArchetypePreset,
                preset_key: Some("archetype/stock-na-pump".to_owned()),
                preset_version: Some("1.0.0".to_owned()),
                target_boost_gauge_kpa: None,
                target_cruise_lambda: Some(1.00),
                target_wot_lambda: Some(0.88),
                target_frp_idle_kpa: Some(350.0),
                target_frp_wot_kpa: Some(380.0),
                idle_rpm_target: Some(750),
                redline_rpm: Some(6_500),
                thermostat_open_c: Some(88.0),
                max_iat_c: Some(65.0),
                notes: None,
            },
        },
        ArchetypePreset {
            key: "archetype/stock-turbo-gdi",
            name: "Stock Turbo Direct-Injection (Pump 91/93)",
            summary: "Modern factory turbocharged gasoline direct-injection engine.",
            profile: VehicleBuildProfile {
                label: "Stock Turbo Direct-Injection".to_owned(),
                fuel_type: FuelType::Gasoline,
                fuel_octane_aki: Some(91),
                ethanol_content_pct: Some(10.0),
                induction_type: InductionType::Turbo,
                fueling_architecture: FuelingArchitecture::Gdi,
                profile_source: ProfileSource::ArchetypePreset,
                preset_key: Some("archetype/stock-turbo-gdi".to_owned()),
                preset_version: Some("1.0.0".to_owned()),
                target_boost_gauge_kpa: Some(120.0),
                target_cruise_lambda: Some(1.00),
                target_wot_lambda: Some(0.82),
                target_frp_idle_kpa: Some(4_500.0),
                target_frp_wot_kpa: Some(18_000.0),
                idle_rpm_target: Some(750),
                redline_rpm: Some(6_500),
                thermostat_open_c: Some(90.0),
                max_iat_c: Some(60.0),
                notes: None,
            },
        },
        ArchetypePreset {
            key: "archetype/tuned-turbo-pfi-pump",
            name: "Modified Turbo Port-Injected (Pump 93)",
            summary: "Tuned turbocharged engine with port injection and 1:1 rising-rate fuel pressure.",
            profile: VehicleBuildProfile {
                label: "Modified Turbo PFI (Pump 93)".to_owned(),
                fuel_type: FuelType::Gasoline,
                fuel_octane_aki: Some(93),
                ethanol_content_pct: Some(10.0),
                induction_type: InductionType::Turbo,
                fueling_architecture: FuelingArchitecture::Pfi,
                profile_source: ProfileSource::ArchetypePreset,
                preset_key: Some("archetype/tuned-turbo-pfi-pump".to_owned()),
                preset_version: Some("1.0.0".to_owned()),
                target_boost_gauge_kpa: Some(150.0),
                target_cruise_lambda: Some(1.00),
                target_wot_lambda: Some(0.79),
                target_frp_idle_kpa: Some(300.0),
                target_frp_wot_kpa: Some(450.0),
                idle_rpm_target: Some(850),
                redline_rpm: Some(7_200),
                thermostat_open_c: Some(82.0),
                max_iat_c: Some(55.0),
                notes: None,
            },
        },
        ArchetypePreset {
            key: "archetype/tuned-turbo-e85",
            name: "Modified Turbo E85 Ethanol",
            summary: "High-boost turbocharged build tuned for E85 ethanol fuel.",
            profile: VehicleBuildProfile {
                label: "Modified Turbo E85".to_owned(),
                fuel_type: FuelType::E85,
                fuel_octane_aki: Some(105),
                ethanol_content_pct: Some(85.0),
                induction_type: InductionType::Turbo,
                fueling_architecture: FuelingArchitecture::Pfi,
                profile_source: ProfileSource::ArchetypePreset,
                preset_key: Some("archetype/tuned-turbo-e85".to_owned()),
                preset_version: Some("1.0.0".to_owned()),
                target_boost_gauge_kpa: Some(180.0),
                target_cruise_lambda: Some(1.00),
                target_wot_lambda: Some(0.78),
                target_frp_idle_kpa: Some(300.0),
                target_frp_wot_kpa: Some(480.0),
                idle_rpm_target: Some(900),
                redline_rpm: Some(7_500),
                thermostat_open_c: Some(82.0),
                max_iat_c: Some(55.0),
                notes: None,
            },
        },
        ArchetypePreset {
            key: "archetype/supercharged-pump",
            name: "Supercharged (Pump 93)",
            summary: "Belt-driven supercharged gasoline engine with intercooled boost.",
            profile: VehicleBuildProfile {
                label: "Supercharged (Pump 93)".to_owned(),
                fuel_type: FuelType::Gasoline,
                fuel_octane_aki: Some(93),
                ethanol_content_pct: Some(10.0),
                induction_type: InductionType::Supercharged,
                fueling_architecture: FuelingArchitecture::Pfi,
                profile_source: ProfileSource::ArchetypePreset,
                preset_key: Some("archetype/supercharged-pump".to_owned()),
                preset_version: Some("1.0.0".to_owned()),
                target_boost_gauge_kpa: Some(90.0),
                target_cruise_lambda: Some(1.00),
                target_wot_lambda: Some(0.80),
                target_frp_idle_kpa: Some(350.0),
                target_frp_wot_kpa: Some(440.0),
                idle_rpm_target: Some(800),
                redline_rpm: Some(6_800),
                thermostat_open_c: Some(85.0),
                max_iat_c: Some(65.0),
                notes: None,
            },
        },
        ArchetypePreset {
            key: "archetype/diesel-crdi",
            name: "Common-Rail Turbo Diesel",
            summary: "Turbocharged compression-ignition diesel operating lean under load.",
            profile: VehicleBuildProfile {
                label: "Common-Rail Turbo Diesel".to_owned(),
                fuel_type: FuelType::Diesel,
                fuel_octane_aki: None,
                ethanol_content_pct: None,
                induction_type: InductionType::Turbo,
                fueling_architecture: FuelingArchitecture::DieselCrdi,
                profile_source: ProfileSource::ArchetypePreset,
                preset_key: Some("archetype/diesel-crdi".to_owned()),
                preset_version: Some("1.0.0".to_owned()),
                target_boost_gauge_kpa: Some(160.0),
                target_cruise_lambda: Some(1.45),
                target_wot_lambda: Some(1.15),
                target_frp_idle_kpa: Some(30_000.0),
                target_frp_wot_kpa: Some(160_000.0),
                idle_rpm_target: Some(750),
                redline_rpm: Some(4_500),
                thermostat_open_c: Some(88.0),
                max_iat_c: Some(70.0),
                notes: None,
            },
        },
    ]
}

/// Looks up a built-in archetype preset by its canonical key.
#[must_use]
pub fn find_archetype_preset(key: &str) -> Option<ArchetypePreset> {
    archetype_presets().into_iter().find(|p| p.key == key)
}

/// Outcome of the Known-Good Baseline Readiness Check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadinessStatus {
    /// Recording passed universal health checks with clean coverage.
    Ready,
    /// Recording has minor `Watch` items or limited phase coverage; pinning is allowed with caution.
    Marginal,
    /// Recording has `Attention` anomalies or active fault codes; requires an explicit override note.
    Overridden,
}

impl ReadinessStatus {
    /// Canonical database string: `ready`, `marginal`, or `overridden`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Marginal => "marginal",
            Self::Overridden => "overridden",
        }
    }
}

/// Deterministic Known-Good Baseline readiness evaluation for a session.
#[derive(Debug, Clone, Serialize)]
pub struct BaselineReadiness {
    /// Recommended readiness tier: `Ready`, `Marginal`, or `Overridden`.
    pub status: ReadinessStatus,
    /// Deterministic quality and coverage score in `0..=100`.
    pub score: i32,
    /// Whether an explicit override reason is required before pinning.
    pub requires_override: bool,
    /// Total duration spent in warm idle in milliseconds.
    pub warm_idle_duration_ms: i64,
    /// Total duration spent in steady cruise in milliseconds.
    pub cruise_duration_ms: i64,
    /// Total duration spent in acceleration or boost in milliseconds.
    pub wot_duration_ms: i64,
    /// Count of First-Look checks returning `HealthStatus::Attention`.
    pub attention_check_count: i32,
    /// Count of First-Look checks returning `HealthStatus::Watch`.
    pub watch_check_count: i32,
    /// Count of stored fault codes on the recording.
    pub active_dtc_count: i32,
    /// Plain English summary notes for the owner.
    pub reasons_plain: Vec<String>,
    /// Technical summary notes for diagnosticians.
    pub reasons_technical: Vec<String>,
}

/// Evaluates whether `session` can serve as a Known-Good Baseline recording.
///
/// Checks health status, operating-phase coverage, and stored fault codes.
#[must_use]
pub fn evaluate_baseline_readiness(
    session: &Session,
    analysis: &SessionAnalysis,
    profile: Option<&VehicleBuildProfile>,
) -> BaselineReadiness {
    let checks = evaluate_first_look_health_with_profile(session, analysis, profile);
    let regions = classify_driving_phases(session, analysis);

    let mut warm_idle_ms = 0i64;
    let mut cruise_ms = 0i64;
    let mut wot_ms = 0i64;
    for r in &regions {
        let dur = i64::from(r.end_ms.saturating_sub(r.start_ms));
        match r.phase {
            DrivingPhase::Idle => warm_idle_ms = warm_idle_ms.saturating_add(dur),
            DrivingPhase::Cruise => cruise_ms = cruise_ms.saturating_add(dur),
            DrivingPhase::Acceleration | DrivingPhase::Boost => {
                wot_ms = wot_ms.saturating_add(dur);
            }
            DrivingPhase::KeyOn => {}
        }
    }

    let mut attention_count = 0i32;
    let mut watch_count = 0i32;
    let mut reasons_plain = Vec::new();
    let mut reasons_technical = Vec::new();

    for c in &checks {
        match c.status {
            HealthStatus::Attention => {
                attention_count += 1;
                reasons_plain.push(format!("Needs attention: {}", c.title_plain));
                reasons_technical.push(format!("Attention: {}", c.title_technical));
            }
            HealthStatus::Watch => {
                watch_count += 1;
                reasons_plain.push(format!("Worth watching: {}", c.title_plain));
                reasons_technical.push(format!("Watch: {}", c.title_technical));
            }
            HealthStatus::Normal | HealthStatus::InsufficientData | HealthStatus::NotRecorded => {}
        }
    }

    let active_dtc_count = i32::try_from(session.faults().len()).unwrap_or(i32::MAX);
    if active_dtc_count > 0 {
        reasons_plain.push(format!(
            "This recording contains {active_dtc_count} stored trouble code(s)."
        ));
        reasons_technical.push(format!(
            "Session has {active_dtc_count} active/stored DTC(s)."
        ));
    }

    let mut score = 100i32;
    score -= attention_count * 35;
    score -= watch_count * 12;
    if active_dtc_count > 0 {
        score -= 25;
    }
    if warm_idle_ms < 5_000 && cruise_ms < 5_000 {
        score -= 10;
        reasons_plain.push(
            "Short drive coverage: include at least a few seconds of warm idle or steady cruise for a stronger baseline."
                .to_owned(),
        );
        reasons_technical.push("Limited Idle/Cruise duration (< 5s each).".to_owned());
    }
    score = score.clamp(0, 100);

    let requires_override = attention_count > 0 || active_dtc_count > 0;
    let status = if requires_override {
        ReadinessStatus::Overridden
    } else if watch_count > 0 || score < 85 {
        ReadinessStatus::Marginal
    } else {
        ReadinessStatus::Ready
    };

    if reasons_plain.is_empty() {
        reasons_plain.push(
            "All recorded first-look health checks look clean with zero stored trouble codes."
                .to_owned(),
        );
        reasons_technical.push("All recorded First-Look checks Normal; 0 DTCs.".to_owned());
    }

    BaselineReadiness {
        status,
        score,
        requires_override,
        warm_idle_duration_ms: warm_idle_ms,
        cruise_duration_ms: cruise_ms,
        wot_duration_ms: wot_ms,
        attention_check_count: attention_count,
        watch_check_count: watch_count,
        active_dtc_count,
        reasons_plain,
        reasons_technical,
    }
}

/// Direction of drift for one baseline comparison row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriftSeverity {
    /// Within expected run-to-run variation.
    Stable,
    /// Noticeable shift worth monitoring.
    Watch,
    /// Significant drift away from the vehicle's Known-Good Baseline.
    Drifted,
}

/// One metric row comparing the current recording against the Known-Good Baseline.
#[derive(Debug, Clone, Serialize)]
pub struct BaselineDriftRow {
    /// Plain English metric name.
    pub label_plain: String,
    /// Technical metric name.
    pub label_technical: String,
    /// Formatted value from the Known-Good Baseline recording.
    pub baseline_value: String,
    /// Formatted value from the current recording.
    pub current_value: String,
    /// Signed delta string such as `"+4.2%"` or `"-18 kPa"`.
    pub delta_text: String,
    /// Drift severity tier.
    pub severity: DriftSeverity,
    /// Plain English note explaining what the shift means.
    pub note_plain: String,
    /// Technical note.
    pub note_technical: String,
}

/// Structured comparison between a current recording and a vehicle's Known-Good Baseline.
#[derive(Debug, Clone, Serialize)]
pub struct BaselineComparison {
    /// Individual metric drift rows.
    pub rows: Vec<BaselineDriftRow>,
    /// Count of `Drifted` rows.
    pub drifted_count: usize,
    /// Count of `Watch` rows.
    pub watch_count: usize,
}

fn to_kpa(val: f64, unit: &Unit) -> f64 {
    let u = unit.as_str().trim().to_ascii_lowercase();
    if u == "psi" {
        val * 6.894_757
    } else if u == "bar" {
        val * 100.0
    } else if u == "mpa" {
        val * 1_000.0
    } else if u == "pa" {
        val / 1_000.0
    } else {
        val
    }
}

fn to_celsius(val: f64, unit: &Unit) -> f64 {
    let u = unit.as_str().trim().to_ascii_lowercase();
    if matches!(u.as_str(), "degf" | "f" | "°f" | "deg f" | "degree f") {
        (val - 32.0) * (5.0 / 9.0)
    } else {
        val
    }
}

fn channel_peak_kpa(session: &Session, role: CanonicalChannel) -> Option<f64> {
    let ch = resolve_canonical_channel(session, role)?;
    (0..session.frame_count())
        .filter_map(|i| {
            ch.numeric_at(FrameIndex::new(i))
                .map(|v| to_kpa(f64::from(v), ch.unit()))
        })
        .filter(|v| v.is_finite())
        .reduce(f64::max)
}

fn channel_peak_celsius(session: &Session, role: CanonicalChannel) -> Option<f64> {
    let ch = resolve_canonical_channel(session, role)?;
    (0..session.frame_count())
        .filter_map(|i| {
            ch.numeric_at(FrameIndex::new(i))
                .map(|v| to_celsius(f64::from(v), ch.unit()))
        })
        .filter(|v| v.is_finite())
        .reduce(f64::max)
}

fn channel_median(session: &Session, role: CanonicalChannel) -> Option<f64> {
    let ch = resolve_canonical_channel(session, role)?;
    let mut vals: Vec<f64> = (0..session.frame_count())
        .filter_map(|i| ch.numeric_at(FrameIndex::new(i)).map(f64::from))
        .filter(|v| v.is_finite())
        .collect();
    if vals.is_empty() {
        return None;
    }
    vals.sort_by(f64::total_cmp);
    Some(vals[vals.len() / 2])
}

fn mean_cl_trim(analysis: &SessionAnalysis) -> Option<f64> {
    let total_samples: usize = analysis
        .trim_by_airflow
        .iter()
        .map(|b| b.sample_count)
        .sum();
    if total_samples == 0 {
        return None;
    }
    let weighted: f64 = analysis
        .trim_by_airflow
        .iter()
        .map(|b| {
            #[expect(clippy::cast_precision_loss, reason = "sample count fits in f64")]
            let n = b.sample_count as f64;
            b.mean_total * n
        })
        .sum();
    #[expect(clippy::cast_precision_loss, reason = "sample count fits in f64")]
    Some(weighted / (total_samples as f64))
}

/// Compares `current` against a vehicle's pinned `baseline` recording.
///
/// Evaluates drift across fuel trim, peak intake pressure, fuel rail pressure,
/// coolant temperature, and charging voltage.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "sequential comparison across 5 canonical diagnostic domains"
)]
pub fn compare_to_baseline(
    current: &Session,
    current_analysis: &SessionAnalysis,
    baseline: &Session,
    baseline_analysis: &SessionAnalysis,
) -> BaselineComparison {
    let mut rows = Vec::new();

    if let (Some(base_trim), Some(cur_trim)) = (
        mean_cl_trim(baseline_analysis),
        mean_cl_trim(current_analysis),
    ) {
        let delta = cur_trim - base_trim;
        let abs = delta.abs();
        let severity = if abs >= 6.0 {
            DriftSeverity::Drifted
        } else if abs >= 3.0 {
            DriftSeverity::Watch
        } else {
            DriftSeverity::Stable
        };
        let (note_plain, note_technical) = match severity {
            DriftSeverity::Drifted => (
                "Fuel adjustment shifted noticeably from your healthy baseline. Inspect for intake leaks or fuel delivery changes.".to_owned(),
                format!("CL total trim shifted {delta:+.1}% vs baseline; inspect MAF/vacuum/fueling."),
            ),
            DriftSeverity::Watch => (
                "Mild shift in fuel adjustment compared to your baseline drive.".to_owned(),
                format!("CL total trim delta {delta:+.1}% vs baseline."),
            ),
            DriftSeverity::Stable => (
                "Fuel adjustment matches your healthy baseline.".to_owned(),
                "CL total trim consistent with baseline.".to_owned(),
            ),
        };
        rows.push(BaselineDriftRow {
            label_plain: "Closed-loop fuel balance".to_owned(),
            label_technical: "CL Total Fuel Trim (mean)".to_owned(),
            baseline_value: format!("{base_trim:+.1}%"),
            current_value: format!("{cur_trim:+.1}%"),
            delta_text: format!("{delta:+.1}%"),
            severity,
            note_plain,
            note_technical,
        });
    }

    if let (Some(base_map), Some(cur_map)) = (
        channel_peak_kpa(baseline, CanonicalChannel::Map),
        channel_peak_kpa(current, CanonicalChannel::Map),
    ) {
        let delta = cur_map - base_map;
        let abs = delta.abs();
        let severity = if abs >= 20.0 {
            DriftSeverity::Drifted
        } else if abs >= 10.0 {
            DriftSeverity::Watch
        } else {
            DriftSeverity::Stable
        };
        rows.push(BaselineDriftRow {
            label_plain: "Peak intake air pressure".to_owned(),
            label_technical: "Peak Intake MAP".to_owned(),
            baseline_value: format!("{base_map:.1} kPa"),
            current_value: format!("{cur_map:.1} kPa"),
            delta_text: format!("{delta:+.1} kPa"),
            severity,
            note_plain: if severity == DriftSeverity::Stable {
                "Peak intake pressure is in line with your baseline drive.".to_owned()
            } else {
                "Peak intake pressure differs from your baseline (check boost leaks, wastegate control, or throttle load).".to_owned()
            },
            note_technical: format!("Peak MAP delta {delta:+.1} kPa vs baseline."),
        });
    }

    if let (Some(base_frp), Some(cur_frp)) = (
        channel_peak_kpa(baseline, CanonicalChannel::Frp),
        channel_peak_kpa(current, CanonicalChannel::Frp),
    ) && base_frp > 1.0
    {
        let delta = cur_frp - base_frp;
        let pct = (delta / base_frp) * 100.0;
        let severity = if pct <= -15.0 {
            DriftSeverity::Drifted
        } else if pct.abs() >= 10.0 {
            DriftSeverity::Watch
        } else {
            DriftSeverity::Stable
        };
        rows.push(BaselineDriftRow {
            label_plain: "Peak fuel rail pressure".to_owned(),
            label_technical: "Peak FRP".to_owned(),
            baseline_value: format!("{base_frp:.0} kPa"),
            current_value: format!("{cur_frp:.0} kPa"),
            delta_text: format!("{pct:+.1}%"),
            severity,
            note_plain: if severity == DriftSeverity::Drifted {
                "Peak fuel pressure dropped significantly below your baseline drive.".to_owned()
            } else {
                "Fuel pressure is tracking near your baseline drive.".to_owned()
            },
            note_technical: format!("Peak FRP {delta:+.0} kPa ({pct:+.1}%) vs baseline."),
        });
    }

    if let (Some(base_ect), Some(cur_ect)) = (
        channel_peak_celsius(baseline, CanonicalChannel::CoolantTemp),
        channel_peak_celsius(current, CanonicalChannel::CoolantTemp),
    ) {
        let delta = cur_ect - base_ect;
        let severity = if delta >= 8.0 || cur_ect >= 110.0 {
            DriftSeverity::Drifted
        } else if delta.abs() >= 5.0 {
            DriftSeverity::Watch
        } else {
            DriftSeverity::Stable
        };
        rows.push(BaselineDriftRow {
            label_plain: "Peak engine coolant temperature".to_owned(),
            label_technical: "Peak ECT".to_owned(),
            baseline_value: format!("{base_ect:.1} C"),
            current_value: format!("{cur_ect:.1} C"),
            delta_text: format!("{delta:+.1} C"),
            severity,
            note_plain: if severity == DriftSeverity::Drifted {
                "Engine ran noticeably hotter than your baseline drive.".to_owned()
            } else {
                "Engine cooling temperature is consistent with your baseline.".to_owned()
            },
            note_technical: format!("Peak ECT delta {delta:+.1} C vs baseline."),
        });
    }

    if let (Some(base_v), Some(cur_v)) = (
        channel_median(baseline, CanonicalChannel::BatteryVoltage),
        channel_median(current, CanonicalChannel::BatteryVoltage),
    ) {
        let delta = cur_v - base_v;
        let severity = if delta <= -0.8 || cur_v < 12.4 {
            DriftSeverity::Drifted
        } else if delta.abs() >= 0.5 {
            DriftSeverity::Watch
        } else {
            DriftSeverity::Stable
        };
        rows.push(BaselineDriftRow {
            label_plain: "Typical charging voltage".to_owned(),
            label_technical: "Median Battery Voltage".to_owned(),
            baseline_value: format!("{base_v:.2} V"),
            current_value: format!("{cur_v:.2} V"),
            delta_text: format!("{delta:+.2} V"),
            severity,
            note_plain: if severity == DriftSeverity::Drifted {
                "Charging voltage is noticeably lower than your healthy baseline.".to_owned()
            } else {
                "Charging voltage matches your baseline drive.".to_owned()
            },
            note_technical: format!("Median voltage delta {delta:+.2} V vs baseline."),
        });
    }

    let drifted_count = rows
        .iter()
        .filter(|r| r.severity == DriftSeverity::Drifted)
        .count();
    let watch_count = rows
        .iter()
        .filter(|r| r.severity == DriftSeverity::Watch)
        .count();

    BaselineComparison {
        rows,
        drifted_count,
        watch_count,
    }
}
