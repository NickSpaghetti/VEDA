//! Application settings store and opt-in community plugin/add-on registry.
//!
//! Keeps optional network-facing enrichers (such as the NHTSA vPIC partial-VIN
//! decoder) cleanly decoupled from `veda-core` behind small boundary traits,
//! persisted in the strict 3NF `app_settings` table.

use std::collections::BTreeMap;
use std::env;

use laravel::axum::Form;
use laravel::db::{self, FromRow, Values, col};
use laravel::http::{IntoResponse, Redirect, Response};
use laravel::prelude::*;
use laravel::view::View;
use serde::{Deserialize, Serialize};
use veda_core::ReadingRegister;
use veda_core::vin::DecodedVin;

use crate::routes::{env_keys, views, web};
use crate::schema::app_settings;

const BOOL_TRUE: &str = "1";
const BOOL_FALSE: &str = "0";

/// Typed application setting keys persisted in `app_settings`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingKey {
    /// Automatically detect & create vehicles from embedded VINs (offline).
    AutoVehicleFromVin,
    /// Opt-in NHTSA vPIC partial-VIN enrichment plugin (off by default).
    PluginNhtsaVpic,
    /// Opt-in community OEM DTC pack loader (off by default).
    PluginOemDtcPacks,
    /// Default reading register (`plain` or `technical`).
    DefaultRegister,
    /// Default finding window highlight (`brackets`, `wash`, or `off`).
    DefaultWindowMode,
    /// Default spec bands visibility (`1` or `0`).
    DefaultSpecBands,
    /// Default MAP pressure display (`abs` or `gauge`).
    DefaultMapMode,
    /// Allow 3rd-party WASM plugins to exceed the default 8 MiB memory ceiling.
    AllowThirdPartyWasmMemOverride,
}

impl SettingKey {
    /// Canonical database key string stored in `app_settings.key`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AutoVehicleFromVin => "auto_vehicle_from_vin",
            Self::PluginNhtsaVpic => "plugin_nhtsa_vpic",
            Self::PluginOemDtcPacks => "plugin_oem_dtc_packs",
            Self::DefaultRegister => "default_register",
            Self::DefaultWindowMode => "default_window_mode",
            Self::DefaultSpecBands => "default_spec_bands",
            Self::DefaultMapMode => "default_map_mode",
            Self::AllowThirdPartyWasmMemOverride => "allow_third_party_wasm_mem_override",
        }
    }
}

/// Finding window highlight mode on the waveform workbench.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowMode {
    /// Crisp top/bottom brackets (default).
    #[default]
    Brackets,
    /// Subtle translucent background wash.
    Wash,
    /// Window highlights hidden.
    Off,
}

impl WindowMode {
    /// Canonical wire string (`"brackets"`, `"wash"`, or `"off"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Brackets => "brackets",
            Self::Wash => "wash",
            Self::Off => "off",
        }
    }

    /// Parses a wire string into a [`WindowMode`].
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "brackets" => Some(Self::Brackets),
            "wash" => Some(Self::Wash),
            "off" => Some(Self::Off),
            _ => None,
        }
    }
}

/// Manifold pressure display mode on the waveform workbench.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MapDisplayMode {
    /// Absolute manifold pressure (`kPa` / `psia`).
    #[default]
    Abs,
    /// Barometric-referenced gauge pressure (`psi` boost / vacuum).
    Gauge,
}

impl MapDisplayMode {
    /// Canonical wire string (`"abs"` or `"gauge"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Abs => "abs",
            Self::Gauge => "gauge",
        }
    }

    /// Parses a wire string into a [`MapDisplayMode`].
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "abs" => Some(Self::Abs),
            "gauge" => Some(Self::Gauge),
            _ => None,
        }
    }
}

/// Provenance of decoded vehicle VIN metadata stored in `vehicles.vin_decode_source`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VinDecodeSource {
    /// Decoded strictly offline via ISO 3779 WMI and model-year tables.
    #[default]
    OfflineWmi,
    /// Enriched via the opt-in NHTSA vPIC partial-VIN plugin.
    NhtsaVpic,
    /// Enriched via the opt-in BYOK Auto.dev Global VIN Lookup plugin.
    AutoDev,
}

