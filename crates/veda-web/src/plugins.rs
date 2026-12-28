#![forbid(unsafe_code)]

//! Plugin registry persistence, secret management, and dashboard handlers.
//!
//! Manages encrypted-at-rest API keys, Tier-1 Data Packs, Tier-2 WASM plugins,
//! and `/settings` Plugins Dashboard hypermedia routes.

use std::collections::BTreeMap;

use laravel::axum::extract::{Form, Path as RoutePath, Query};
use laravel::axum::http::{HeaderMap, HeaderName, HeaderValue};
use laravel::db::{self, FromRow, Values, col};
use laravel::http::{IntoResponse, Redirect, Request, Response, StatusCode, UploadedFile};
use laravel::validation::Valid;
use laravel::view::{View, data, view};
use serde::{Deserialize, Serialize};
use veda_core::build_profile::VehicleBuildProfile;
use veda_core::data_pack::{
    DataPack, MAX_DATA_PACK_BYTES, OemDtcPackEntry, data_pack_sha256, parse_data_pack_toml,
};
use veda_core::plugin::{
    DEFAULT_WASM_MAX_MEM_MB, PluginManifest, PluginPanelScope, PluginTier,
    builtin_plugin_manifests, parse_manifest_toml,
};
use veda_core::plugin_ui::Panel;
use veda_core::vin::DecodedVin;
use veda_core::wasm_runtime::{
    DEFAULT_WASM_FUEL_BUDGET, WasmLimits, WasmStatus, extract_manifest_from_wasm,
    invoke_wasm_plugin, validate_wasm_binary,
};

use crate::blobs::BlobStore;
use crate::handlers::{current_timestamp_string, lookup_blob_sha256, upsert_blob_record};
use crate::public_id;
use crate::routes::{views, web};
use crate::schema::{installed_plugins, plugin_config_values};
use crate::secrets::{decrypt_secret, encrypt_secret, sign_panel_state, verify_panel_state};
use crate::settings::{VinDecodeSource, VinEnrichment, masked_17_vin};

/// Environment variable allowing self-hosters to raise the per-plugin WASM memory ceiling.
pub const ENV_WASM_MAX_MEM_MB: &str = "VEDA_WASM_MAX_MEM_MB";

/// Maximum allowed size in bytes for a separately uploaded `veda-plugin.toml` manifest.
const MAX_MANIFEST_BYTES: usize = 64 * 1024;

/// Bounded concurrency semaphore preventing concurrent WASM calls from exhausting RAM or blocking Tokio workers.
static WASM_EXEC_SEMAPHORE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

#[derive(Debug, FromRow)]
struct ExistingPluginRow {
    id: i64,
    tier: String,
}

async fn run_wasm_offloaded(
    wasm_bytes: Vec<u8>,
    hook: String,
    payload: serde_json::Value,
    limits: WasmLimits,
) -> Result<veda_core::wasm_runtime::WasmExecutionReport, String> {
    let _permit = WASM_EXEC_SEMAPHORE
        .acquire()
        .await
        .map_err(|_| "WASM execution queue closed.".to_owned())?;
    tokio::task::spawn_blocking(move || invoke_wasm_plugin(&wasm_bytes, &hook, &payload, limits))
        .await
        .map_err(|e| format!("WASM worker task failed: {e}"))
}

#[derive(Debug, Clone, FromRow)]
struct InstalledPluginRow {
    id: i64,
    plugin_id: String,
    source_type: String,
    sha256: Option<String>,
    pack_blob_id: Option<i64>,
    wasm_blob_id: Option<i64>,
    enabled: i64,
}

/// Multipart form payload for `POST /settings/plugins/install-pack`.
#[laravel::input]
#[validate(anyone)]
#[derive(Debug)]
pub struct InstallPackInput {
    pack_file: Option<UploadedFile>,
    expected_sha256: Option<String>,
}

/// Multipart form payload for `POST /settings/plugins/install-wasm`.
#[laravel::input]
#[validate(anyone)]
#[derive(Debug)]
pub struct InstallWasmInput {
    manifest_file: Option<UploadedFile>,
    wasm_file: Option<UploadedFile>,
    expected_sha256: Option<String>,
}

/// View model for a vehicle spec preset loaded from an enabled Tier-1 Data Pack.
#[derive(Debug, Clone, Serialize)]
pub struct DataPackVehicleSpecView {
    /// Full preset key formatted as `"{pack_id}/{spec_key}"`.
    pub key: String,
    /// Display name of the vehicle spec.
    pub name: String,
    /// Plain English summary.
    pub summary: String,
    /// Originating Data Pack display name.
    pub pack_name: String,
}

#[derive(Debug, Clone, FromRow)]
struct SecretHintRow {
    installed_plugin_id: i64,
    config_key: String,
    key_hint: Option<String>,
}

#[derive(Debug, Clone, FromRow)]
struct SecretCipherRow {
    ciphertext_hex: Option<String>,
    nonce_hex: Option<String>,
}

#[laravel::input]
#[derive(Debug)]
struct SaveSecretInput {
    config_key: Option<String>,
    secret_value: Option<String>,
    surface: Option<String>,
}

#[laravel::input]
#[derive(Debug)]
struct ClearSecretInput {
    config_key: Option<String>,
    surface: Option<String>,
}

/// Optional query parameters selecting which surface renders a plugin config partial.
#[derive(Debug, Default, Deserialize)]
pub struct PluginPanelSurfaceQuery {
    /// Target surface: `"settings"`, `"drawer"`, or `"list"`.
    #[serde(default)]
    pub surface: Option<String>,
}

/// View model for one non-secret plugin configuration field in `/settings#sec-plugins`.
#[derive(Debug, Clone, Serialize)]
pub struct PluginConfigFieldView {
    /// Declared lowercase `snake_case` config key.
    pub key: String,
    /// Human-readable field label.
    pub label: String,
    /// Helper description shown below the label.
    pub description: String,
    /// Effective current value from DB, `.env`, or default.
    pub value: String,
    /// Placeholder hint when empty.
    pub placeholder: String,
    /// Canonical `.env` variable name.
    pub env_var: String,
    /// Whether the active value comes from an environment variable.
    pub from_env: bool,
}

#[derive(Debug, FromRow)]
struct PlainConfigRow {
    installed_plugin_id: i64,
    config_key: String,
    plain_value: Option<String>,
}

/// View model rendered for one plugin card in `/settings#sec-plugins`.
#[derive(Debug, Clone, Serialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "flat Jinja view-model flags for plugin card badges"
)]
pub struct PluginDashboardCard {
    /// Unique lowercase plugin slug.
    pub plugin_id: String,
    /// Human-readable display name.
    pub name: String,
    /// Semantic version.
    pub version: String,
    /// Tier badge label: `Built-in`, `Data Pack`, or `WASM`.
    pub tier_label: String,
    /// Supported target surface badges: `Web`, `CLI`, `TUI`, or `MCP`.
    pub target_labels: Vec<String>,
    /// Concise Plain English description.
    pub description: String,
    /// Whether this plugin is currently enabled.
    pub enabled: bool,
    /// Whether this plugin requires an API key before enabling.
    pub requires_api_key: bool,
    /// Non-secret configuration fields editable directly in `/settings#sec-plugins`.
    pub config_fields: Vec<PluginConfigFieldView>,
    /// Whether this plugin exposes editable settings or an API key.
    pub has_settings: bool,
    /// Whether an environment variable currently overrides this plugin's enabled state.
    pub env_enabled_override: bool,
    /// Config key of the primary secret field, such as `"api_key"`.
    pub secret_key_name: Option<String>,
    /// Human-readable label for the secret field.
    pub secret_label: Option<String>,
    /// Helper text for the secret field.
    pub secret_description: Option<String>,
    /// Masked hint such as `••••4f9a` when a secret is stored at rest or via `.env`.
    pub saved_key_hint: Option<String>,
    /// Whether the active secret is supplied by an environment variable in `.env`.
    pub key_from_env: bool,
    /// Canonical `.env` variable name for the secret field, such as `VEDA_PLUGIN_AUTO_DEV_VIN_API_KEY`.
    pub secret_env_var: Option<String>,
    /// Compact capability summary items such as `"Reads: Masked VIN"`.
    pub capabilities_summary: Vec<String>,
    /// Requested memory cap in MiB.
    pub max_memory_mb: u16,
    /// Whether the requested memory cap exceeds the host's configured ceiling.
    pub exceeds_host_memory_cap: bool,
    /// Whether this plugin was installed via BYOP and can be uninstalled.
    pub is_removable: bool,
    /// Short verified SHA-256 prefix for BYOP Data Packs.
    pub sha256_short: Option<String>,
}

/// Computes the canonical environment variable name for a plugin config key.
///
/// Maps `"auto-dev-vin"` and `"api_key"` to `"VEDA_PLUGIN_AUTO_DEV_VIN_API_KEY"`.
#[must_use]
pub fn plugin_config_env_var(plugin_id: &str, config_key: &str) -> String {
    let pid = plugin_id.replace('-', "_").to_ascii_uppercase();
    let key = config_key.replace('-', "_").to_ascii_uppercase();
    format!("VEDA_PLUGIN_{pid}_{key}")
}

/// Computes the canonical environment variable name to auto-enable a plugin.
///
/// Maps `"auto-dev-vin"` to `"VEDA_PLUGIN_AUTO_DEV_VIN_ENABLED"`.
#[must_use]
pub fn plugin_enabled_env_var(plugin_id: &str) -> String {
    let pid = plugin_id.replace('-', "_").to_ascii_uppercase();
    format!("VEDA_PLUGIN_{pid}_ENABLED")
}

fn env_secret_value(plugin_id: &str, config_key: &str) -> Option<String> {
    let name = plugin_config_env_var(plugin_id, config_key);
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

fn env_plugin_enabled_override(plugin_id: &str) -> Option<bool> {
    let name = plugin_enabled_env_var(plugin_id);
    std::env::var(name)
        .ok()
        .and_then(|raw| match raw.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Some(true),
            "0" | "false" | "no" | "off" => Some(false),
            _ => None,
        })
}

fn mask_hint(plaintext: &str) -> String {
    let chars: Vec<char> = plaintext.chars().collect();
    if chars.len() >= 8 {
        let tail: String = chars[chars.len() - 4..].iter().collect();
        format!("••••{tail}")
    } else {
        "••••".to_owned()
    }
}

