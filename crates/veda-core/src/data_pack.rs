#![forbid(unsafe_code)]

//! Tier-1 Declarative TOML Data Pack parser and validator.
//!
//! Data Packs contain zero executable code, use only a few kilobytes of RAM,
//! are verified by SHA-256 digest at install time, and feed directly into:
//! - Vehicle Build Profile presets via `vehicle_specs` with `profile_source = 'data_pack'`
//! - Manufacturer-specific OEM DTC catalogs via `oem_dtcs` covering `P1xxx`, `B1xxx`, `C1xxx`, and `U1xxx`

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::analysis::CanonicalChannel;
use crate::build_profile::{
    FuelType, FuelingArchitecture, InductionType, ProfileSource, VehicleBuildProfile,
};
use crate::locator::{EngineArchetype, SmokeTestMode, SpatialLayer};
use crate::plugin::{PluginManifest, PluginTier};

/// Maximum accepted Data Pack file size in bytes, equal to 1 MiB.
pub const MAX_DATA_PACK_BYTES: usize = 1_048_576;
/// Maximum `[[vehicle_specs]]` entries permitted in a single Data Pack.
pub const MAX_PACK_VEHICLE_SPECS: usize = 256;
/// Maximum `[[oem_dtcs]]` entries permitted in a single Data Pack.
pub const MAX_PACK_OEM_DTCS: usize = 4_096;
/// Maximum `[[locations]]` entries permitted in a single Data Pack.
pub const MAX_PACK_LOCATIONS: usize = 500;
/// Maximum `[[pinouts]]` entries permitted in a single Data Pack.
pub const MAX_PACK_PINOUTS: usize = 2_000;
/// Maximum `[[smoke_profiles]]` entries permitted in a single Data Pack.
pub const MAX_PACK_SMOKE_PROFILES: usize = 64;
/// Maximum `[[pid_aliases]]` entries permitted in a single Data Pack.
pub const MAX_PACK_PID_ALIASES: usize = 512;

/// One vehicle specification entry inside a Tier-1 TOML Data Pack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OemDtcPackEntry {
    /// Standardized 5-character code such as `"P1450"` or `"U1000"`.
    #[schemars(regex(pattern = r"^[PBCU][0-9A-Fa-f]{4}$"))]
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

/// One engine-bay component location override or addition inside a Tier-1 Data Pack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LocationPackEntry {
    /// Stable lowercase node slug matching an archetype node or introducing a vehicle-specific part.
    #[schemars(regex(pattern = r"^[a-z0-9_-]+$"))]
    pub node_id: String,
    /// Optional engine archetype slug filter such as `"inline4-turbo"`.
    #[serde(default)]
    pub archetype: Option<String>,
    /// Plain English component name with zero abbreviations.
    #[schemars(length(min = 1))]
    pub label_plain: String,
    /// Shop-technician component label.
    #[schemars(length(min = 1))]
    pub label_technical: String,
    /// Optional factory connector identifier such as `"C134"`.
    #[serde(default)]
    pub connector_id: Option<String>,
    /// Physical access note describing where the part sits and what tool removes it.
    #[schemars(length(min = 1))]
    pub access_note: String,
    /// Optional subsystem layer owning this component.
    #[serde(default)]
    pub layer: Option<SpatialLayer>,
    /// Optional manufacturer make filter hint.
    #[serde(default)]
    pub make: Option<String>,
    /// Optional model filter hint.
    #[serde(default)]
    pub model: Option<String>,
    /// Optional engine code filter hint.
    #[serde(default)]
    pub engine_code: Option<String>,
}