impl VinDecodeSource {
    /// Canonical wire string stored in `vehicles.vin_decode_source`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OfflineWmi => "offline_wmi",
            Self::NhtsaVpic => "nhtsa_vpic",
            Self::AutoDev => "auto_dev",
        }
    }
}

/// Stable identifier for built-in opt-in plugins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PluginId {
    /// NHTSA vPIC partial-VIN enricher.
    NhtsaVpic,
    /// BYOK Auto.dev Global VIN enricher.
    AutoDevVin,
    /// Community OEM DTC pack loader.
    OemDtcPacks,
}

impl PluginId {
    /// Canonical plugin identifier string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NhtsaVpic => "nhtsa_vpic",
            Self::AutoDevVin => "auto-dev-vin",
            Self::OemDtcPacks => "oem_dtc_packs",
        }
    }
}

/// Metadata describing an optional plugin/add-on shown in `/settings`.
#[derive(Debug, Clone, Serialize)]
pub struct PluginDescriptor {
    /// Stable plugin identifier.
    pub id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// Category (`"VIN Enrichment"`, `"Diagnostic Packs"`, etc.).
    pub category: &'static str,
    /// Plain-language summary of what the plugin does.
    pub description: &'static str,
    /// Privacy & network disclosure shown right beside the toggle.
    pub privacy_note: &'static str,
    /// Backing `app_settings` key.
    pub setting_key: &'static str,
    /// Whether the plugin is currently enabled.
    pub enabled: bool,
    /// Whether this plugin is currently implemented and toggleable.
    pub installed: bool,
}

/// Optional vehicle enrichment returned by a [`VinEnricherPlugin`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct VinEnrichment {
    /// Vehicle model name (e.g. `"Mustang"`).
    pub model: Option<String>,
    /// Trim level (e.g. `"EcoBoost"`).
    pub trim: Option<String>,
    /// Engine aspiration (`"turbo"`, `"supercharged"`, `"na"`, etc.).
    pub aspiration: Option<String>,
    /// Primary fuel type (`"gasoline"`, `"diesel"`, `"hybrid"`, `"electric"`).
    pub fuel_type: Option<String>,
    /// Provenance tag stored in `vehicles.vin_decode_source`.
    pub source: VinDecodeSource,
}

/// Boundary trait for optional, community-extensible VIN enrichment plugins.
///
/// Plugins receive only the offline [`DecodedVin`] (which contains the masked
/// 11-character `masked_prefix` with the 6-digit serial number stripped) so
/// personally identifying serial numbers never leave VEDA's core ingest boundary.
pub trait VinEnricherPlugin: Send + Sync {
    /// Unique plugin identifier.
    fn id(&self) -> PluginId;

    /// Optionally enriches a vehicle using only its non-PII [`DecodedVin`] metadata.
    fn enrich(&self, decoded: &DecodedVin) -> Option<VinEnrichment>;
}

/// Built-in opt-in plugin querying the free, public-domain US NHTSA vPIC API
/// using **only** the masked 11-character VIN prefix + model year.
#[derive(Debug, Default)]
pub struct NhtsaVpicPlugin;

impl VinEnricherPlugin for NhtsaVpicPlugin {
    fn id(&self) -> PluginId {
        PluginId::NhtsaVpic
    }