/// Reads the host WASM per-plugin memory ceiling in MiB, defaulting to 8 MiB.
#[must_use]
pub fn host_wasm_max_memory_mb() -> u16 {
    std::env::var(ENV_WASM_MAX_MEM_MB)
        .ok()
        .and_then(|v| v.trim().parse::<u16>().ok())
        .filter(|&m| m > 0)
        .unwrap_or(DEFAULT_WASM_MAX_MEM_MB)
}

/// Ensures all first-party built-in plugin manifests have rows in `installed_plugins`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if database reads or inserts fail.
pub async fn ensure_builtin_plugins_seeded() -> laravel::Result<()> {
    let now = current_timestamp_string();
    for m in builtin_plugin_manifests() {
        let exists = db::table(installed_plugins::TABLE)
            .select([installed_plugins::ID])
            .filter(col(installed_plugins::PLUGIN_ID).eq(m.id.as_str()))
            .first::<IdOnlyRow>()
            .await?;
        if exists.is_none() {
            let values = Values::new()
                .set(installed_plugins::PUBLIC_ID, public_id::new_plugin_id())
                .set(installed_plugins::PLUGIN_ID, m.id.as_str())
                .set(installed_plugins::NAME, m.name.as_str())
                .set(installed_plugins::VERSION, m.version.as_str())
                .set(installed_plugins::TIER, m.tier.as_str())
                .set(installed_plugins::SOURCE_TYPE, "builtin")
                .set(
                    installed_plugins::MAX_MEMORY_MB,
                    i64::from(m.requested_memory_mb()),
                )
                .set(installed_plugins::ENABLED, i64::from(m.default_enabled))
                .set(installed_plugins::CREATED_AT, now.clone())
                .set(installed_plugins::UPDATED_AT, now.clone());
            // Ignore race if two concurrent requests seed simultaneously.
            let _ = db::table(installed_plugins::TABLE)
                .insert_get_id(values, installed_plugins::ID)
                .await;
        }
    }
    Ok(())
}

#[derive(Debug, FromRow)]
struct IdOnlyRow {
    id: i64,
}

fn find_manifest(plugin_id: &str) -> Option<PluginManifest> {
    builtin_plugin_manifests()
        .into_iter()
        .find(|m| m.id == plugin_id)
}

fn build_capabilities_summary(m: &PluginManifest) -> Vec<String> {
    let mut items = Vec::new();
    if m.capabilities.reads_masked_vin {
        items.push("Reads: Masked VIN".to_owned());
    }
    if m.capabilities.reads_session_telemetry {
        items.push("Reads: Session Telemetry".to_owned());
    }
    if m.capabilities.allowed_http_hosts.is_empty() {
        items.push("Network: Offline".to_owned());
    } else {
        items.push(format!(
            "Network: {}",
            m.capabilities.allowed_http_hosts.join(", ")
        ));
    }
    if !m.ui_panels.is_empty() {
        let names: Vec<&str> = m.ui_panels.iter().map(|p| p.title.as_str()).collect();
        items.push(format!("Sidebar Panel: {}", names.join(", ")));
    }
    items.push(format!("Memory cap: {} MiB", m.requested_memory_mb()));
    items
}

/// View model for one button rendered inside the Right Tool Rail.
#[derive(Debug, Clone, Serialize)]
pub struct RailToolButtonView {
    /// Unique tool ID formatted as `"{plugin_id}:{panel_id}"`.
    pub tool_id: String,
    /// Owning plugin slug used for in-place Right Tool Rail settings.
    pub plugin_id: String,
    /// Whether the owning plugin declares configurable fields or a secret key.
    pub has_settings: bool,
    /// Display title for tooltip and drawer header.
    pub title: String,
    /// Built-in VEDA icon key.
    pub icon: String,
    /// HTMX URL that renders this panel's body.
    pub url: String,
    /// Optional provenance badge shown for third-party plugins.
    pub badge: String,
    /// Optional quiet subtitle shown in the drawer header.
    pub meta: String,
    /// Whether this panel comes from a third-party plugin rather than a built-in.
    pub is_third_party: bool,
}

fn builtin_panel_url(plugin_id: &str, panel_id: &str, session_id: Option<&str>) -> Option<String> {
    match (plugin_id, panel_id) {
        ("dtc-lookup", "dtc-lookup") => Some(web::TOOLS_DTC_LOOKUP.to_owned()),
        ("unit-calculators", "calculators") => Some(web::TOOLS_CALCULATORS.to_owned()),
        ("diagnostic-chat", "diagnostic-chat") => Some(web::TOOLS_DIAGNOSTIC_CHAT.to_owned()),
        ("engine-locator", "locator-rail") => Some(match session_id {
            Some(pid) if !pid.is_empty() => {
                format!("{}?session={pid}", web::TOOLS_ENGINE_LOCATOR_PANEL)
            }
            _ => web::TOOLS_ENGINE_LOCATOR_PANEL.to_owned(),
        }),
        _ => None,
    }
}

/// Optional query parameters for `GET /tools/rail`.
#[derive(Debug, Default, Deserialize)]
pub struct ToolsRailQuery {
    /// Active session public ID when rendering inside a session workbench.
    #[serde(default)]
    pub session: Option<String>,
}

async fn load_installed_plugin_manifest(
    row: &InstalledPluginRow,
    store: &BlobStore,
) -> Option<PluginManifest> {
    if let Some(m) = find_manifest(&row.plugin_id) {
        return Some(m);
    }
    let blob_id = row.pack_blob_id?;
    let sha = lookup_blob_sha256(blob_id).await.ok()?;
    let bytes = store.get(&sha).ok()?;
    let text = std::str::from_utf8(&bytes).ok()?;
    parse_manifest_toml(text).ok()
}

/// View model for one full page contributed to the Left Navigation Sidebar.
#[derive(Debug, Clone, Serialize)]
pub struct NavPluginPageView {
    /// Target URL formatted as `/p/{plugin_id}/{page_slug}`.
    pub href: String,
    /// Display label shown in the Left Navigation Sidebar.
    pub title: String,
    /// Built-in VEDA icon key.
    pub icon: String,
    /// Human-readable plugin name for tooltip provenance.
    pub plugin_name: String,
}

/// Renders dynamic Right Tool Rail buttons from enabled plugins.
///
/// Includes built-in and installed plugins declaring `[[ui_panels]]`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying `installed_plugins` fails.
pub async fn tools_rail_fragment(Query(query): Query<ToolsRailQuery>) -> laravel::Result<View> {
    ensure_builtin_plugins_seeded().await?;
    let active_session = query
        .session
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let rows = db::table(installed_plugins::TABLE)
        .select([
            installed_plugins::ID,
            installed_plugins::PLUGIN_ID,
            installed_plugins::SOURCE_TYPE,
            installed_plugins::SHA256,
            installed_plugins::PACK_BLOB_ID,
            installed_plugins::WASM_BLOB_ID,
            installed_plugins::ENABLED,
        ])
        .order_by(col(installed_plugins::ID).asc())
        .get::<InstalledPluginRow>()
        .await?;

    let store = BlobStore::from_env();
    let mut native_global: Vec<RailToolButtonView> = Vec::new();
    let mut plugin_global: Vec<RailToolButtonView> = Vec::new();

    for r in rows {
        let enabled = env_plugin_enabled_override(&r.plugin_id).unwrap_or(r.enabled != 0);
        if !enabled {
            continue;
        }
        let Some(manifest) = load_installed_plugin_manifest(&r, &store).await else {
            continue;
        };
        for panel in &manifest.ui_panels {
            let include_panel = match panel.scope {
                PluginPanelScope::Global => true,
                PluginPanelScope::Session => active_session.is_some(),
            };
            if !include_panel {
                continue;
            }
            let url = if manifest.tier == PluginTier::Builtin {
                let Some(u) = builtin_panel_url(&manifest.id, &panel.id, active_session) else {
                    continue;
                };
                u
            } else if manifest.tier == PluginTier::Wasm && r.wasm_blob_id.is_some() {
                format!("/plugins/{}/panels/{}", manifest.id, panel.id)
            } else {
                continue;
            };
            let is_third_party = manifest.tier != PluginTier::Builtin;
            let has_settings =
                !manifest.config_fields.is_empty() || manifest.primary_secret_field().is_some();
            let btn = RailToolButtonView {
                tool_id: format!("{}:{}", manifest.id, panel.id),
                plugin_id: manifest.id.clone(),
                has_settings,
                title: panel.title.clone(),
                icon: panel.icon.clone(),
                url,
                badge: if is_third_party {
                    manifest.tier.label().to_owned()
                } else {
                    String::new()
                },
                meta: format!("{} v{}", manifest.id, manifest.version),
                is_third_party,
            };
            if is_third_party {
                plugin_global.push(btn);
            } else {
                native_global.push(btn);
            }
        }
    }

    Ok(view(
        views::TOOLS_RAIL,
        data! {
            native_global => native_global,
            plugin_global => plugin_global
        },
    ))
}

/// Renders the Left Navigation Sidebar `Plugins` section from enabled plugins.
///
/// Includes enabled plugins declaring `[[ui_pages]]`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying `installed_plugins` fails.
pub async fn tools_nav_plugins_fragment() -> laravel::Result<View> {
    ensure_builtin_plugins_seeded().await?;

    let rows = db::table(installed_plugins::TABLE)
        .select([
            installed_plugins::ID,
            installed_plugins::PLUGIN_ID,
            installed_plugins::SOURCE_TYPE,
            installed_plugins::SHA256,
            installed_plugins::PACK_BLOB_ID,
            installed_plugins::WASM_BLOB_ID,
            installed_plugins::ENABLED,
        ])
        .order_by(col(installed_plugins::ID).asc())
        .get::<InstalledPluginRow>()
        .await?;

    let store = BlobStore::from_env();
    let mut pages: Vec<NavPluginPageView> = Vec::new();

    for r in rows {
        let enabled = env_plugin_enabled_override(&r.plugin_id).unwrap_or(r.enabled != 0);
        if !enabled {
            continue;
        }
        let Some(manifest) = load_installed_plugin_manifest(&r, &store).await else {
            continue;
        };
        for page in &manifest.ui_pages {
            pages.push(NavPluginPageView {
                href: format!("/p/{}/{}", manifest.id, page.slug),
                title: page.title.clone(),
                icon: page.icon.clone(),
                plugin_name: manifest.name.clone(),
            });
        }
    }

    Ok(view(views::TOOLS_NAV_PLUGINS, data! { pages => pages }))
}

