#![forbid(unsafe_code)]

//! Tier-1 Declarative TOML Data Pack parser and validator.
//!
//! Data Packs contain zero executable code, use only a few kilobytes of RAM,
//! are verified by SHA-256 digest at install time, and feed directly into:
//! - Vehicle Build Profile presets via `vehicle_specs` with `profile_source = 'data_pack'`
//! - Manufacturer-specific OEM DTC catalogs via `oem_dtcs` covering `P1xxx`, `B1xxx`, `C1xxx`, and `U1xxx`

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::build_profile::{
    FuelType, FuelingArchitecture, InductionType, ProfileSource, VehicleBuildProfile,
};
use crate::plugin::{PluginManifest, PluginTier};

/// Maximum accepted Data Pack file size in bytes, equal to 1 MiB.
pub const MAX_DATA_PACK_BYTES: usize = 1_048_576;

/// One vehicle specification entry inside a Tier-1 TOML Data Pack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VehicleSpecPackEntry {
    /// Stable lowercase slug unique within the pack, such as `"focus-rs-mk3-23-ecoboost"`.
    pub key: String,
    /// Human-readable display name shown on the 1-click preset button.
    pub name: String,
    /// Short Plain English summary of matching vehicles/engines.
    pub summary: String,
    /// Optional manufacturer make filter hint, such as `"Ford"`.
    #[serde(default)]
    pub make: Option<String>,
    /// Optional model filter hint, such as `"Focus RS"`.
    #[serde(default)]
    pub model: Option<String>,
    /// Optional engine code, such as `"YVDA"`.
    #[serde(default)]
    pub engine_code: Option<String>,
    /// Optional first production model year.
    #[serde(default)]
    pub year_min: Option<i32>,
    /// Optional final production model year.
    #[serde(default)]
    pub year_max: Option<i32>,
    /// Primary fuel type.
    pub fuel_type: FuelType,
    /// Optional North American AKI octane rating.
    #[serde(default)]
    pub fuel_octane_aki: Option<i32>,
    /// Optional ethanol content percentage.
    #[serde(default)]
    pub ethanol_content_pct: Option<f64>,
    /// Engine induction configuration.
    pub induction_type: InductionType,
    /// Fueling architecture.
    pub fueling_architecture: FuelingArchitecture,
    /// Optional gauge boost target in `kPa`, or `None` for NA.
    #[serde(default)]
    pub target_boost_gauge_kpa: Option<f64>,
    /// Optional cruise lambda target.
    #[serde(default)]
    pub target_cruise_lambda: Option<f64>,
    /// Optional full-throttle lambda target.
    #[serde(default)]
    pub target_wot_lambda: Option<f64>,
    /// Optional base / idle fuel rail pressure in `kPa`.
    #[serde(default)]
    pub target_frp_idle_kpa: Option<f64>,
    /// Optional full-throttle fuel rail pressure in `kPa`.
    #[serde(default)]
    pub target_frp_wot_kpa: Option<f64>,
    /// Optional warm closed-loop idle RPM target.
    #[serde(default)]
    pub idle_rpm_target: Option<i32>,
    /// Optional engine redline RPM.
    #[serde(default)]
    pub redline_rpm: Option<i32>,
    /// Optional thermostat opening temperature in degrees Celsius.
    #[serde(default)]
    pub thermostat_open_c: Option<f64>,
    /// Optional safe intake air temperature ceiling in degrees Celsius.
    #[serde(default)]
    pub max_iat_c: Option<f64>,
    /// Optional citation or build notes, such as a factory service manual reference.
    #[serde(default)]
    pub notes: Option<String>,
}

impl VehicleSpecPackEntry {
    /// Materializes this Data Pack entry into a canonical SI [`VehicleBuildProfile`].
    ///
    /// Stamps the resulting profile with `ProfileSource::DataPack` provenance.
    #[must_use]
    pub fn to_build_profile(&self, pack_id: &str, pack_version: &str) -> VehicleBuildProfile {
        VehicleBuildProfile {
            label: self.name.clone(),
            fuel_type: self.fuel_type,
            fuel_octane_aki: self.fuel_octane_aki,
            ethanol_content_pct: self.ethanol_content_pct,
            induction_type: self.induction_type,
            fueling_architecture: self.fueling_architecture,
            profile_source: ProfileSource::DataPack,
            preset_key: Some(format!("{pack_id}/{}", self.key)),
            preset_version: Some(pack_version.to_owned()),
            target_boost_gauge_kpa: self.target_boost_gauge_kpa,
            target_cruise_lambda: self.target_cruise_lambda,
            target_wot_lambda: self.target_wot_lambda,
            target_frp_idle_kpa: self.target_frp_idle_kpa,
            target_frp_wot_kpa: self.target_frp_wot_kpa,
            idle_rpm_target: self.idle_rpm_target,
            redline_rpm: self.redline_rpm,
            thermostat_open_c: self.thermostat_open_c,
            max_iat_c: self.max_iat_c,
            notes: self.notes.clone(),
        }
    }
}