    fn enrich(&self, decoded: &DecodedVin) -> Option<VinEnrichment> {
        // Never make outbound network requests during automated tests.
        if env::var(env_keys::APP_ENV)
            .is_ok_and(|v| v.eq_ignore_ascii_case(env_keys::APP_ENV_TESTING))
        {
            return None;
        }
        // Kept deliberately zero-dependency & non-blocking: uses `std::process::Command`
        // only if explicitly enabled and `curl` is available, with a strict 2.5s timeout
        // so air-gapped shops never stall.
        let mut url = format!(
            "https://vpic.nhtsa.dot.gov/api/vehicles/DecodeVinValues/{}?format=json",
            decoded.masked_prefix
        );
        if let Some(year) = decoded.model_year {
            use core::fmt::Write;
            let _ = write!(&mut url, "&modelyear={year}");
        }
        let output = std::process::Command::new("curl")
            .args(["-fsS", "--max-time", "2.5", &url])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let json: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
        let row = json.get("Results")?.as_array()?.first()?;
        let clean = |field: &str| -> Option<String> {
            row.get(field)
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("not applicable"))
                .map(ToOwned::to_owned)
        };
        let model = clean("Model");
        let trim = clean("Trim");
        let turbo = clean("Turbo").map(|t| {
            if t.eq_ignore_ascii_case("yes") {
                "turbo".to_owned()
            } else {
                t.to_ascii_lowercase()
            }
        });
        let fuel_type = clean("FuelTypePrimary").map(|f| f.to_ascii_lowercase());
        if model.is_none() && trim.is_none() && turbo.is_none() && fuel_type.is_none() {
            return None;
        }
        Some(VinEnrichment {
            model,
            trim,
            aspiration: turbo,
            fuel_type,
            source: VinDecodeSource::NhtsaVpic,
        })
    }
}

/// Builds a privacy-safe 17-character masked VIN by normalizing the 11-character
/// prefix and zeroing the 6-digit serial number so raw serials never leave VEDA.
#[must_use]
pub fn masked_17_vin(decoded: &DecodedVin) -> String {
    let mut prefix: String = decoded
        .masked_prefix
        .chars()
        .take(11)
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '0' })
        .collect();
    while prefix.len() < 11 {
        prefix.push('0');
    }
    format!("{prefix}000000")
}

/// Parses a JSON payload from `https://api.auto.dev/vin/{vin}` into a [`VinEnrichment`].
#[must_use]
pub fn parse_auto_dev_vin_response(bytes: &[u8]) -> Option<VinEnrichment> {
    let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    if json.get("error").is_some() {
        return None;
    }
    let clean = |field: &str| -> Option<String> {
        json.get(field)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
    };
    let model = clean("model").or_else(|| {
        json.pointer("/vehicle/model")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
    });
    let trim = clean("trim");
    let engine_desc = format!(
        "{} {} {}",
        clean("engine").unwrap_or_default(),
        clean("style").unwrap_or_default(),
        trim.as_deref().unwrap_or_default()
    )
    .to_ascii_lowercase();

    let aspiration = if engine_desc.contains("twin turbo") || engine_desc.contains("biturbo") {
        Some("twin_turbo".to_owned())
    } else if engine_desc.contains("turbo") {
        Some("turbo".to_owned())
    } else if engine_desc.contains("supercharg") {
        Some("supercharged".to_owned())
    } else if !engine_desc.trim().is_empty() {
        Some("na".to_owned())
    } else {
        None
    };

    let fuel_type = if engine_desc.contains("diesel") {
        Some("diesel".to_owned())
    } else if engine_desc.contains("electric") || engine_desc.contains("bev") {
        Some("electric".to_owned())
    } else if engine_desc.contains("hybrid") || engine_desc.contains("phev") {
        Some("hybrid".to_owned())
    } else if engine_desc.contains("flex")
        || engine_desc.contains("ffv")
        || engine_desc.contains("e85")
    {
        Some("flex_fuel".to_owned())
    } else if !engine_desc.trim().is_empty() {
        Some("gasoline".to_owned())
    } else {
        None
    };

    if model.is_none() && trim.is_none() && aspiration.is_none() && fuel_type.is_none() {
        return None;
    }

    Some(VinEnrichment {
        model,
        trim,
        aspiration,
        fuel_type,
        source: VinDecodeSource::AutoDev,
    })
}

/// Built-in opt-in BYOK plugin querying the Auto.dev Global VIN Decode API
/// using only the zero-serial 17-character masked VIN.
#[derive(Debug)]
pub struct AutoDevVinPlugin {
    api_key: String,
}