struct LoadedWasmUiPlugin {
    manifest: PluginManifest,
    wasm_bytes: Vec<u8>,
}

async fn load_enabled_wasm_ui_plugin(
    plugin_id: &str,
) -> laravel::Result<Result<LoadedWasmUiPlugin, (StatusCode, String)>> {
    let row = db::table(installed_plugins::TABLE)
        .select([
            installed_plugins::ID,
            installed_plugins::PLUGIN_ID,
            installed_plugins::SOURCE_TYPE,
            installed_plugins::SHA256,
            installed_plugins::PACK_BLOB_ID,
            installed_plugins::WASM_BLOB_ID,
            installed_plugins::ENABLED,
        ])
        .filter(col(installed_plugins::PLUGIN_ID).eq(plugin_id))
        .first::<InstalledPluginRow>()
        .await?;

    let Some(r) = row else {
        return Ok(Err((StatusCode::NOT_FOUND, "Plugin not found.".to_owned())));
    };
    let enabled = env_plugin_enabled_override(&r.plugin_id).unwrap_or(r.enabled != 0);
    if !enabled {
        return Ok(Err((
            StatusCode::FORBIDDEN,
            "Plugin is currently disabled.".to_owned(),
        )));
    }
    let Some(wasm_blob_id) = r.wasm_blob_id else {
        return Ok(Err((
            StatusCode::BAD_REQUEST,
            "Plugin does not contain an executable WASM module.".to_owned(),
        )));
    };
    let store = BlobStore::from_env();
    let Some(manifest) = load_installed_plugin_manifest(&r, &store).await else {
        return Ok(Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            "Failed to load plugin manifest.".to_owned(),
        )));
    };
    let wasm_sha = lookup_blob_sha256(wasm_blob_id).await?;
    let wasm_bytes = store.get(&wasm_sha)?;
    if let Some(expected_sha) = r.sha256.as_deref()
        && !data_pack_sha256(&wasm_bytes).eq_ignore_ascii_case(expected_sha)
    {
        return Ok(Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            "Stored WASM blob failed SHA-256 integrity check.".to_owned(),
        )));
    }
    Ok(Ok(LoadedWasmUiPlugin {
        manifest,
        wasm_bytes,
    }))
}

async fn invoke_wasm_ui_hook(
    loaded: &LoadedWasmUiPlugin,
    hook: &str,
    payload: &serde_json::Value,
) -> Result<Panel, (StatusCode, String)> {
    let allow_override = crate::settings::load_settings()
        .await
        .is_ok_and(|s| s.allow_third_party_wasm_mem_override);
    let host_cap = host_wasm_max_memory_mb();
    let requested = loaded.manifest.requested_memory_mb();
    let max_mb = if allow_override {
        requested
    } else {
        requested.min(host_cap)
    };
    let limits = WasmLimits {
        max_memory_bytes: usize::from(max_mb) * 1024 * 1024,
        fuel_budget: DEFAULT_WASM_FUEL_BUDGET,
    };

    let span = tracing::info_span!(
        "veda.plugin.wasm.ui",
        plugin.id = %loaded.manifest.id,
        plugin.hook = hook,
        plugin.max_memory_mb = max_mb,
        plugin.peak_memory_bytes = tracing::field::Empty,
        plugin.fuel_consumed = tracing::field::Empty,
        plugin.status = tracing::field::Empty,
    );
    let report = run_wasm_offloaded(
        loaded.wasm_bytes.clone(),
        hook.to_owned(),
        payload.clone(),
        limits,
    )
    .await
    .map_err(|e| (StatusCode::BAD_GATEWAY, e))?;
    span.record("plugin.peak_memory_bytes", report.peak_memory_bytes);
    span.record("plugin.fuel_consumed", report.fuel_consumed);
    span.record("plugin.status", format!("{:?}", report.status));

    if report.status != WasmStatus::Ok {
        let msg = report
            .error
            .unwrap_or_else(|| "WASM plugin execution failed.".to_owned());
        return Err((StatusCode::BAD_GATEWAY, msg));
    }
    let Some(output) = report.output else {
        return Err((
            StatusCode::BAD_GATEWAY,
            "WASM plugin returned no UI output.".to_owned(),
        ));
    };
    Panel::from_json_value(output).map_err(|e| (StatusCode::BAD_GATEWAY, e))
}

fn encode_signed_state(plugin_id: &str, target_id: &str, panel: &Panel) -> String {
    panel
        .state
        .as_ref()
        .and_then(|s| serde_json::to_string(s).ok())
        .map(|raw| sign_panel_state(plugin_id, target_id, &raw))
        .unwrap_or_default()
}

fn split_form_action(
    plugin_id: &str,
    target_id: &str,
    mut form: BTreeMap<String, String>,
) -> (
    Option<String>,
    Option<serde_json::Value>,
    BTreeMap<String, String>,
) {
    let action_id = form.remove("__action_id");
    let state = form
        .remove("__state")
        .and_then(|tok| verify_panel_state(plugin_id, target_id, &tok));
    (action_id, state, form)
}

/// Renders a Tier-2 WASM Right Tool Rail panel for `GET /plugins/{plugin_id}/panels/{panel_id}`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying plugin storage fails.
pub async fn plugin_panel_show(
    RoutePath((plugin_id, panel_id)): RoutePath<(String, String)>,
) -> laravel::Result<Response> {
    let loaded = match load_enabled_wasm_ui_plugin(&plugin_id).await? {
        Ok(v) => v,
        Err((status, msg)) => return Ok((status, msg).into_response()),
    };
    if !loaded.manifest.ui_panels.iter().any(|p| p.id == panel_id) {
        return Ok((StatusCode::NOT_FOUND, "Panel not declared by plugin.").into_response());
    }
    let initial_state = if plugin_id == crate::kingpro::KINGPRO_PLUGIN_ID {
        let host_status = crate::kingpro::load_safe_host_status(None).await?;
        crate::kingpro::attach_host_status(None, host_status)
    } else {
        serde_json::Value::Null
    };
    let payload = serde_json::json!({
        "panel_id": panel_id,
        "action_id": serde_json::Value::Null,
        "values": {},
        "state": initial_state,
    });
    match invoke_wasm_ui_hook(&loaded, "render_panel", &payload).await {
        Ok(panel) => {
            let state_json = encode_signed_state(&plugin_id, &panel_id, &panel);
            let action_url = format!("/plugins/{plugin_id}/panels/{panel_id}/action");
            Ok(view(
                views::TOOLS_PLUGIN_PANEL,
                data! {
                    panel => panel,
                    action_url => action_url,
                    state_json => state_json
                },
            )
            .into_response())
        }
        Err((status, msg)) => Ok((status, msg).into_response()),
    }
}

/// Handles an HTMX action for `POST /plugins/{plugin_id}/panels/{panel_id}/action`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying plugin storage fails.
pub async fn plugin_panel_action(
    RoutePath((plugin_id, panel_id)): RoutePath<(String, String)>,
    Form(form): Form<BTreeMap<String, String>>,
) -> laravel::Result<Response> {
    let loaded = match load_enabled_wasm_ui_plugin(&plugin_id).await? {
        Ok(v) => v,
        Err((status, msg)) => return Ok((status, msg).into_response()),
    };
    if !loaded.manifest.ui_panels.iter().any(|p| p.id == panel_id) {
        return Ok((StatusCode::NOT_FOUND, "Panel not declared by plugin.").into_response());
    }
    let (action_id, mut state, values) = split_form_action(&plugin_id, &panel_id, form);
    if plugin_id == crate::kingpro::KINGPRO_PLUGIN_ID {
        let host_err =
            crate::kingpro::handle_wizard_host_action(action_id.as_deref(), &values).await;
        let host_status = crate::kingpro::load_safe_host_status(host_err).await?;
        state = Some(crate::kingpro::attach_host_status(state, host_status));
    }
    let payload = serde_json::json!({
        "panel_id": panel_id,
        "action_id": action_id,
        "values": values,
        "state": state,
    });
    match invoke_wasm_ui_hook(&loaded, "render_panel", &payload).await {
        Ok(panel) => {
            let state_json = encode_signed_state(&plugin_id, &panel_id, &panel);
            let action_url = format!("/plugins/{plugin_id}/panels/{panel_id}/action");
            Ok(view(
                views::TOOLS_PLUGIN_PANEL,
                data! {
                    panel => panel,
                    action_url => action_url,
                    state_json => state_json
                },
            )
            .into_response())
        }
        Err((status, msg)) => Ok((status, msg).into_response()),
    }
}

/// Renders a built-in or Tier-2 WASM plugin page for `GET /p/{plugin_id}/{page_slug}`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying plugin storage fails.
pub async fn plugin_page_show(
    RoutePath((plugin_id, page_slug)): RoutePath<(String, String)>,
    Query(query): Query<crate::locator::LocatorWorkbenchQuery>,
) -> laravel::Result<Response> {
    if plugin_id == "engine-locator" && page_slug == "workbench" {
        return crate::locator::locator_workbench_page(query).await;
    }

    let loaded = match load_enabled_wasm_ui_plugin(&plugin_id).await? {
        Ok(v) => v,
        Err((status, msg)) => return Ok((status, msg).into_response()),
    };
    if !loaded.manifest.ui_pages.iter().any(|p| p.slug == page_slug) {
        return Ok((StatusCode::NOT_FOUND, "Page not declared by plugin.").into_response());
    }
    let initial_state = if plugin_id == crate::kingpro::KINGPRO_PLUGIN_ID {
        let host_status = crate::kingpro::load_safe_host_status(None).await?;
        let base = query
            .step
            .map(|s| serde_json::json!({ "step": s.clamp(1, 5) }));
        crate::kingpro::attach_host_status(base, host_status)
    } else {
        serde_json::Value::Null
    };
    let payload = serde_json::json!({
        "page_slug": page_slug,
        "action_id": serde_json::Value::Null,
        "values": {},
        "state": initial_state,
    });
    match invoke_wasm_ui_hook(&loaded, "render_page", &payload).await {
        Ok(panel) => {
            let state_json = encode_signed_state(&plugin_id, &page_slug, &panel);
            let action_url = format!("/p/{plugin_id}/{page_slug}/action");
            Ok(view(
                views::PLUGIN_PAGE_SHOW,
                data! {
                    panel => panel,
                    action_url => action_url,
                    state_json => state_json,
                    plugin_id => plugin_id,
                    plugin_name => loaded.manifest.name,
                    plugin_version => loaded.manifest.version,
                    tier_label => loaded.manifest.tier.label()
                },
            )
            .into_response())
        }
        Err((status, msg)) => Ok((status, msg).into_response()),
    }
}

