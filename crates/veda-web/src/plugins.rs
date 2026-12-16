#![forbid(unsafe_code)]

//! Plugin registry persistence, encrypted-at-rest API key management, and
//! `/settings` Plugins Dashboard hypermedia handlers.

use laravel::axum::extract::Path as RoutePath;
use laravel::db::{self, FromRow, Values, col};
use laravel::http::{IntoResponse, Redirect, Request, Response, StatusCode};
use serde::Serialize;
use veda_core::plugin::{DEFAULT_WASM_MAX_MEM_MB, PluginManifest, builtin_plugin_manifests};

use crate::handlers::current_timestamp_string;
use crate::public_id;
use crate::schema::{installed_plugins, plugin_config_values};
use crate::secrets::{decrypt_secret, encrypt_secret};

/// Environment variable allowing self-hosters to raise the per-plugin WASM memory ceiling.
pub const ENV_WASM_MAX_MEM_MB: &str = "VEDA_WASM_MAX_MEM_MB";

#[derive(Debug, Clone, FromRow)]
struct InstalledPluginRow {
    id: i64,
    plugin_id: String,
    enabled: i64,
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
}

#[laravel::input]
#[derive(Debug)]
struct ClearSecretInput {
    config_key: Option<String>,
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
    /// Tier badge label (`Built-in`, `Data Pack`, `WASM`).
    pub tier_label: String,
    /// Supported target surface badges (`Web`, `CLI`, `TUI`, `MCP`).
    pub target_labels: Vec<String>,
    /// Concise Plain English description.
    pub description: String,
    /// Whether this plugin is currently enabled.
    pub enabled: bool,
    /// Whether this plugin requires an API key before enabling.
    pub requires_api_key: bool,
    /// Config key of the primary secret field (e.g. `"api_key"`).
    pub secret_key_name: Option<String>,
    /// Human-readable label for the secret field.
    pub secret_label: Option<String>,
    /// Helper text for the secret field.
    pub secret_description: Option<String>,
    /// Masked hint (`••••4f9a`) when a secret is stored encrypted at rest or via `.env`.
    pub saved_key_hint: Option<String>,
    /// Whether the active secret is supplied by an environment variable (`.env`).
    pub key_from_env: bool,
    /// Canonical `.env` variable name for the secret field (e.g. `VEDA_PLUGIN_AUTO_DEV_VIN_API_KEY`).
    pub secret_env_var: Option<String>,
    /// Compact capability summary items (e.g. `"Reads: Masked VIN"`).
    pub capabilities_summary: Vec<String>,
    /// Requested memory cap in MiB.
    pub max_memory_mb: u16,
    /// Whether the requested memory cap exceeds the host's configured ceiling.
    pub exceeds_host_memory_cap: bool,
}

/// Computes the canonical environment variable name for a plugin config key,
/// e.g. `("auto-dev-vin", "api_key")` -> `"VEDA_PLUGIN_AUTO_DEV_VIN_API_KEY"`.
#[must_use]
pub fn plugin_config_env_var(plugin_id: &str, config_key: &str) -> String {
    let pid = plugin_id.replace('-', "_").to_ascii_uppercase();
    let key = config_key.replace('-', "_").to_ascii_uppercase();
    format!("VEDA_PLUGIN_{pid}_{key}")
}

/// Computes the canonical environment variable name to auto-enable a plugin
/// without clicking in the UI, e.g. `"auto-dev-vin"` -> `"VEDA_PLUGIN_AUTO_DEV_VIN_ENABLED"`.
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

/// Reads the host WASM per-plugin memory ceiling (MiB), defaulting to 8 MiB.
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
                .set(installed_plugins::ENABLED, 0_i64)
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
    items.push(format!("Memory cap: {} MiB", m.requested_memory_mb()));
    items
}