impl AutoDevVinPlugin {
    /// Creates a new Auto.dev VIN enricher with a decrypted or `.env` bearer token.
    #[must_use]
    pub fn new(api_key: String) -> Self {
        Self { api_key }
    }
}

impl VinEnricherPlugin for AutoDevVinPlugin {
    fn id(&self) -> PluginId {
        PluginId::AutoDevVin
    }

    fn enrich(&self, decoded: &DecodedVin) -> Option<VinEnrichment> {
        if env::var(env_keys::APP_ENV)
            .is_ok_and(|v| v.eq_ignore_ascii_case(env_keys::APP_ENV_TESTING))
        {
            return None;
        }
        let masked = masked_17_vin(decoded);
        let url = format!("https://api.auto.dev/vin/{masked}");
        let auth_header = format!("Authorization: Bearer {}", self.api_key);
        let output = std::process::Command::new("curl")
            .args([
                "-fsS",
                "--max-time",
                "3.0",
                "-H",
                &auth_header,
                "-H",
                "Content-Type: application/json",
                &url,
            ])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        parse_auto_dev_vin_response(&output.stdout)
    }
}

#[derive(Debug, FromRow)]
struct SettingRow {
    key: String,
    value: String,
}

/// Persisted settings view model passed to `veda::settings.index`.
#[derive(Debug, Clone, Serialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "flat Jinja view-model booleans for Settings page checkboxes"
)]
pub struct AppSettingsView {
    /// Auto-match / auto-create vehicles from embedded VINs (offline).
    pub auto_vehicle_from_vin: bool,
    /// Opt-in NHTSA vPIC partial-VIN plugin enabled.
    pub plugin_nhtsa_vpic: bool,
    /// Default reading register (`plain` or `technical`).
    pub default_register: ReadingRegister,
    /// Default finding window mode (`brackets`, `wash`, or `off`).
    pub default_window_mode: WindowMode,
    /// Default spec bands visibility.
    pub default_spec_bands: bool,
    /// Default MAP display (`abs` or `gauge`).
    pub default_map_mode: MapDisplayMode,
    /// Allow 3rd-party WASM plugins to request above the default 8 MiB cap.
    pub allow_third_party_wasm_mem_override: bool,
}

/// Form payload for `POST /settings`.
#[derive(Debug, Deserialize)]
pub struct SettingsForm {
    /// `"1"` when checked, omitted when unchecked.
    pub auto_vehicle_from_vin: Option<String>,
    /// `"1"` when checked, omitted when unchecked.
    pub plugin_nhtsa_vpic: Option<String>,
    /// `"plain"` or `"technical"`.
    pub default_register: Option<String>,
    /// `"brackets"`, `"wash"`, or `"off"`.
    pub default_window_mode: Option<String>,
    /// `"1"` when checked, omitted when unchecked.
    pub default_spec_bands: Option<String>,
    /// `"abs"` or `"gauge"`.
    pub default_map_mode: Option<String>,
    /// `"1"` when checked, omitted when unchecked.
    pub allow_third_party_wasm_mem_override: Option<String>,
}

const fn encode_bool(value: bool) -> &'static str {
    if value { BOOL_TRUE } else { BOOL_FALSE }
}

fn form_checked(value: Option<&str>) -> bool {
    value == Some(BOOL_TRUE)
}