/// One manufacturer-specific OEM trouble code entry inside a Tier-1 TOML Data Pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OemDtcPackEntry {
    /// Standardized 5-character code such as `"P1450"` or `"U1000"`.
    pub code: String,
    /// Manufacturer make this code applies to, such as `"Ford"`.
    pub make: String,
    /// Plain English headline with zero abbreviations.
    pub title_plain: String,
    /// Shop-technician headline.
    pub title_technical: String,
    /// Plain English diagnostic hint.
    pub summary_plain: String,
    /// Shop-technician diagnostic hint.
    pub summary_technical: String,
    /// Suggested canonical channel keywords to inspect.
    #[serde(default)]
    pub channels: Vec<String>,
}

/// Parsed and validated Tier-1 Declarative TOML Data Pack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DataPack {
    /// Unified plugin manifest declaring `tier = "data_pack"`.
    pub manifest: PluginManifest,
    /// Optional vehicle specification presets included in this pack.
    #[serde(default)]
    pub vehicle_specs: Vec<VehicleSpecPackEntry>,
    /// Optional manufacturer-specific OEM trouble codes included in this pack.
    #[serde(default)]
    pub oem_dtcs: Vec<OemDtcPackEntry>,
}

impl DataPack {
    /// Validates the manifest, vehicle specs, and OEM DTC entries.
    ///
    /// Enforces the zero-network guarantee and verifies all target ranges and
    /// trouble code syntax.
    ///
    /// # Errors
    ///
    /// Returns a human-readable validation error if any check fails.
    pub fn validate(&self) -> Result<(), String> {
        self.manifest.validate()?;
        if self.manifest.tier != PluginTier::DataPack {
            return Err("Data Packs must declare tier = \"data_pack\".".to_owned());
        }
        if !self.manifest.capabilities.allowed_http_hosts.is_empty() {
            return Err(
                "Tier-1 Data Packs cannot request network access (allowed_http_hosts must be empty)."
                    .to_owned(),
            );
        }
        if self.vehicle_specs.is_empty() && self.oem_dtcs.is_empty() {
            return Err(
                "Data Pack must define at least one [[vehicle_specs]] or [[oem_dtcs]] entry."
                    .to_owned(),
            );
        }
        for spec in &self.vehicle_specs {
            if spec.key.trim().is_empty()
                || !spec
                    .key
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
            {
                return Err(format!(
                    "Vehicle spec key '{}' must use lowercase ASCII letters, digits, hyphens, or underscores.",
                    spec.key
                ));
            }
            let profile = spec.to_build_profile(&self.manifest.id, &self.manifest.version);
            profile
                .validate()
                .map_err(|e| format!("Vehicle spec '{}': {e}", spec.key))?;
        }
        for dtc in &self.oem_dtcs {
            let code = dtc.code.trim();
            let valid_prefix = matches!(code.as_bytes().first(), Some(b'P' | b'B' | b'C' | b'U'));
            let valid_rest =
                code.len() == 5 && code.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit);
            if !valid_prefix || !valid_rest {
                return Err(format!(
                    "OEM DTC code '{}' must be a 5-character P/B/C/U hex code (for example P1450).",
                    dtc.code
                ));
            }
            if dtc.make.trim().is_empty() || dtc.title_plain.trim().is_empty() {
                return Err(format!(
                    "OEM DTC '{}' requires non-empty make and title_plain.",
                    dtc.code
                ));
            }
        }
        Ok(())
    }
}

/// Parses and validates a Tier-1 TOML Data Pack from UTF-8 text.
///
/// # Errors
///
/// Returns a human-readable error if the payload exceeds [`MAX_DATA_PACK_BYTES`],
/// fails TOML decoding, or violates [`DataPack::validate`].
pub fn parse_data_pack_toml(raw: &str) -> Result<DataPack, String> {
    if raw.len() > MAX_DATA_PACK_BYTES {
        return Err(format!(
            "Data Pack exceeds the {MAX_DATA_PACK_BYTES} byte size limit."
        ));
    }
    let pack: DataPack = toml::from_str(raw).map_err(|e| format!("Invalid Data Pack TOML: {e}"))?;
    pack.validate()?;
    Ok(pack)
}

/// Computes the lowercase hex SHA-256 digest of raw Data Pack bytes.
#[must_use]
pub fn data_pack_sha256(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push(char::from(HEX[usize::from(b >> 4)]));
        out.push(char::from(HEX[usize::from(b & 0x0f)]));
    }
    out
}