/// Handles an HTMX action for `POST /p/{plugin_id}/{page_slug}/action`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying plugin storage fails.
pub async fn plugin_page_action(
    RoutePath((plugin_id, page_slug)): RoutePath<(String, String)>,
    Form(form): Form<BTreeMap<String, String>>,
) -> laravel::Result<Response> {
    let loaded = match load_enabled_wasm_ui_plugin(&plugin_id).await? {
        Ok(v) => v,
        Err((status, msg)) => return Ok((status, msg).into_response()),
    };
    if !loaded.manifest.ui_pages.iter().any(|p| p.slug == page_slug) {
        return Ok((StatusCode::NOT_FOUND, "Page not declared by plugin.").into_response());
    }
    let (action_id, mut state, values) = split_form_action(&plugin_id, &page_slug, form);
    if plugin_id == crate::kingpro::KINGPRO_PLUGIN_ID {
        let host_err =
            crate::kingpro::handle_wizard_host_action(action_id.as_deref(), &values).await;
        let host_status = crate::kingpro::load_safe_host_status(host_err).await?;
        state = Some(crate::kingpro::attach_host_status(state, host_status));
    }
    let payload = serde_json::json!({
        "page_slug": page_slug,
        "action_id": action_id,
        "values": values,
        "state": state,
    });
    match invoke_wasm_ui_hook(&loaded, "render_page", &payload).await {
        Ok(panel) => {
            let state_json = encode_signed_state(&plugin_id, &page_slug, &panel);
            let action_url = format!("/p/{plugin_id}/{page_slug}/action");
            Ok(view(
                views::TOOLS_PLUGIN_PANEL,
                data! {
                    panel => panel,
                    action_url => action_url,
                    state_json => state_json
                },
            )
            .into_response())
        }
        Err((status, msg)) => Ok((status, msg).into_response()),
    }
}

/// Loads all plugin dashboard cards for rendering inside `/settings`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying plugin tables fails.
#[expect(
    clippy::too_many_lines,
    reason = "projects both built-in manifests and installed BYOP Data Packs into dashboard cards"
)]
pub async fn load_plugin_dashboard_cards() -> laravel::Result<Vec<PluginDashboardCard>> {
    ensure_builtin_plugins_seeded().await?;

    let rows = db::table(installed_plugins::TABLE)
        .select([
            installed_plugins::ID,
            installed_plugins::PLUGIN_ID,
            installed_plugins::SOURCE_TYPE,
            installed_plugins::SHA256,
            installed_plugins::PACK_BLOB_ID,
            installed_plugins::WASM_BLOB_ID,
            installed_plugins::ENABLED,
        ])
        .get::<InstalledPluginRow>()
        .await?;

    let secret_rows = db::table(plugin_config_values::TABLE)
        .select([
            plugin_config_values::INSTALLED_PLUGIN_ID,
            plugin_config_values::CONFIG_KEY,
            plugin_config_values::KEY_HINT,
        ])
        .filter(col(plugin_config_values::IS_SECRET).eq(1_i64))
        .get::<SecretHintRow>()
        .await?;

    let plain_rows = db::table(plugin_config_values::TABLE)
        .select([
            plugin_config_values::INSTALLED_PLUGIN_ID,
            plugin_config_values::CONFIG_KEY,
            plugin_config_values::PLAIN_VALUE,
        ])
        .filter(col(plugin_config_values::IS_SECRET).eq(0_i64))
        .get::<PlainConfigRow>()
        .await?;

    let host_cap = host_wasm_max_memory_mb();
    let mut cards = Vec::new();

    for m in builtin_plugin_manifests() {
        let db_row = rows.iter().find(|r| r.plugin_id == m.id);
        let db_enabled = db_row.is_some_and(|r| r.enabled != 0);
        let secret_spec = m.primary_secret_field();
        let db_key_hint = db_row.and_then(|r| {
            secret_spec.and_then(|spec| {
                secret_rows
                    .iter()
                    .find(|s| s.installed_plugin_id == r.id && s.config_key == spec.key)
                    .and_then(|s| s.key_hint.clone())
            })
        });
        let env_key_hint = secret_spec
            .and_then(|spec| env_secret_value(&m.id, &spec.key))
            .map(|v| mask_hint(&v));
        let key_from_env = db_key_hint.is_none() && env_key_hint.is_some();
        let saved_key_hint = db_key_hint.or(env_key_hint);
        let env_override = env_plugin_enabled_override(&m.id);
        let enabled = env_override.unwrap_or(db_enabled);
        let req_mem = m.requested_memory_mb();
        let config_fields = build_config_field_views(&m, db_row.map(|r| r.id), &plain_rows);
        let has_settings = !config_fields.is_empty() || secret_spec.is_some();
        cards.push(PluginDashboardCard {
            plugin_id: m.id.clone(),
            name: m.name.clone(),
            version: m.version.clone(),
            tier_label: m.tier.label().to_owned(),
            target_labels: m.targets.iter().map(|t| t.label().to_owned()).collect(),
            description: m.description.clone(),
            enabled,
            requires_api_key: m.requires_api_key(),
            config_fields,
            has_settings,
            env_enabled_override: env_override.is_some(),
            secret_key_name: secret_spec.map(|s| s.key.clone()),
            secret_label: secret_spec.map(|s| s.label.clone()),
            secret_description: secret_spec.map(|s| s.description.clone()),
            saved_key_hint,
            key_from_env,
            secret_env_var: secret_spec.map(|s| plugin_config_env_var(&m.id, &s.key)),
            capabilities_summary: build_capabilities_summary(&m),
            max_memory_mb: req_mem,
            exceeds_host_memory_cap: req_mem > host_cap,
            is_removable: false,
            sha256_short: None,
        });
    }

    let store = BlobStore::from_env();
    for r in rows
        .iter()
        .filter(|r| r.source_type != "builtin" && r.pack_blob_id.is_some())
    {
        let Some(blob_id) = r.pack_blob_id else {
            continue;
        };
        let Ok(sha) = lookup_blob_sha256(blob_id).await else {
            continue;
        };
        let Ok(bytes) = store.get(&sha) else {
            continue;
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            continue;
        };
        if r.wasm_blob_id.is_some()
            && let Ok(m) = parse_manifest_toml(text)
        {
            let secret_spec = m.primary_secret_field();
            let db_key_hint = secret_spec.and_then(|spec| {
                secret_rows
                    .iter()
                    .find(|s| s.installed_plugin_id == r.id && s.config_key == spec.key)
                    .and_then(|s| s.key_hint.clone())
            });
            let env_key_hint = secret_spec
                .and_then(|spec| env_secret_value(&m.id, &spec.key))
                .map(|v| mask_hint(&v));
            let key_from_env = db_key_hint.is_none() && env_key_hint.is_some();
            let saved_key_hint = db_key_hint.or(env_key_hint);
            let req_mem = m.requested_memory_mb();
            let config_fields = build_config_field_views(&m, Some(r.id), &plain_rows);
            let has_settings = !config_fields.is_empty() || secret_spec.is_some();
            let env_override = env_plugin_enabled_override(&m.id);
            cards.push(PluginDashboardCard {
                plugin_id: m.id.clone(),
                name: m.name.clone(),
                version: m.version.clone(),
                tier_label: m.tier.label().to_owned(),
                target_labels: m.targets.iter().map(|t| t.label().to_owned()).collect(),
                description: m.description.clone(),
                enabled: env_override.unwrap_or(r.enabled != 0),
                requires_api_key: m.requires_api_key(),
                config_fields,
                has_settings,
                env_enabled_override: env_override.is_some(),
                secret_key_name: secret_spec.map(|s| s.key.clone()),
                secret_label: secret_spec.map(|s| s.label.clone()),
                secret_description: secret_spec.map(|s| s.description.clone()),
                saved_key_hint,
                key_from_env,
                secret_env_var: secret_spec.map(|s| plugin_config_env_var(&m.id, &s.key)),
                capabilities_summary: build_capabilities_summary(&m),
                max_memory_mb: req_mem,
                exceeds_host_memory_cap: req_mem > host_cap,
                is_removable: true,
                sha256_short: r.sha256.as_deref().map(|h| h.chars().take(12).collect()),
            });
        } else if let Ok(pack) = parse_data_pack_toml(text) {
            let m = &pack.manifest;
            let mut caps = build_capabilities_summary(m);
            if !pack.vehicle_specs.is_empty() {
                caps.push(format!("Vehicle specs: {}", pack.vehicle_specs.len()));
            }
            if !pack.oem_dtcs.is_empty() {
                caps.push(format!("OEM codes: {}", pack.oem_dtcs.len()));
            }
            if !pack.locations.is_empty() {
                caps.push(format!("Locations: {}", pack.locations.len()));
            }
            if !pack.pinouts.is_empty() {
                caps.push(format!("Pinouts: {}", pack.pinouts.len()));
            }
            if !pack.smoke_profiles.is_empty() {
                caps.push(format!("Smoke profiles: {}", pack.smoke_profiles.len()));
            }
            let req_mem = m.requested_memory_mb();
            let config_fields = build_config_field_views(m, Some(r.id), &plain_rows);
            let has_settings = !config_fields.is_empty();
            let env_override = env_plugin_enabled_override(&m.id);
            cards.push(PluginDashboardCard {
                plugin_id: m.id.clone(),
                name: m.name.clone(),
                version: m.version.clone(),
                tier_label: m.tier.label().to_owned(),
                target_labels: m.targets.iter().map(|t| t.label().to_owned()).collect(),
                description: m.description.clone(),
                enabled: env_override.unwrap_or(r.enabled != 0),
                requires_api_key: false,
                config_fields,
                has_settings,
                env_enabled_override: env_override.is_some(),
                secret_key_name: None,
                secret_label: None,
                secret_description: None,
                saved_key_hint: None,
                key_from_env: false,
                secret_env_var: None,
                capabilities_summary: caps,
                max_memory_mb: req_mem,
                exceeds_host_memory_cap: req_mem > host_cap,
                is_removable: true,
                sha256_short: r.sha256.as_deref().map(|h| h.chars().take(12).collect()),
            });
        }
    }

    // Show user-installed BYOP/BYOD plugins first right below the uploaders.
    cards.sort_by_key(|c| !c.is_removable);
    Ok(cards)
}