/// One vehicle-specific connector pinout entry inside a Tier-1 Data Pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PinoutPackEntry {
    /// Target component node slug such as `"b1s1-o2"` or `"maf-sensor"`.
    #[schemars(regex(pattern = r"^[a-z0-9_-]+$"))]
    pub node_id: String,
    /// Optional engine archetype slug filter such as `"inline4-turbo"`.
    #[serde(default)]
    pub archetype: Option<String>,
    /// Optional factory connector identifier such as `"C134"`.
    #[serde(default)]
    pub connector_id: Option<String>,
    /// Pin number label such as `"Pin 1"`.
    #[schemars(length(min = 1))]
    pub pin: String,
    /// Wire insulation color such as `"BLU/WHT"`.
    #[schemars(length(min = 1))]
    pub wire_color: String,
    /// Optional fuse, relay, or splice identifier such as `"F18 15A"`.
    #[serde(default)]
    pub circuit_id: Option<String>,
    /// Circuit electrical role such as `"Heater 12V Power"`.
    #[schemars(length(min = 1))]
    pub role: String,
    /// Expected Key On Engine Off voltage or continuity reference.
    #[schemars(length(min = 1))]
    pub koeo_spec: String,
    /// Expected Key On Engine Running live signal reference.
    #[schemars(length(min = 1))]
    pub koer_spec: String,
    /// Expected disconnected resistance reference.
    #[schemars(length(min = 1))]
    pub resistance_spec: String,
    /// Optional diagnostic note.
    #[serde(default)]
    pub notes: Option<String>,
}

/// One engine-specific pressurized smoke-test profile inside a Tier-1 Data Pack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SmokeProfilePackEntry {
    /// Target pressurized smoke-test tract mode.
    pub mode: SmokeTestMode,
    /// Optional engine archetype slug filter.
    #[serde(default)]
    pub archetype: Option<String>,
    /// Exact physical hookup port for the smoke machine adapter.
    #[schemars(length(min = 1))]
    pub hookup_point: String,
    /// Safe test pressure ceiling in pounds per square inch.
    #[schemars(range(min = 0.1, max = 25.0))]
    pub pressure_psi: f32,
    /// Ports or hoses to cap before pressurizing the tract.
    #[serde(default)]
    pub blockoff_points: Vec<String>,
    /// Common failure-prone leak points for this engine family.
    #[serde(default)]
    pub known_leak_points: Vec<String>,
    /// Optional safety or service manual citation note.
    #[serde(default)]
    pub notes: Option<String>,
}

/// One manufacturer-specific channel label alias mapping an OEM PID into a [`CanonicalChannel`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PidAliasPackEntry {
    /// Case-insensitive substring or exact channel label emitted by the OEM scanner.
    #[schemars(length(min = 1))]
    pub channel_match: String,
    /// Target canonical VEDA signal role used by deterministic analysis and health checks.
    pub canonical_role: CanonicalChannel,
    /// Optional manufacturer make scope such as `"Ford"`.
    #[serde(default)]
    pub make: Option<String>,
    /// Optional unit hint such as `"kPa"`, `"psi"`, or `"%"`.
    #[serde(default)]
    pub unit_hint: Option<String>,
    /// Optional documentation note.
    #[serde(default)]
    pub notes: Option<String>,
}

/// Provenance summary attached to a locator plan when a Tier-1 Data Pack is active.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveDataPackSummary {
    /// Plugin slug of the applied Data Pack.
    pub id: String,
    /// Human-readable display name of the applied Data Pack.
    pub name: String,
    /// Semantic version of the applied Data Pack.
    pub version: String,
    /// Number of location overrides or additions applied.
    pub locations_applied: usize,
    /// Number of connector pinout rows applied.
    pub pinouts_applied: usize,
    /// Number of smoke-test profiles available in the pack.
    pub smoke_profiles_available: usize,
}

