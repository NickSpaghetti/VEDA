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
use veda_core::vin::DecodedVin;

/// Setting key: automatically detect & create vehicles from embedded VINs (offline).
pub const KEY_AUTO_VEHICLE_FROM_VIN: &str = "auto_vehicle_from_vin";
/// Setting key: opt-in NHTSA vPIC partial-VIN enrichment plugin (off by default).
pub const KEY_PLUGIN_NHTSA_VPIC: &str = "plugin_nhtsa_vpic";
/// Setting key: default reading register (`plain` or `technical`).
pub const KEY_DEFAULT_REGISTER: &str = "default_register";
/// Setting key: default finding window highlight (`brackets`, `wash`, or `off`).
pub const KEY_DEFAULT_WINDOW_MODE: &str = "default_window_mode";
/// Setting key: default spec bands visibility (`1` or `0`).
pub const KEY_DEFAULT_SPEC_BANDS: &str = "default_spec_bands";
/// Setting key: default MAP pressure display (`abs` or `gauge`).
pub const KEY_DEFAULT_MAP_MODE: &str = "default_map_mode";

/// Metadata describing an optional plugin/add-on shown in `/settings`.
#[derive(Debug, Clone, Serialize)]
pub struct PluginDescriptor {
    /// Stable plugin identifier.
    pub id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// Category (`"VIN Enrichment"`, `"DTC Packs"`, etc.).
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
    pub source: &'static str,
}

/// Boundary trait for optional, community-extensible VIN enrichment plugins.
///
/// Plugins receive only the offline [`DecodedVin`] (which contains the masked
/// 11-character `masked_prefix` with the 6-digit serial number stripped) so
/// personally identifying serial numbers never leave VEDA's core ingest boundary.
pub trait VinEnricherPlugin: Send + Sync {
    /// Unique plugin identifier.
    fn id(&self) -> &'static str;

    /// Optionally enriches a vehicle using only its non-PII [`DecodedVin`] metadata.
    fn enrich(&self, decoded: &DecodedVin) -> Option<VinEnrichment>;
}

/// Built-in opt-in plugin querying the free, public-domain US NHTSA vPIC API
/// using **only** the masked 11-character VIN prefix + model year.
#[derive(Debug, Default)]
pub struct NhtsaVpicPlugin;

impl VinEnricherPlugin for NhtsaVpicPlugin {
    fn id(&self) -> &'static str {
        "nhtsa_vpic"
    }

    fn enrich(&self, decoded: &DecodedVin) -> Option<VinEnrichment> {
        // Never make outbound network requests during automated tests.
        if env::var("APP_ENV").is_ok_and(|v| v.eq_ignore_ascii_case("testing")) {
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
            source: "nhtsa_vpic",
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
    pub default_register: String,
    /// Default finding window mode (`brackets`, `wash`, or `off`).
    pub default_window_mode: String,
    /// Default spec bands visibility.
    pub default_spec_bands: bool,
    /// Default MAP display (`abs` or `gauge`).
    pub default_map_mode: String,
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

/// Loads all persisted settings with safe, privacy-first defaults.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if the database query fails.
pub async fn load_settings() -> laravel::Result<AppSettingsView> {
    let rows = db::table("app_settings")
        .select(["key", "value"])
        .get::<SettingRow>()
        .await?;
    let map: BTreeMap<String, String> = rows.into_iter().map(|r| (r.key, r.value)).collect();

    Ok(AppSettingsView {
        auto_vehicle_from_vin: map.get(KEY_AUTO_VEHICLE_FROM_VIN).is_none_or(|v| v == "1"),
        plugin_nhtsa_vpic: map.get(KEY_PLUGIN_NHTSA_VPIC).is_some_and(|v| v == "1"),
        default_register: map
            .get(KEY_DEFAULT_REGISTER)
            .cloned()
            .unwrap_or_else(|| "technical".to_owned()),
        default_window_mode: map
            .get(KEY_DEFAULT_WINDOW_MODE)
            .cloned()
            .unwrap_or_else(|| "brackets".to_owned()),
        default_spec_bands: map.get(KEY_DEFAULT_SPEC_BANDS).is_none_or(|v| v == "1"),
        default_map_mode: map
            .get(KEY_DEFAULT_MAP_MODE)
            .cloned()
            .unwrap_or_else(|| "abs".to_owned()),
    })
}

/// Upserts a single setting key in `app_settings`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if the database write fails.
pub async fn upsert_setting(key: &str, value: &str) -> laravel::Result<()> {
    let existing = db::table("app_settings")
        .select(["key", "value"])
        .filter(col("key").eq(key))
        .first::<SettingRow>()
        .await?;

    if existing.is_some() {
        db::table("app_settings")
            .filter(col("key").eq(key))
            .update(Values::new().set("value", value))
            .await?;
    } else {
        db::table("app_settings")
            .insert(Values::new().set("key", key).set("value", value))
            .await?;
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
            id: "nhtsa_vpic",
            name: "NHTSA vPIC Partial-VIN Enricher",
            category: "VIN Enrichment",
            description: "Enriches auto-detected vehicles with exact Model, Trim, Turbo/NA Aspiration, and Fuel Type from the US government public-domain vPIC API.",
            privacy_note: "Opt-in network call to vpic.nhtsa.dot.gov. Sends only the masked 11-character prefix (check digit and 6-digit serial number are stripped before leaving your machine).",
            setting_key: KEY_PLUGIN_NHTSA_VPIC,
            enabled: settings.plugin_nhtsa_vpic,
            installed: true,
        },
        PluginDescriptor {
            id: "oem_dtc_packs",
            name: "Community OEM DTC Packs (P1xxx / B1xxx / C1xxx / U1xxx)",
            category: "Diagnostic Packs",
            description: "Import community CSV or JSON OEM fault-code packs keyed by Make and VIN WMI without bundling proprietary manuals in VEDA core.",
            privacy_note: "100% local and offline. Packs stay on your machine.",
            setting_key: "plugin_oem_dtc_packs",
            enabled: false,
            installed: false,
        },
    ];

    Ok(view(
        "veda::settings.index",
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
    let auto_vin = if form.auto_vehicle_from_vin.as_deref() == Some("1") {
        "1"
    } else {
        "0"
    };
    let vpic = if form.plugin_nhtsa_vpic.as_deref() == Some("1") {
        "1"
    } else {
        "0"
    };
    let register = match form.default_register.as_deref() {
        Some("plain") => "plain",
        _ => "technical",
    };
    let window_mode = match form.default_window_mode.as_deref() {
        Some("wash") => "wash",
        Some("off") => "off",
        _ => "brackets",
    };
    let spec_bands = if form.default_spec_bands.as_deref() == Some("1") {
        "1"
    } else {
        "0"
    };
    let map_mode = match form.default_map_mode.as_deref() {
        Some("gauge") => "gauge",
        _ => "abs",
    };

    upsert_setting(KEY_AUTO_VEHICLE_FROM_VIN, auto_vin).await?;
    upsert_setting(KEY_PLUGIN_NHTSA_VPIC, vpic).await?;
    upsert_setting(KEY_DEFAULT_REGISTER, register).await?;
    upsert_setting(KEY_DEFAULT_WINDOW_MODE, window_mode).await?;
    upsert_setting(KEY_DEFAULT_SPEC_BANDS, spec_bands).await?;
    upsert_setting(KEY_DEFAULT_MAP_MODE, map_mode).await?;

    Ok(Redirect::to("/settings?saved=1").into_response())
}