/// Loads all currently enabled Tier-1 TOML Data Packs from content-addressed blob storage.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying `installed_plugins` fails.
pub async fn load_enabled_data_packs() -> laravel::Result<Vec<DataPack>> {
    let rows = db::table(installed_plugins::TABLE)
        .select([
            installed_plugins::ID,
            installed_plugins::PLUGIN_ID,
            installed_plugins::SOURCE_TYPE,
            installed_plugins::SHA256,
            installed_plugins::PACK_BLOB_ID,
            installed_plugins::WASM_BLOB_ID,
            installed_plugins::ENABLED,
        ])
        .filter(col(installed_plugins::ENABLED).eq(1_i64))
        .order_by(col(installed_plugins::ID).asc())
        .get::<InstalledPluginRow>()
        .await?;

    let store = BlobStore::from_env();
    let mut packs = Vec::new();
    for r in rows {
        let enabled = env_plugin_enabled_override(&r.plugin_id).unwrap_or(r.enabled != 0);
        if !enabled {
            continue;
        }
        if let Some(blob_id) = r.pack_blob_id
            && let Ok(sha) = lookup_blob_sha256(blob_id).await
            && let Ok(bytes) = store.get(&sha)
            && let Ok(text) = std::str::from_utf8(&bytes)
            && let Ok(pack) = parse_data_pack_toml(text)
        {
            packs.push(pack);
        }
    }
    Ok(packs)
}

/// Returns 1-click vehicle build preset cards from all enabled Tier-1 Data Packs.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if loading enabled packs fails.
pub async fn load_enabled_data_pack_vehicle_specs() -> laravel::Result<Vec<DataPackVehicleSpecView>>
{
    let packs = load_enabled_data_packs().await?;
    let mut out = Vec::new();
    for pack in packs {
        for spec in pack.vehicle_specs {
            out.push(DataPackVehicleSpecView {
                key: format!("{}/{}", pack.manifest.id, spec.key),
                name: spec.name,
                summary: spec.summary,
                pack_name: pack.manifest.name.clone(),
            });
        }
    }
    Ok(out)
}

/// Resolves a `"{pack_id}/{spec_key}"` preset key into a [`VehicleBuildProfile`].
///
/// # Errors
///
/// Returns a [`laravel::Error`] if loading enabled packs fails.
pub async fn find_data_pack_vehicle_spec(
    full_key: &str,
) -> laravel::Result<Option<VehicleBuildProfile>> {
    let packs = load_enabled_data_packs().await?;
    for pack in packs {
        for spec in &pack.vehicle_specs {
            if format!("{}/{}", pack.manifest.id, spec.key) == full_key {
                return Ok(Some(
                    spec.to_build_profile(&pack.manifest.id, &pack.manifest.version),
                ));
            }
        }
    }
    Ok(None)
}

/// Searches OEM trouble codes across all enabled Tier-1 Data Packs.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if loading enabled packs fails.
pub async fn search_enabled_data_pack_dtcs(
    query: &str,
    limit: usize,
) -> laravel::Result<Vec<OemDtcPackEntry>> {
    let q = query.trim().to_ascii_lowercase();
    let packs = load_enabled_data_packs().await?;
    let mut out = Vec::new();
    for pack in packs {
        for dtc in pack.oem_dtcs {
            let matches = q.is_empty()
                || dtc.code.to_ascii_lowercase().contains(&q)
                || dtc.make.to_ascii_lowercase().contains(&q)
                || dtc.title_plain.to_ascii_lowercase().contains(&q)
                || dtc.title_technical.to_ascii_lowercase().contains(&q);
            if matches {
                out.push(dtc);
                if out.len() >= limit {
                    return Ok(out);
                }
            }
        }
    }
    Ok(out)
}

/// Validates and installs a Tier-1 TOML Data Pack via `POST /settings/plugins/install-pack`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if blob storage or database writes fail.
pub async fn plugin_install_pack(
    Valid(form): Valid<InstallPackInput>,
) -> laravel::Result<Response> {
    let Some(file) = form.pack_file else {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            "Choose a .toml Data Pack file to install.",
        )
            .into_response());
    };
    let bytes = file.bytes().await?;
    if bytes.is_empty() || bytes.len() > MAX_DATA_PACK_BYTES {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            "Data Pack file must be between 1 byte and 1 MiB.",
        )
            .into_response());
    }
    let actual_sha256 = data_pack_sha256(&bytes);
    if let Some(expected) = form
        .expected_sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && !expected.eq_ignore_ascii_case(&actual_sha256)
    {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("SHA-256 checksum mismatch: expected {expected}, computed {actual_sha256}."),
        )
            .into_response());
    }
    let Ok(raw_text) = std::str::from_utf8(&bytes) else {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            "Data Pack file must be valid UTF-8 TOML.",
        )
            .into_response());
    };
    let pack = match parse_data_pack_toml(raw_text) {
        Ok(p) => p,
        Err(msg) => {
            return Ok((StatusCode::UNPROCESSABLE_ENTITY, msg).into_response());
        }
    };
    if find_manifest(&pack.manifest.id).is_some() {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            "Data Pack ID collides with a built-in VEDA plugin ID.",
        )
            .into_response());
    }

    let store = BlobStore::from_env();
    let stored = store.put(&bytes)?;
    let blob_id =
        upsert_blob_record(&stored.sha256, stored.byte_size, &stored.relative_path).await?;

    let now = current_timestamp_string();
    let existing = db::table(installed_plugins::TABLE)
        .select([installed_plugins::ID, installed_plugins::TIER])
        .filter(col(installed_plugins::PLUGIN_ID).eq(pack.manifest.id.as_str()))
        .first::<ExistingPluginRow>()
        .await?;

    if let Some(ex) = existing {
        if ex.tier != pack.manifest.tier.as_str() {
            return Ok((
                StatusCode::UNPROCESSABLE_ENTITY,
                "A plugin with this ID is already installed under a different tier; uninstall it first.",
            )
                .into_response());
        }
        let vals = Values::new()
            .set(installed_plugins::NAME, pack.manifest.name)
            .set(installed_plugins::VERSION, pack.manifest.version)
            .set(installed_plugins::SHA256, actual_sha256)
            .set(installed_plugins::PACK_BLOB_ID, blob_id)
            .set(installed_plugins::UPDATED_AT, now);
        db::table(installed_plugins::TABLE)
            .filter(col(installed_plugins::ID).eq(ex.id))
            .update(vals)
            .await?;
    } else {
        let req_mem = i64::from(pack.manifest.requested_memory_mb());
        let vals = Values::new()
            .set(installed_plugins::PUBLIC_ID, public_id::new_plugin_id())
            .set(installed_plugins::PLUGIN_ID, pack.manifest.id)
            .set(installed_plugins::NAME, pack.manifest.name)
            .set(installed_plugins::VERSION, pack.manifest.version)
            .set(installed_plugins::TIER, pack.manifest.tier.as_str())
            .set(installed_plugins::SOURCE_TYPE, "local")
            .set(installed_plugins::SHA256, actual_sha256)
            .set(installed_plugins::PACK_BLOB_ID, blob_id)
            .set(installed_plugins::MAX_MEMORY_MB, req_mem)
            .set(installed_plugins::ENABLED, 1_i64)
            .set(installed_plugins::CONSENT_ACCEPTED_AT, now.clone())
            .set(installed_plugins::CREATED_AT, now.clone())
            .set(installed_plugins::UPDATED_AT, now);
        let _ = db::table(installed_plugins::TABLE)
            .insert_get_id(vals, installed_plugins::ID)
            .await?;
    }

    Ok(Redirect::to("/settings?saved=1#sec-plugins").into_response())
}

/// Uninstalls a user-installed BYOP Data Pack via `POST /settings/plugins/{plugin_id}/uninstall`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if deleting the plugin row fails.
fn is_htmx_headers(headers: &HeaderMap) -> bool {
    headers
        .get("hx-request")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("true"))
}

fn with_plugins_changed_trigger(mut resp: Response) -> Response {
    let _ = resp.headers_mut().insert(
        HeaderName::from_static("hx-trigger"),
        HeaderValue::from_static("veda:plugins-changed"),
    );
    resp
}

fn normalize_surface(raw: Option<&str>) -> &'static str {
    match raw.map(str::trim) {
        Some("drawer") => "drawer",
        Some("list") => "list",
        _ => "settings",
    }
}

async fn load_single_plugin_card(plugin_id: &str) -> laravel::Result<Option<PluginDashboardCard>> {
    let cards = load_plugin_dashboard_cards().await?;
    Ok(cards.into_iter().find(|c| c.plugin_id == plugin_id))
}

async fn render_plugin_config_response(
    plugin_id: &str,
    surface: &str,
    flash_message: Option<&str>,
    flash_error: Option<&str>,
    trigger_refresh: bool,
) -> laravel::Result<Response> {
    let Some(card) = load_single_plugin_card(plugin_id).await? else {
        return Ok((StatusCode::NOT_FOUND, "Plugin not found").into_response());
    };
    let resp = view(
        views::SETTINGS_PLUGIN_CONFIG,
        data! {
            p => card,
            surface => surface,
            flash_message => flash_message.unwrap_or_default(),
            flash_error => flash_error.unwrap_or_default()
        },
    )
    .into_response();
    Ok(if trigger_refresh {
        with_plugins_changed_trigger(resp)
    } else {
        resp
    })
}

/// Renders the compact filterable Plugins list fragment for `/settings#sec-plugins`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if loading plugin cards fails.
pub async fn plugin_list_fragment() -> laravel::Result<Response> {
    let plugin_cards = load_plugin_dashboard_cards().await?;
    let host_wasm_max_mem_mb = host_wasm_max_memory_mb();
    Ok(view(
        views::SETTINGS_PLUGINS_LIST,
        data! {
            plugin_cards => plugin_cards,
            host_wasm_max_mem_mb => host_wasm_max_mem_mb
        },
    )
    .into_response())
}

/// Renders the single-source-of-truth focused plugin configuration partial.
///
/// Shared between `/settings#sec-plugins` (`?surface=settings`) and the Right Tool Rail
/// drawer gear button (`?surface=drawer`).
///
/// # Errors
///
/// Returns a [`laravel::Error`] if loading plugin metadata fails.
pub async fn plugin_config_panel(
    RoutePath(plugin_id): RoutePath<String>,
    Query(query): Query<PluginPanelSurfaceQuery>,
) -> laravel::Result<Response> {
    let surface = normalize_surface(query.surface.as_deref());
    render_plugin_config_response(&plugin_id, surface, None, None, false).await
}