/// Parsed and validated Tier-1 Declarative TOML Data Pack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DataPack {
    /// Unified plugin manifest declaring `tier = "data_pack"`.
    pub manifest: PluginManifest,
    /// Optional vehicle specification presets included in this pack.
    #[serde(default)]
    pub vehicle_specs: Vec<VehicleSpecPackEntry>,
    /// Optional manufacturer-specific OEM trouble codes included in this pack.
    #[serde(default)]
    pub oem_dtcs: Vec<OemDtcPackEntry>,
    /// Optional vehicle-specific 3D engine-bay component location overrides and additions.
    #[serde(default)]
    pub locations: Vec<LocationPackEntry>,
    /// Optional vehicle-specific connector pinout tables.
    #[serde(default)]
    pub pinouts: Vec<PinoutPackEntry>,
    /// Optional engine-specific pressurized smoke-test hookup and leak profiles.
    #[serde(default)]
    pub smoke_profiles: Vec<SmokeProfilePackEntry>,
    /// Optional OEM scanner channel label aliases mapped onto VEDA canonical signal roles.
    #[serde(default)]
    pub pid_aliases: Vec<PidAliasPackEntry>,
}

fn is_valid_slug(raw: &str) -> bool {
    !raw.trim().is_empty()
        && raw
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn is_known_archetype_slug(slug: &str) -> bool {
    EngineArchetype::all()
        .iter()
        .any(|a| a.slug() == slug.trim())
}

fn valid_archetype_slugs_label() -> String {
    EngineArchetype::all()
        .into_iter()
        .map(EngineArchetype::slug)
        .collect::<Vec<_>>()
        .join(", ")
}

fn tokenize_alnum(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

fn tokens_contain_phrase(haystack: &[String], needle: &str) -> bool {
    let needle_tokens = tokenize_alnum(needle);
    if needle_tokens.is_empty() {
        return false;
    }
    if needle_tokens.len() == 1 && needle_tokens[0].len() < 3 {
        return false;
    }
    haystack
        .windows(needle_tokens.len())
        .any(|w| w == needle_tokens.as_slice())
}

impl DataPack {
    /// Returns whether this Data Pack contains any locator overlay entries.
    #[must_use]
    pub fn has_locator_data(&self) -> bool {
        !self.locations.is_empty() || !self.pinouts.is_empty() || !self.smoke_profiles.is_empty()
    }

    /// Computes a deterministic token-boundary match score for a vehicle or session title.
    ///
    /// Returns `3` for an exact `engine_code` token match, `2` for a `model` match,
    /// `1` for a `make`-only match, or `0` for no match.
    #[must_use]
    pub fn vehicle_match_score(&self, hint: &str) -> u8 {
        let tokens = tokenize_alnum(hint);
        if tokens.is_empty() {
            return 0;
        }
        let mut best: u8 = 0;
        for spec in &self.vehicle_specs {
            if spec
                .engine_code
                .as_deref()
                .is_some_and(|c| tokens_contain_phrase(&tokens, c))
            {
                return 3;
            }
            if spec
                .model
                .as_deref()
                .is_some_and(|m| tokens_contain_phrase(&tokens, m))
            {
                best = best.max(2);
            } else if spec.model.is_none()
                && spec.engine_code.is_none()
                && spec
                    .make
                    .as_deref()
                    .is_some_and(|mk| tokens_contain_phrase(&tokens, mk))
            {
                best = best.max(1);
            }
        }
        for loc in &self.locations {
            if loc
                .engine_code
                .as_deref()
                .is_some_and(|c| tokens_contain_phrase(&tokens, c))
            {
                return 3;
            }
            if loc
                .model
                .as_deref()
                .is_some_and(|m| tokens_contain_phrase(&tokens, m))
            {
                best = best.max(2);
            }
        }
        best
    }

    /// Returns whether this Data Pack matches a free-text vehicle title or engine hint.
    #[must_use]
    pub fn matches_vehicle_hint(&self, hint: &str) -> bool {
        self.vehicle_match_score(hint) > 0
    }

    /// Validates the manifest, vehicle specs, OEM DTCs, and locator overlay entries.
    ///
    /// Collects all validation issues with exact array indices for actionable CLI feedback.
    ///
    /// # Errors
    ///
    /// Returns a human-readable validation error if any check fails.
    pub fn validate(&self) -> Result<(), String> {
        self.manifest.validate()?;
        let mut errors: Vec<String> = Vec::new();
        if self.manifest.tier != PluginTier::DataPack {
            errors.push("manifest.tier must be \"data_pack\".".to_owned());
        }
        if self.manifest.id == "none" {
            errors.push("manifest.id 'none' is reserved.".to_owned());
        }
        if !self.manifest.capabilities.allowed_http_hosts.is_empty() {
            errors.push(
                "manifest.capabilities.allowed_http_hosts must be empty for Tier-1 Data Packs."
                    .to_owned(),
            );
        }
        if self.manifest.capabilities.reads_masked_vin
            || self.manifest.capabilities.reads_session_telemetry
        {
            errors.push(
                "Tier-1 Data Packs cannot request reads_masked_vin or reads_session_telemetry."
                    .to_owned(),
            );
        }
        if !self.manifest.ui_panels.is_empty()
            || !self.manifest.ui_pages.is_empty()
            || !self.manifest.config_fields.is_empty()
        {
            errors.push(
                "Tier-1 Data Packs cannot declare ui_panels, ui_pages, or config_fields."
                    .to_owned(),
            );
        }
        if self.vehicle_specs.is_empty()
            && self.oem_dtcs.is_empty()
            && self.locations.is_empty()
            && self.pinouts.is_empty()
            && self.smoke_profiles.is_empty()
            && self.pid_aliases.is_empty()
        {
            errors.push(
                "Data Pack must define at least one [[vehicle_specs]], [[oem_dtcs]], [[locations]], [[pinouts]], [[smoke_profiles]], or [[pid_aliases]] entry."
                    .to_owned(),
            );
        }
        self.validate_counts(&mut errors);
        self.validate_specs_and_dtcs(&mut errors);
        self.validate_locator_entries(&mut errors);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }

    fn validate_counts(&self, errors: &mut Vec<String>) {
        if self.vehicle_specs.len() > MAX_PACK_VEHICLE_SPECS {
            errors.push(format!(
                "vehicle_specs exceeds maximum of {MAX_PACK_VEHICLE_SPECS} entries."
            ));
        }
        if self.oem_dtcs.len() > MAX_PACK_OEM_DTCS {
            errors.push(format!(
                "oem_dtcs exceeds maximum of {MAX_PACK_OEM_DTCS} entries."
            ));
        }
        if self.locations.len() > MAX_PACK_LOCATIONS {
            errors.push(format!(
                "locations exceeds maximum of {MAX_PACK_LOCATIONS} entries."
            ));
        }
        if self.pinouts.len() > MAX_PACK_PINOUTS {
            errors.push(format!(
                "pinouts exceeds maximum of {MAX_PACK_PINOUTS} entries."
            ));
        }
        if self.smoke_profiles.len() > MAX_PACK_SMOKE_PROFILES {
            errors.push(format!(
                "smoke_profiles exceeds maximum of {MAX_PACK_SMOKE_PROFILES} entries."
            ));
        }
        if self.pid_aliases.len() > MAX_PACK_PID_ALIASES {
            errors.push(format!(
                "pid_aliases exceeds maximum of {MAX_PACK_PID_ALIASES} entries."
            ));
        }
        for (idx, alias) in self.pid_aliases.iter().enumerate() {
            if alias.channel_match.trim().is_empty() {
                errors.push(format!(
                    "pid_aliases[{idx}].channel_match must not be empty."
                ));
            }
        }
    }

    fn validate_specs_and_dtcs(&self, errors: &mut Vec<String>) {
        for (idx, spec) in self.vehicle_specs.iter().enumerate() {
            if !is_valid_slug(&spec.key) {
                errors.push(format!(
                    "vehicle_specs[{idx}].key '{}' must use lowercase ASCII letters, digits, hyphens, or underscores.",
                    spec.key
                ));
            }
            let profile = spec.to_build_profile(&self.manifest.id, &self.manifest.version);
            if let Err(e) = profile.validate() {
                errors.push(format!("vehicle_specs[{idx}] ('{}'): {e}", spec.key));
            }
        }
        for (idx, dtc) in self.oem_dtcs.iter().enumerate() {
            let code = dtc.code.trim();
            let valid_prefix = matches!(code.as_bytes().first(), Some(b'P' | b'B' | b'C' | b'U'));
            let valid_rest =
                code.len() == 5 && code.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit);
            if !valid_prefix || !valid_rest {
                errors.push(format!(
                    "oem_dtcs[{idx}].code '{}' must be a 5-character P/B/C/U hex code.",
                    dtc.code
                ));
            }
            if dtc.make.trim().is_empty() || dtc.title_plain.trim().is_empty() {
                errors.push(format!(
                    "oem_dtcs[{idx}] requires non-empty make and title_plain."
                ));
            }
        }
    }

    fn validate_locator_entries(&self, errors: &mut Vec<String>) {
        for (idx, loc) in self.locations.iter().enumerate() {
            if !is_valid_slug(&loc.node_id) {
                errors.push(format!(
                    "locations[{idx}].node_id '{}' must use lowercase ASCII letters, digits, hyphens, or underscores.",
                    loc.node_id
                ));
            }
            if let Some(ref arch) = loc.archetype
                && !is_known_archetype_slug(arch)
            {
                errors.push(format!(
                    "locations[{idx}].archetype '{arch}' is unknown; expected one of: {}.",
                    valid_archetype_slugs_label()
                ));
            }
            if loc.label_plain.trim().is_empty()
                || loc.label_technical.trim().is_empty()
                || loc.access_note.trim().is_empty()
            {
                errors.push(format!(
                    "locations[{idx}] requires non-empty label_plain, label_technical, and access_note."
                ));
            }
        }
        for (idx, pin) in self.pinouts.iter().enumerate() {
            if !is_valid_slug(&pin.node_id) {
                errors.push(format!(
                    "pinouts[{idx}].node_id '{}' must use lowercase ASCII letters, digits, hyphens, or underscores.",
                    pin.node_id
                ));
            }
            if let Some(ref arch) = pin.archetype
                && !is_known_archetype_slug(arch)
            {
                errors.push(format!(
                    "pinouts[{idx}].archetype '{arch}' is unknown; expected one of: {}.",
                    valid_archetype_slugs_label()
                ));
            }
            if pin.pin.trim().is_empty()
                || pin.wire_color.trim().is_empty()
                || pin.role.trim().is_empty()
                || pin.koeo_spec.trim().is_empty()
                || pin.koer_spec.trim().is_empty()
                || pin.resistance_spec.trim().is_empty()
            {
                errors.push(format!(
                    "pinouts[{idx}] requires non-empty pin, wire_color, role, koeo_spec, koer_spec, and resistance_spec."
                ));
            }
        }
        for (idx, smoke) in self.smoke_profiles.iter().enumerate() {
            if let Some(ref arch) = smoke.archetype
                && !is_known_archetype_slug(arch)
            {
                errors.push(format!(
                    "smoke_profiles[{idx}].archetype '{arch}' is unknown; expected one of: {}.",
                    valid_archetype_slugs_label()
                ));
            }
            if smoke.hookup_point.trim().is_empty() {
                errors.push(format!(
                    "smoke_profiles[{idx}].hookup_point must not be empty."
                ));
            }
            if !smoke.pressure_psi.is_finite() || !(0.1..=25.0).contains(&smoke.pressure_psi) {
                errors.push(format!(
                    "smoke_profiles[{idx}].pressure_psi ({}) must be within 0.1..=25.0 psi.",
                    smoke.pressure_psi
                ));
            }
        }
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