/// Loads all plugin dashboard cards for rendering inside `/settings`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying plugin tables fails.
pub async fn load_plugin_dashboard_cards() -> laravel::Result<Vec<PluginDashboardCard>> {
    ensure_builtin_plugins_seeded().await?;

    let rows = db::table(installed_plugins::TABLE)
        .select([
            installed_plugins::ID,
            installed_plugins::PLUGIN_ID,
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
        let enabled = env_plugin_enabled_override(&m.id).unwrap_or(db_enabled);
        let req_mem = m.requested_memory_mb();
        cards.push(PluginDashboardCard {
            plugin_id: m.id.clone(),
            name: m.name.clone(),
            version: m.version.clone(),
            tier_label: m.tier.label().to_owned(),
            target_labels: m.targets.iter().map(|t| t.label().to_owned()).collect(),
            description: m.description.clone(),
            enabled,
            requires_api_key: m.requires_api_key(),
            secret_key_name: secret_spec.map(|s| s.key.clone()),
            secret_label: secret_spec.map(|s| s.label.clone()),
            secret_description: secret_spec.map(|s| s.description.clone()),
            saved_key_hint,
            key_from_env,
            secret_env_var: secret_spec.map(|s| plugin_config_env_var(&m.id, &s.key)),
            capabilities_summary: build_capabilities_summary(&m),
            max_memory_mb: req_mem,
            exceeds_host_memory_cap: req_mem > host_cap,
        });
    }

    Ok(cards)
}

/// Loads and decrypts a stored plugin secret at runtime (never exposed to templates).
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

/// Toggles a plugin's enabled state (`POST /settings/plugins/{plugin_id}/toggle`).
///
/// Refuses to enable a plugin that requires an API key until an encrypted key is stored.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if database reads or writes fail.
pub async fn plugin_toggle(RoutePath(plugin_id): RoutePath<String>) -> laravel::Result<Response> {
    ensure_builtin_plugins_seeded().await?;
    let Some(manifest) = find_manifest(&plugin_id) else {
        return Ok((StatusCode::NOT_FOUND, "Plugin not found").into_response());
    };
    let Some(row) = db::table(installed_plugins::TABLE)
        .select([
            installed_plugins::ID,
            installed_plugins::PLUGIN_ID,
            installed_plugins::ENABLED,
        ])
        .filter(col(installed_plugins::PLUGIN_ID).eq(plugin_id.as_str()))
        .first::<InstalledPluginRow>()
        .await?
    else {
        return Ok((StatusCode::NOT_FOUND, "Plugin not found").into_response());
    };

    let want_enable = row.enabled == 0;
    if want_enable
        && manifest.requires_api_key()
        && let Some(sec) = manifest.primary_secret_field()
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

    Ok(Redirect::to("/settings?saved=1#sec-plugins").into_response())
}

/// Encrypts and saves (or rotates) a plugin API key (`POST /settings/plugins/{plugin_id}/secret`).
///
/// # Errors
///
/// Returns a [`laravel::Error`] if parsing or database writes fail.
pub async fn plugin_save_secret(
    RoutePath(plugin_id): RoutePath<String>,
    request: Request,
) -> laravel::Result<Response> {
    ensure_builtin_plugins_seeded().await?;
    let Some(manifest) = find_manifest(&plugin_id) else {
        return Ok((StatusCode::NOT_FOUND, "Plugin not found").into_response());
    };
    let Some(plugin_row) = db::table(installed_plugins::TABLE)
        .select([installed_plugins::ID])
        .filter(col(installed_plugins::PLUGIN_ID).eq(plugin_id.as_str()))
        .first::<IdOnlyRow>()
        .await?
    else {
        return Ok((StatusCode::NOT_FOUND, "Plugin not found").into_response());
    };

    let form = request.parse::<SaveSecretInput>()?;
    let config_key = form
        .config_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| manifest.primary_secret_field().map(|f| f.key.clone()))
        .unwrap_or_else(|| "api_key".to_owned());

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

    Ok(Redirect::to("/settings?saved=1#sec-plugins").into_response())
}

/// Clears a stored encrypted API key and disables the plugin if the key was required
/// (`POST /settings/plugins/{plugin_id}/secret/clear`).
///
/// # Errors
///
/// Returns a [`laravel::Error`] if database writes fail.
pub async fn plugin_clear_secret(
    RoutePath(plugin_id): RoutePath<String>,
    request: Request,
) -> laravel::Result<Response> {
    ensure_builtin_plugins_seeded().await?;
    let Some(manifest) = find_manifest(&plugin_id) else {
        return Ok((StatusCode::NOT_FOUND, "Plugin not found").into_response());
    };
    let Some(plugin_row) = db::table(installed_plugins::TABLE)
        .select([installed_plugins::ID])
        .filter(col(installed_plugins::PLUGIN_ID).eq(plugin_id.as_str()))
        .first::<IdOnlyRow>()
        .await?
    else {
        return Ok((StatusCode::NOT_FOUND, "Plugin not found").into_response());
    };

    let form = request.parse::<ClearSecretInput>()?;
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

    Ok(Redirect::to("/settings?saved=1#sec-plugins").into_response())
}