/// Loads all persisted settings with safe, privacy-first defaults.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if the database query fails.
pub async fn load_settings() -> laravel::Result<AppSettingsView> {
    let rows = db::table(app_settings::TABLE)
        .select([app_settings::KEY, app_settings::VALUE])
        .get::<SettingRow>()
        .await?;
    let map: BTreeMap<String, String> = rows.into_iter().map(|r| (r.key, r.value)).collect();

    Ok(AppSettingsView {
        auto_vehicle_from_vin: map
            .get(SettingKey::AutoVehicleFromVin.as_str())
            .is_none_or(|v| v == BOOL_TRUE),
        plugin_nhtsa_vpic: map
            .get(SettingKey::PluginNhtsaVpic.as_str())
            .is_some_and(|v| v == BOOL_TRUE),
        default_register: map
            .get(SettingKey::DefaultRegister.as_str())
            .and_then(|v| ReadingRegister::parse(v))
            .unwrap_or(ReadingRegister::Technical),
        default_window_mode: map
            .get(SettingKey::DefaultWindowMode.as_str())
            .and_then(|v| WindowMode::parse(v))
            .unwrap_or_default(),
        default_spec_bands: map
            .get(SettingKey::DefaultSpecBands.as_str())
            .is_none_or(|v| v == BOOL_TRUE),
        default_map_mode: map
            .get(SettingKey::DefaultMapMode.as_str())
            .and_then(|v| MapDisplayMode::parse(v))
            .unwrap_or_default(),
        allow_third_party_wasm_mem_override: map
            .get(SettingKey::AllowThirdPartyWasmMemOverride.as_str())
            .is_some_and(|v| v == BOOL_TRUE),
    })
}

/// Upserts a single setting key in `app_settings`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if the database write fails.
pub async fn upsert_setting(key: SettingKey, value: &str) -> laravel::Result<()> {
    let key_str = key.as_str();
    let existing = db::table(app_settings::TABLE)
        .select([app_settings::KEY, app_settings::VALUE])
        .filter(col(app_settings::KEY).eq(key_str))
        .first::<SettingRow>()
        .await?;

    if existing.is_some() {
        db::table(app_settings::TABLE)
            .filter(col(app_settings::KEY).eq(key_str))
            .update(Values::new().set(app_settings::VALUE, value))
            .await?;
    } else if let Err(err) = db::table(app_settings::TABLE)
        .insert(
            Values::new()
                .set(app_settings::KEY, key_str)
                .set(app_settings::VALUE, value),
        )
        .await
    {
        let updated = db::table(app_settings::TABLE)
            .filter(col(app_settings::KEY).eq(key_str))
            .update(Values::new().set(app_settings::VALUE, value))
            .await?;
        if updated == 0 {
            return Err(err);
        }
    }
    Ok(())
}

/// Runs enabled [`VinEnricherPlugin`] instances against `decoded` (strictly opt-in).
#[must_use]
pub fn run_vin_enricher_plugins(
    settings: &AppSettingsView,
    decoded: &DecodedVin,
) -> Option<VinEnrichment> {
    if !settings.plugin_nhtsa_vpic {
        return None;
    }
    let plugin = NhtsaVpicPlugin;
    plugin.enrich(decoded)
}

/// Runs enabled VIN enrichment plugins asynchronously, checking the BYOK
/// `auto-dev-vin` plugin first (via encrypted DB secret or `.env`) and falling
/// back to the zero-key `nhtsa-vpic` plugin when enabled.
pub async fn run_enabled_vin_enrichers(
    settings: &AppSettingsView,
    decoded: &DecodedVin,
) -> Option<VinEnrichment> {
    if let Ok(Some(wasm_enriched)) = crate::plugins::invoke_enabled_wasm_vin_enrichers(
        decoded,
        settings.allow_third_party_wasm_mem_override,
    )
    .await
    {
        return Some(wasm_enriched);
    }

    if crate::plugins::is_plugin_enabled("auto-dev-vin")
        .await
        .unwrap_or(false)
        && let Ok(Some(api_key)) =
            crate::plugins::load_decrypted_plugin_secret("auto-dev-vin", "api_key").await
        && let Some(enriched) = AutoDevVinPlugin::new(api_key).enrich(decoded)
    {
        return Some(enriched);
    }

    let nhtsa_enabled = settings.plugin_nhtsa_vpic
        || crate::plugins::is_plugin_enabled("nhtsa-vpic")
            .await
            .unwrap_or(false);
    if nhtsa_enabled {
        return NhtsaVpicPlugin.enrich(decoded);
    }
    None
}