/// Uninstalls a user-installed plugin via `POST /settings/plugins/{plugin_id}/uninstall`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if deleting from `installed_plugins` fails.
pub async fn plugin_uninstall(
    RoutePath(plugin_id): RoutePath<String>,
    headers: HeaderMap,
) -> laravel::Result<Response> {
    if find_manifest(&plugin_id).is_some() {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            "Built-in plugins cannot be uninstalled; disable them instead.",
        )
            .into_response());
    }
    let _ = db::table(installed_plugins::TABLE)
        .filter(col(installed_plugins::PLUGIN_ID).eq(plugin_id.as_str()))
        .delete()
        .await?;
    if is_htmx_headers(&headers) {
        let resp = plugin_list_fragment().await?;
        return Ok(with_plugins_changed_trigger(resp));
    }
    Ok(Redirect::to("/settings?saved=1#sec-plugins").into_response())
}

/// Validates and installs a Tier-2 `.wasm` plugin via `POST /settings/plugins/install-wasm`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if blob storage or database writes fail.
#[expect(
    clippy::too_many_lines,
    reason = "multipart validation, SHA-256 check, blob deduplication, and 3NF upsert in one handler"
)]
pub async fn plugin_install_wasm(
    Valid(form): Valid<InstallWasmInput>,
) -> laravel::Result<Response> {
    let Some(wasm_file) = form.wasm_file else {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            "Choose a .wasm plugin binary to install.",
        )
            .into_response());
    };
    let wasm_bytes = wasm_file.bytes().await?;
    if let Err(msg) = validate_wasm_binary(&wasm_bytes) {
        return Ok((StatusCode::UNPROCESSABLE_ENTITY, msg).into_response());
    }

    let manifest_bytes: Vec<u8> = if let Some(mf) = form.manifest_file {
        let bytes = mf.bytes().await?;
        if bytes.len() > MAX_MANIFEST_BYTES {
            return Ok((
                StatusCode::UNPROCESSABLE_ENTITY,
                "Manifest file exceeds maximum size of 64 KiB.",
            )
                .into_response());
        }
        bytes
    } else {
        match extract_manifest_from_wasm(&wasm_bytes) {
            Ok(Some(embedded)) => embedded.into_bytes(),
            Ok(None) => {
                return Ok((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "This .wasm file does not contain an embedded veda_manifest custom section. Pack it with `veda plugin pack` first.",
                )
                    .into_response());
            }
            Err(msg) => return Ok((StatusCode::UNPROCESSABLE_ENTITY, msg).into_response()),
        }
    };
    let Ok(manifest_text) = std::str::from_utf8(&manifest_bytes) else {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            "Plugin manifest must be valid UTF-8 TOML.",
        )
            .into_response());
    };
    let manifest = match parse_manifest_toml(manifest_text) {
        Ok(m) => m,
        Err(msg) => return Ok((StatusCode::UNPROCESSABLE_ENTITY, msg).into_response()),
    };
    if manifest.tier != PluginTier::Wasm {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            "WASM plugin manifests must declare tier = \"wasm\".",
        )
            .into_response());
    }
    if find_manifest(&manifest.id).is_some() {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            "Plugin ID collides with a built-in VEDA plugin ID.",
        )
            .into_response());
    }
    let wasm_sha256 = data_pack_sha256(&wasm_bytes);
    if let Some(expected) = form
        .expected_sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && !expected.eq_ignore_ascii_case(&wasm_sha256)
    {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("SHA-256 checksum mismatch: expected {expected}, computed {wasm_sha256}."),
        )
            .into_response());
    }

    let store = BlobStore::from_env();
    let stored_manifest = store.put(&manifest_bytes)?;
    let manifest_blob_id = upsert_blob_record(
        &stored_manifest.sha256,
        stored_manifest.byte_size,
        &stored_manifest.relative_path,
    )
    .await?;
    let stored_wasm = store.put(&wasm_bytes)?;
    let wasm_blob_id = upsert_blob_record(
        &stored_wasm.sha256,
        stored_wasm.byte_size,
        &stored_wasm.relative_path,
    )
    .await?;

    let now = current_timestamp_string();
    let req_mem = i64::from(manifest.requested_memory_mb());
    let enabled_initial = i64::from(!manifest.requires_api_key());
    let existing = db::table(installed_plugins::TABLE)
        .select([installed_plugins::ID, installed_plugins::TIER])
        .filter(col(installed_plugins::PLUGIN_ID).eq(manifest.id.as_str()))
        .first::<ExistingPluginRow>()
        .await?;

    if let Some(ex) = existing {
        if ex.tier != manifest.tier.as_str() {
            return Ok((
                StatusCode::UNPROCESSABLE_ENTITY,
                "A plugin with this ID is already installed under a different tier; uninstall it first.",
            )
                .into_response());
        }
        let vals = Values::new()
            .set(installed_plugins::NAME, manifest.name)
            .set(installed_plugins::VERSION, manifest.version)
            .set(installed_plugins::SHA256, wasm_sha256)
            .set(installed_plugins::PACK_BLOB_ID, manifest_blob_id)
            .set(installed_plugins::WASM_BLOB_ID, wasm_blob_id)
            .set(installed_plugins::MAX_MEMORY_MB, req_mem)
            .set(installed_plugins::UPDATED_AT, now);
        db::table(installed_plugins::TABLE)
            .filter(col(installed_plugins::ID).eq(ex.id))
            .update(vals)
            .await?;
    } else {
        let vals = Values::new()
            .set(installed_plugins::PUBLIC_ID, public_id::new_plugin_id())
            .set(installed_plugins::PLUGIN_ID, manifest.id)
            .set(installed_plugins::NAME, manifest.name)
            .set(installed_plugins::VERSION, manifest.version)
            .set(installed_plugins::TIER, manifest.tier.as_str())
            .set(installed_plugins::SOURCE_TYPE, "local")
            .set(installed_plugins::SHA256, wasm_sha256)
            .set(installed_plugins::PACK_BLOB_ID, manifest_blob_id)
            .set(installed_plugins::WASM_BLOB_ID, wasm_blob_id)
            .set(installed_plugins::MAX_MEMORY_MB, req_mem)
            .set(installed_plugins::ENABLED, enabled_initial)
            .set(installed_plugins::CONSENT_ACCEPTED_AT, now.clone())
            .set(installed_plugins::CREATED_AT, now.clone())
            .set(installed_plugins::UPDATED_AT, now);
        let _ = db::table(installed_plugins::TABLE)
            .insert_get_id(vals, installed_plugins::ID)
            .await?;
    }

    Ok(Redirect::to("/settings?saved=1#sec-plugins").into_response())
}

/// Invokes enabled Tier-2 WASM plugins on the `vin_enrich` hook.
///
/// Runs plugins declaring `reads_masked_vin = true` and emits OpenTelemetry
/// memory and fuel spans to Aspire.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying `installed_plugins` fails.
#[expect(
    clippy::too_many_lines,
    reason = "loads, integrity-verifies, executes offloaded WASM vin_enrich hooks, and records OTel telemetry"
)]
pub async fn invoke_enabled_wasm_vin_enrichers(
    decoded: &DecodedVin,
    allow_mem_override: bool,
) -> laravel::Result<Option<VinEnrichment>> {
    let rows = db::table(installed_plugins::TABLE)
        .select([
            installed_plugins::ID,
            installed_plugins::PLUGIN_ID,
            installed_plugins::SOURCE_TYPE,
            installed_plugins::SHA256,
            installed_plugins::PACK_BLOB_ID,
            installed_plugins::WASM_BLOB_ID,
            installed_plugins::ENABLED,
        ])
        .filter(col(installed_plugins::ENABLED).eq(1_i64))
        .order_by(col(installed_plugins::ID).asc())
        .get::<InstalledPluginRow>()
        .await?;

    let host_cap = host_wasm_max_memory_mb();
    let store = BlobStore::from_env();
    let payload = serde_json::json!({
        "masked_vin_17": masked_17_vin(decoded),
        "wmi": decoded.wmi,
        "make": decoded.make,
        "model_year": decoded.model_year,
    });

    for r in rows {
        let enabled = env_plugin_enabled_override(&r.plugin_id).unwrap_or(r.enabled != 0);
        if !enabled {
            continue;
        }
        let (Some(manifest_blob_id), Some(wasm_blob_id)) = (r.pack_blob_id, r.wasm_blob_id) else {
            continue;
        };
        let Ok(m_sha) = lookup_blob_sha256(manifest_blob_id).await else {
            continue;
        };
        let Ok(m_bytes) = store.get(&m_sha) else {
            continue;
        };
        let Ok(m_text) = std::str::from_utf8(&m_bytes) else {
            continue;
        };
        let Ok(manifest) = parse_manifest_toml(m_text) else {
            continue;
        };
        if !manifest.capabilities.reads_masked_vin {
            continue;
        }
        let Ok(w_sha) = lookup_blob_sha256(wasm_blob_id).await else {
            continue;
        };
        let Ok(wasm_bytes) = store.get(&w_sha) else {
            continue;
        };
        if let Some(expected_sha) = r.sha256.as_deref()
            && !data_pack_sha256(&wasm_bytes).eq_ignore_ascii_case(expected_sha)
        {
            continue;
        }

        let req_mb = manifest.requested_memory_mb();
        let eff_mb = if allow_mem_override {
            req_mb
        } else {
            req_mb.min(host_cap)
        };
        let limits = WasmLimits::from_mb(eff_mb, DEFAULT_WASM_FUEL_BUDGET);

        let span = tracing::info_span!(
            "veda.plugin.wasm.invoke",
            plugin.id = %manifest.id,
            plugin.hook = "vin_enrich",
            plugin.wasm.peak_memory_bytes = tracing::field::Empty,
            plugin.wasm.limit_memory_bytes = limits.max_memory_bytes,
            plugin.wasm.fuel_consumed = tracing::field::Empty,
            plugin.wasm.duration_ms = tracing::field::Empty,
            plugin.wasm.status = tracing::field::Empty,
        );
        let Ok(report) =
            run_wasm_offloaded(wasm_bytes, "vin_enrich".to_owned(), payload.clone(), limits).await
        else {
            continue;
        };
        span.record("plugin.wasm.peak_memory_bytes", report.peak_memory_bytes);
        span.record("plugin.wasm.fuel_consumed", report.fuel_consumed);
        span.record("plugin.wasm.duration_ms", report.duration_ms);
        span.record("plugin.wasm.status", report.status.as_str());

        if report.status == WasmStatus::Ok
            && let Some(out) = report.output
            && let Some(obj) = out.as_object()
        {
            let get_str = |k: &str| {
                obj.get(k)
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
            };
            let model = get_str("model");
            let trim = get_str("trim");
            let aspiration = get_str("aspiration");
            let fuel_type = get_str("fuel_type");
            if model.is_some() || trim.is_some() || aspiration.is_some() || fuel_type.is_some() {
                return Ok(Some(VinEnrichment {
                    model,
                    trim,
                    aspiration,
                    fuel_type,
                    source: VinDecodeSource::OfflineWmi,
                }));
            }
        }
    }
    Ok(None)
}

