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
}

impl VinDecodeSource {
    /// Canonical wire string stored in `vehicles.vin_decode_source`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OfflineWmi => "offline_wmi",
            Self::NhtsaVpic => "nhtsa_vpic",
        }
    }
}

/// Stable identifier for built-in opt-in plugins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PluginId {
    /// NHTSA vPIC partial-VIN enricher.
    NhtsaVpic,
    /// Community OEM DTC pack loader.
    OemDtcPacks,
}

impl PluginId {
    /// Canonical plugin identifier string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NhtsaVpic => "nhtsa_vpic",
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

#[derive(Debug, FromRow)]
struct SettingRow {
    key: String,
    value: String,
}

/// Persisted settings view model passed to `veda::settings.index`.
#[derive(Debug, Clone, Serialize)]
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

/// Renders the matte Floating Islands Settings & Plugins page (`GET /settings`).
///
/// # Errors
///
/// Returns a [`laravel::Error`] if loading settings or rendering fails.
pub async fn settings_index() -> laravel::Result<View> {
    let settings = load_settings().await?;
    let plugins = vec![
        PluginDescriptor {
            id: PluginId::NhtsaVpic.as_str(),
            name: "NHTSA vPIC Partial-VIN Enricher",
            category: "VIN Enrichment",
            description: "Enriches auto-detected vehicles with exact Model, Trim, Turbo/NA Aspiration, and Fuel Type from the US government public-domain vPIC API.",
            privacy_note: "Opt-in network call to vpic.nhtsa.dot.gov. Sends only the masked 11-character prefix (check digit and 6-digit serial number are stripped before leaving your machine).",
            setting_key: SettingKey::PluginNhtsaVpic.as_str(),
            enabled: settings.plugin_nhtsa_vpic,
            installed: true,
        },
        PluginDescriptor {
            id: PluginId::OemDtcPacks.as_str(),
            name: "Community OEM DTC Packs (P1xxx / B1xxx / C1xxx / U1xxx)",
            category: "Diagnostic Packs",
            description: "Import community CSV or JSON OEM fault-code packs keyed by Make and VIN WMI without bundling proprietary manuals in VEDA core.",
            privacy_note: "100% local and offline. Packs stay on your machine.",
            setting_key: SettingKey::PluginOemDtcPacks.as_str(),
            enabled: false,
            installed: false,
        },
    ];

    Ok(view(
        views::SETTINGS_INDEX,
        data! {
            settings => settings,
            plugins => plugins,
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

    upsert_setting(SettingKey::AutoVehicleFromVin, auto_vin).await?;
    upsert_setting(SettingKey::PluginNhtsaVpic, vpic).await?;
    upsert_setting(SettingKey::DefaultRegister, register.as_str()).await?;
    upsert_setting(SettingKey::DefaultWindowMode, window_mode.as_str()).await?;
    upsert_setting(SettingKey::DefaultSpecBands, spec_bands).await?;
    upsert_setting(SettingKey::DefaultMapMode, map_mode.as_str()).await?;

    Ok(Redirect::to(web::SETTINGS_SAVED).into_response())
}