/// Renders the matte Floating Islands Settings & Plugins page (`GET /settings`).
///
/// # Errors
///
/// Returns a [`laravel::Error`] if loading settings or rendering fails.
pub async fn settings_index() -> laravel::Result<View> {
    let settings = load_settings().await?;
    let plugin_cards = crate::plugins::load_plugin_dashboard_cards().await?;
    let host_wasm_max_mem_mb = crate::plugins::host_wasm_max_memory_mb();

    Ok(view(
        views::SETTINGS_INDEX,
        data! {
            settings => settings,
            plugin_cards => plugin_cards,
            host_wasm_max_mem_mb => host_wasm_max_mem_mb,
        },
    ))
}

/// Saves settings and redirects back to `/settings` (`POST /settings`, redirect-after-POST).
///
/// # Errors
///
/// Returns a [`laravel::Error`] if database persistence fails.
pub async fn settings_update(Form(form): Form<SettingsForm>) -> laravel::Result<Response> {
    let auto_vin = encode_bool(form_checked(form.auto_vehicle_from_vin.as_deref()));
    let vpic = encode_bool(form_checked(form.plugin_nhtsa_vpic.as_deref()));
    let register = form
        .default_register
        .as_deref()
        .and_then(ReadingRegister::parse)
        .unwrap_or(ReadingRegister::Technical);
    let window_mode = form
        .default_window_mode
        .as_deref()
        .and_then(WindowMode::parse)
        .unwrap_or_default();
    let spec_bands = encode_bool(form_checked(form.default_spec_bands.as_deref()));
    let map_mode = form
        .default_map_mode
        .as_deref()
        .and_then(MapDisplayMode::parse)
        .unwrap_or_default();

    let wasm_mem_override = encode_bool(form_checked(
        form.allow_third_party_wasm_mem_override.as_deref(),
    ));

    upsert_setting(SettingKey::AutoVehicleFromVin, auto_vin).await?;
    upsert_setting(SettingKey::PluginNhtsaVpic, vpic).await?;
    upsert_setting(SettingKey::DefaultRegister, register.as_str()).await?;
    upsert_setting(SettingKey::DefaultWindowMode, window_mode.as_str()).await?;
    upsert_setting(SettingKey::DefaultSpecBands, spec_bands).await?;
    upsert_setting(SettingKey::DefaultMapMode, map_mode.as_str()).await?;
    upsert_setting(
        SettingKey::AllowThirdPartyWasmMemOverride,
        wasm_mem_override,
    )
    .await?;

    Ok(Redirect::to(web::SETTINGS_SAVED).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_auto_dev_vin_response_extracts_model_trim_aspiration_and_fuel() {
        let turbo_json = br#"{
            "vinValid": true,
            "make": "Example",
            "model": "Hatch",
            "trim": "Turbo Sport",
            "engine": "2.3L I4 Turbocharged Gasoline"
        }"#;
        let parsed = parse_auto_dev_vin_response(turbo_json);
        assert_eq!(
            parsed,
            Some(VinEnrichment {
                model: Some("Hatch".to_owned()),
                trim: Some("Turbo Sport".to_owned()),
                aspiration: Some("turbo".to_owned()),
                fuel_type: Some("gasoline".to_owned()),
                source: VinDecodeSource::AutoDev,
            })
        );

        let err_json = br#"{"status": 401, "error": {"code": "API_KEY_NOT_RECOGNISED"}}"#;
        assert_eq!(parse_auto_dev_vin_response(err_json), None);
    }

    #[test]
    fn masked_17_vin_always_zeroes_check_digit_and_serial_suffix()
    -> Result<(), Box<dyn std::error::Error>> {
        let Some(decoded) = veda_core::vin::decode_vin("WP0AF2A99KS165242") else {
            return Err("expected valid VIN decode".into());
        };
        let masked = masked_17_vin(&decoded);
        assert_eq!(masked, "WP0AF2A90KS000000");
        assert_eq!(masked.len(), 17);
        assert!(!masked.contains("165242"));
        Ok(())
    }
}