/// Returns `true` if `plugin_id` is enabled via `.env` override or `installed_plugins`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying `installed_plugins` fails.
pub async fn is_plugin_enabled(plugin_id: &str) -> laravel::Result<bool> {
    if let Some(override_val) = env_plugin_enabled_override(plugin_id) {
        return Ok(override_val);
    }
    let row = db::table(installed_plugins::TABLE)
        .select([
            installed_plugins::ID,
            installed_plugins::PLUGIN_ID,
            installed_plugins::SOURCE_TYPE,
            installed_plugins::SHA256,
            installed_plugins::PACK_BLOB_ID,
            installed_plugins::WASM_BLOB_ID,
            installed_plugins::ENABLED,
        ])
        .filter(col(installed_plugins::PLUGIN_ID).eq(plugin_id))
        .first::<InstalledPluginRow>()
        .await?;
    Ok(row.is_some_and(|r| r.enabled != 0))
}

/// Loads and decrypts a stored plugin secret at runtime; never exposed to templates.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying the database fails.
pub async fn load_decrypted_plugin_secret(
    plugin_id: &str,
    config_key: &str,
) -> laravel::Result<Option<String>> {
    let Some(plugin_row) = db::table(installed_plugins::TABLE)
        .select([installed_plugins::ID])
        .filter(col(installed_plugins::PLUGIN_ID).eq(plugin_id))
        .first::<IdOnlyRow>()
        .await?
    else {
        return Ok(env_secret_value(plugin_id, config_key));
    };
    let Some(sec) = db::table(plugin_config_values::TABLE)
        .select([
            plugin_config_values::CIPHERTEXT_HEX,
            plugin_config_values::NONCE_HEX,
        ])
        .filter(col(plugin_config_values::INSTALLED_PLUGIN_ID).eq(plugin_row.id))
        .filter(col(plugin_config_values::CONFIG_KEY).eq(config_key))
        .filter(col(plugin_config_values::IS_SECRET).eq(1_i64))
        .first::<SecretCipherRow>()
        .await?
    else {
        return Ok(env_secret_value(plugin_id, config_key));
    };
    let (Some(ct), Some(nonce)) = (sec.ciphertext_hex, sec.nonce_hex) else {
        return Ok(env_secret_value(plugin_id, config_key));
    };
    Ok(decrypt_secret(plugin_id, config_key, &ct, &nonce)
        .ok()
        .or_else(|| env_secret_value(plugin_id, config_key)))
}

/// Toggles a plugin's enabled state via `POST /settings/plugins/{plugin_id}/toggle`.
///
/// Refuses to enable a plugin that requires an API key until an encrypted key is stored.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if database reads or writes fail.
pub async fn plugin_toggle(
    RoutePath(plugin_id): RoutePath<String>,
    headers: HeaderMap,
    Query(query): Query<PluginPanelSurfaceQuery>,
) -> laravel::Result<Response> {
    ensure_builtin_plugins_seeded().await?;
    let htmx = is_htmx_headers(&headers);
    let surface = normalize_surface(query.surface.as_deref());
    let Some(row) = db::table(installed_plugins::TABLE)
        .select([
            installed_plugins::ID,
            installed_plugins::PLUGIN_ID,
            installed_plugins::SOURCE_TYPE,
            installed_plugins::SHA256,
            installed_plugins::PACK_BLOB_ID,
            installed_plugins::WASM_BLOB_ID,
            installed_plugins::ENABLED,
        ])
        .filter(col(installed_plugins::PLUGIN_ID).eq(plugin_id.as_str()))
        .first::<InstalledPluginRow>()
        .await?
    else {
        return Ok((StatusCode::NOT_FOUND, "Plugin not found").into_response());
    };
    let store = BlobStore::from_env();
    let manifest = load_installed_plugin_manifest(&row, &store).await;

    let want_enable = row.enabled == 0;
    if want_enable
        && let Some(ref m) = manifest
        && m.requires_api_key()
        && let Some(sec) = m.primary_secret_field()
    {
        let has_db_key = db::table(plugin_config_values::TABLE)
            .select([plugin_config_values::ID])
            .filter(col(plugin_config_values::INSTALLED_PLUGIN_ID).eq(row.id))
            .filter(col(plugin_config_values::CONFIG_KEY).eq(sec.key.as_str()))
            .filter(col(plugin_config_values::IS_SECRET).eq(1_i64))
            .first::<IdOnlyRow>()
            .await?
            .is_some();
        let has_env_key = env_secret_value(&plugin_id, &sec.key).is_some();
        if !has_db_key && !has_env_key {
            if htmx && surface != "list" {
                return render_plugin_config_response(
                    &plugin_id,
                    surface,
                    None,
                    Some("Save an API key before enabling this plugin."),
                    false,
                )
                .await;
            }
            return Ok((
                StatusCode::UNPROCESSABLE_ENTITY,
                "Save an API key before enabling this plugin.",
            )
                .into_response());
        }
    }

    let now = current_timestamp_string();
    let new_enabled: i64 = i64::from(want_enable);
    let mut vals = Values::new()
        .set(installed_plugins::ENABLED, new_enabled)
        .set(installed_plugins::UPDATED_AT, now.clone());
    if want_enable {
        vals = vals.set(installed_plugins::CONSENT_ACCEPTED_AT, now);
    }
    db::table(installed_plugins::TABLE)
        .filter(col(installed_plugins::ID).eq(row.id))
        .update(vals)
        .await?;

    if htmx {
        if surface == "list" {
            let Some(card) = load_single_plugin_card(&plugin_id).await? else {
                return Ok((StatusCode::NOT_FOUND, "Plugin not found").into_response());
            };
            let resp = view(views::SETTINGS_PLUGIN_ROW, data! { p => card }).into_response();
            return Ok(with_plugins_changed_trigger(resp));
        }
        let msg = if want_enable {
            "Plugin enabled."
        } else {
            "Plugin disabled."
        };
        return render_plugin_config_response(&plugin_id, surface, Some(msg), None, true).await;
    }

    Ok(Redirect::to("/settings?saved=1#sec-plugins").into_response())
}

async fn load_plugin_row_and_manifest(
    plugin_id: &str,
) -> laravel::Result<Result<(InstalledPluginRow, PluginManifest), (StatusCode, &'static str)>> {
    let Some(plugin_row) = db::table(installed_plugins::TABLE)
        .select([
            installed_plugins::ID,
            installed_plugins::PLUGIN_ID,
            installed_plugins::SOURCE_TYPE,
            installed_plugins::SHA256,
            installed_plugins::PACK_BLOB_ID,
            installed_plugins::WASM_BLOB_ID,
            installed_plugins::ENABLED,
        ])
        .filter(col(installed_plugins::PLUGIN_ID).eq(plugin_id))
        .first::<InstalledPluginRow>()
        .await?
    else {
        return Ok(Err((StatusCode::NOT_FOUND, "Plugin not found")));
    };
    let store = BlobStore::from_env();
    let Some(manifest) = load_installed_plugin_manifest(&plugin_row, &store).await else {
        return Ok(Err((StatusCode::NOT_FOUND, "Plugin manifest not found")));
    };
    Ok(Ok((plugin_row, manifest)))
}

/// Encrypts and saves or rotates a plugin API key via `POST /settings/plugins/{plugin_id}/secret`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if parsing or database writes fail.
pub async fn plugin_save_secret(
    RoutePath(plugin_id): RoutePath<String>,
    request: Request,
) -> laravel::Result<Response> {
    ensure_builtin_plugins_seeded().await?;
    let htmx = request
        .header("hx-request")
        .is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let (plugin_row, manifest) = match load_plugin_row_and_manifest(&plugin_id).await? {
        Ok(pair) => pair,
        Err((status, msg)) => return Ok((status, msg).into_response()),
    };

    let form = request.parse::<SaveSecretInput>()?;
    let surface = normalize_surface(form.surface.as_deref());
    let config_key = form
        .config_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| manifest.primary_secret_field().map(|f| f.key.clone()))
        .unwrap_or_else(|| "api_key".to_owned());
    if !manifest
        .config_fields
        .iter()
        .any(|f| f.key == config_key && f.kind == veda_core::plugin::ConfigFieldKind::Secret)
    {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            "Config key is not a declared secret field on this plugin.",
        )
            .into_response());
    }

    let Some(raw_secret) = form.secret_value else {
        return Ok((StatusCode::UNPROCESSABLE_ENTITY, "API key is required.").into_response());
    };
    let encrypted = match encrypt_secret(&plugin_id, &config_key, &raw_secret) {
        Ok(enc) => enc,
        Err(err) => {
            return Ok((StatusCode::UNPROCESSABLE_ENTITY, err.to_string()).into_response());
        }
    };

    let now = current_timestamp_string();
    let plugin_pk = plugin_row.id;
    db::transaction(async move |_tx| {
        let existing = db::table(plugin_config_values::TABLE)
            .select([plugin_config_values::ID])
            .filter(col(plugin_config_values::INSTALLED_PLUGIN_ID).eq(plugin_pk))
            .filter(col(plugin_config_values::CONFIG_KEY).eq(config_key.as_str()))
            .first::<IdOnlyRow>()
            .await?;

        if let Some(ex) = existing {
            let vals = Values::new()
                .set(plugin_config_values::IS_SECRET, 1_i64)
                .set(plugin_config_values::PLAIN_VALUE, Option::<String>::None)
                .set(
                    plugin_config_values::CIPHERTEXT_HEX,
                    encrypted.ciphertext_hex,
                )
                .set(plugin_config_values::NONCE_HEX, encrypted.nonce_hex)
                .set(plugin_config_values::KEY_HINT, encrypted.key_hint)
                .set(plugin_config_values::UPDATED_AT, now);
            db::table(plugin_config_values::TABLE)
                .filter(col(plugin_config_values::ID).eq(ex.id))
                .update(vals)
                .await?;
        } else {
            let vals = Values::new()
                .set(plugin_config_values::INSTALLED_PLUGIN_ID, plugin_pk)
                .set(plugin_config_values::CONFIG_KEY, config_key)
                .set(plugin_config_values::IS_SECRET, 1_i64)
                .set(plugin_config_values::PLAIN_VALUE, Option::<String>::None)
                .set(
                    plugin_config_values::CIPHERTEXT_HEX,
                    encrypted.ciphertext_hex,
                )
                .set(plugin_config_values::NONCE_HEX, encrypted.nonce_hex)
                .set(plugin_config_values::KEY_HINT, encrypted.key_hint)
                .set(plugin_config_values::CREATED_AT, now.clone())
                .set(plugin_config_values::UPDATED_AT, now);
            let _ = db::table(plugin_config_values::TABLE)
                .insert_get_id(vals, plugin_config_values::ID)
                .await?;
        }
        Ok(())
    })
    .await?;

    if htmx {
        return render_plugin_config_response(
            &plugin_id,
            surface,
            Some("API key saved."),
            None,
            true,
        )
        .await;
    }

    Ok(Redirect::to("/settings?saved=1#sec-plugins").into_response())
}

fn build_config_field_views(
    manifest: &PluginManifest,
    installed_plugin_id: Option<i64>,
    plain_rows: &[PlainConfigRow],
) -> Vec<PluginConfigFieldView> {
    manifest
        .config_fields
        .iter()
        .filter(|f| f.kind != veda_core::plugin::ConfigFieldKind::Secret)
        .map(|f| {
            let db_val = installed_plugin_id.and_then(|pid| {
                plain_rows
                    .iter()
                    .find(|row| row.installed_plugin_id == pid && row.config_key == f.key)
                    .and_then(|row| row.plain_value.clone())
                    .map(|v| v.trim().to_owned())
                    .filter(|v| !v.is_empty())
            });
            let env_val = env_secret_value(&manifest.id, &f.key);
            let from_env = db_val.is_none() && env_val.is_some();
            let value = db_val
                .or(env_val)
                .or_else(|| f.default_value.clone())
                .unwrap_or_default();
            let placeholder = f
                .default_value
                .clone()
                .unwrap_or_else(|| format!("Enter {}", f.label));
            PluginConfigFieldView {
                key: f.key.clone(),
                label: f.label.clone(),
                description: f.description.clone(),
                value,
                placeholder,
                env_var: plugin_config_env_var(&manifest.id, &f.key),
                from_env,
            }
        })
        .collect()
}

/// Loads a non-secret configuration value for a plugin from SQLite, falling back to `.env`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying the database fails.
pub async fn load_plugin_plain_config(
    plugin_id: &str,
    config_key: &str,
) -> laravel::Result<Option<String>> {
    let Some(plugin_row) = db::table(installed_plugins::TABLE)
        .select([installed_plugins::ID])
        .filter(col(installed_plugins::PLUGIN_ID).eq(plugin_id))
        .first::<IdOnlyRow>()
        .await?
    else {
        return Ok(env_secret_value(plugin_id, config_key));
    };
    let Some(row) = db::table(plugin_config_values::TABLE)
        .select([
            plugin_config_values::INSTALLED_PLUGIN_ID,
            plugin_config_values::CONFIG_KEY,
            plugin_config_values::PLAIN_VALUE,
        ])
        .filter(col(plugin_config_values::INSTALLED_PLUGIN_ID).eq(plugin_row.id))
        .filter(col(plugin_config_values::CONFIG_KEY).eq(config_key))
        .filter(col(plugin_config_values::IS_SECRET).eq(0_i64))
        .first::<PlainConfigRow>()
        .await?
    else {
        return Ok(env_secret_value(plugin_id, config_key));
    };
    let db_val = row
        .plain_value
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty());
    Ok(db_val.or_else(|| env_secret_value(plugin_id, config_key)))
}

/// Saves non-secret configuration fields for any plugin via `POST /settings/plugins/{plugin_id}/config`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if database reads or writes fail.
pub async fn plugin_save_config(
    RoutePath(plugin_id): RoutePath<String>,
    headers: HeaderMap,
    Form(form): Form<BTreeMap<String, String>>,
) -> laravel::Result<Response> {
    ensure_builtin_plugins_seeded().await?;
    let htmx = is_htmx_headers(&headers);
    let surface = normalize_surface(form.get("surface").map(String::as_str));
    let (plugin_row, manifest) = match load_plugin_row_and_manifest(&plugin_id).await? {
        Ok(pair) => pair,
        Err((status, msg)) => return Ok((status, msg).into_response()),
    };

    let allowed_keys: Vec<String> = manifest
        .config_fields
        .iter()
        .filter(|f| f.kind != veda_core::plugin::ConfigFieldKind::Secret)
        .map(|f| f.key.clone())
        .collect();
    if allowed_keys.is_empty() {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            "Plugin declares no editable non-secret settings.",
        )
            .into_response());
    }

    let now = current_timestamp_string();
    let plugin_pk = plugin_row.id;
    db::transaction(async move |_tx| {
        for key in allowed_keys {
            let Some(raw_val) = form.get(&key) else {
                continue;
            };
            let trimmed = raw_val.trim();
            let existing = db::table(plugin_config_values::TABLE)
                .select([plugin_config_values::ID])
                .filter(col(plugin_config_values::INSTALLED_PLUGIN_ID).eq(plugin_pk))
                .filter(col(plugin_config_values::CONFIG_KEY).eq(key.as_str()))
                .filter(col(plugin_config_values::IS_SECRET).eq(0_i64))
                .first::<IdOnlyRow>()
                .await?;

            if trimmed.is_empty() {
                if let Some(ex) = existing {
                    let _ = db::table(plugin_config_values::TABLE)
                        .filter(col(plugin_config_values::ID).eq(ex.id))
                        .delete()
                        .await?;
                }
                continue;
            }

            if let Some(ex) = existing {
                let vals = Values::new()
                    .set(plugin_config_values::IS_SECRET, 0_i64)
                    .set(plugin_config_values::PLAIN_VALUE, trimmed.to_owned())
                    .set(plugin_config_values::CIPHERTEXT_HEX, Option::<String>::None)
                    .set(plugin_config_values::NONCE_HEX, Option::<String>::None)
                    .set(plugin_config_values::KEY_HINT, Option::<String>::None)
                    .set(plugin_config_values::UPDATED_AT, now.clone());
                db::table(plugin_config_values::TABLE)
                    .filter(col(plugin_config_values::ID).eq(ex.id))
                    .update(vals)
                    .await?;
            } else {
                let vals = Values::new()
                    .set(plugin_config_values::INSTALLED_PLUGIN_ID, plugin_pk)
                    .set(plugin_config_values::CONFIG_KEY, key)
                    .set(plugin_config_values::IS_SECRET, 0_i64)
                    .set(plugin_config_values::PLAIN_VALUE, trimmed.to_owned())
                    .set(plugin_config_values::CIPHERTEXT_HEX, Option::<String>::None)
                    .set(plugin_config_values::NONCE_HEX, Option::<String>::None)
                    .set(plugin_config_values::KEY_HINT, Option::<String>::None)
                    .set(plugin_config_values::CREATED_AT, now.clone())
                    .set(plugin_config_values::UPDATED_AT, now.clone());
                let _ = db::table(plugin_config_values::TABLE)
                    .insert_get_id(vals, plugin_config_values::ID)
                    .await?;
            }
        }
        Ok(())
    })
    .await?;

    if htmx {
        return render_plugin_config_response(
            &plugin_id,
            surface,
            Some("Settings saved."),
            None,
            false,
        )
        .await;
    }

    Ok(Redirect::to("/settings?saved=1#sec-plugins").into_response())
}

/// Clears a stored encrypted API key via `POST /settings/plugins/{plugin_id}/secret/clear`.
///
/// Disables the plugin automatically if the cleared key was required.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if database writes fail.
pub async fn plugin_clear_secret(
    RoutePath(plugin_id): RoutePath<String>,
    request: Request,
) -> laravel::Result<Response> {
    ensure_builtin_plugins_seeded().await?;
    let htmx = request
        .header("hx-request")
        .is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let Some(plugin_row) = db::table(installed_plugins::TABLE)
        .select([
            installed_plugins::ID,
            installed_plugins::PLUGIN_ID,
            installed_plugins::SOURCE_TYPE,
            installed_plugins::SHA256,
            installed_plugins::PACK_BLOB_ID,
            installed_plugins::WASM_BLOB_ID,
            installed_plugins::ENABLED,
        ])
        .filter(col(installed_plugins::PLUGIN_ID).eq(plugin_id.as_str()))
        .first::<InstalledPluginRow>()
        .await?
    else {
        return Ok((StatusCode::NOT_FOUND, "Plugin not found").into_response());
    };
    let store = BlobStore::from_env();
    let Some(manifest) = load_installed_plugin_manifest(&plugin_row, &store).await else {
        return Ok((StatusCode::NOT_FOUND, "Plugin manifest not found").into_response());
    };

    let form = request.parse::<ClearSecretInput>()?;
    let surface = normalize_surface(form.surface.as_deref());
    let config_key = form
        .config_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| manifest.primary_secret_field().map(|f| f.key.clone()))
        .unwrap_or_else(|| "api_key".to_owned());

    let now = current_timestamp_string();
    let plugin_pk = plugin_row.id;
    let disable_on_clear = manifest.requires_api_key();

    db::transaction(async move |_tx| {
        db::table(plugin_config_values::TABLE)
            .filter(col(plugin_config_values::INSTALLED_PLUGIN_ID).eq(plugin_pk))
            .filter(col(plugin_config_values::CONFIG_KEY).eq(config_key.as_str()))
            .delete()
            .await?;

        if disable_on_clear {
            let vals = Values::new()
                .set(installed_plugins::ENABLED, 0_i64)
                .set(installed_plugins::UPDATED_AT, now);
            db::table(installed_plugins::TABLE)
                .filter(col(installed_plugins::ID).eq(plugin_pk))
                .update(vals)
                .await?;
        }
        Ok(())
    })
    .await?;

    if htmx {
        return render_plugin_config_response(
            &plugin_id,
            surface,
            Some("API key cleared."),
            None,
            true,
        )
        .await;
    }

    Ok(Redirect::to("/settings?saved=1#sec-plugins").into_response())
}
