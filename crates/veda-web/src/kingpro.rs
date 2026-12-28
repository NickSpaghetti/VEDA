//! Host-side hooks and secret-boundary enforcement for the `kingpro-setup-wizard` Tier-2 WASM plugin.
//!
//! Raw Layer 1 unlock blobs (`21 18 02` and `21 17 00`), raw dongle serials, and raw VINs
//! are handled strictly on the server: blobs are encrypted at rest via `ChaCha20-Poly1305`
//! and never passed into WASM memory, HTML templates, JSON responses, or logs.

use std::collections::BTreeMap;
use std::io::BufReader;
use std::process::{Command, Stdio};
use std::time::Duration;

use axum::Json;
use axum::extract::Multipart;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use laravel::db::{self, FromRow, Values, col};
use serde::Deserialize;
use veda_obd::kingpro::{
    DEFAULT_MAX_LOG_BYTES, DiagnoseLogScanner, ExtractedLogBlobs, KingProSession, UnlockBlobs,
    discover_paired_adapters, extract_unlock_blobs_from_reader, open_kingpro_stream,
};
use veda_obd::{CanBus, CanFilter, CanTransport, IsoTpChannel, run_live_sanity_check};

use crate::handlers::current_timestamp_string;
use crate::plugins::load_decrypted_plugin_secret;
use crate::schema::{installed_plugins, plugin_config_values};
use crate::secrets::encrypt_secret;

/// Canonical plugin identifier for the Tier-2 WASM `KingPro` 5-step setup wizard.
pub const KINGPRO_PLUGIN_ID: &str = "kingpro-setup-wizard";

pub(crate) const SECRET_KEY_AUTH_TOKEN: &str = "auth_token_hex";
pub(crate) const SECRET_KEY_SW_LOAD: &str = "sw_load_hex";
pub(crate) const CONFIG_KEY_BT_ADDRESS: &str = "bt_address";

/// Maximum single line length buffered while streaming a `DiagnoseLog` upload (64 KiB).
const MAX_LINE_BUFFER_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, FromRow)]
struct IdOnlyRow {
    id: i64,
}

#[derive(Debug, Clone, FromRow)]
struct ConfigStatusRow {
    config_key: String,
    is_secret: i64,
    plain_value: Option<String>,
    ciphertext_hex: Option<String>,
}

/// JSON request payload for `POST /plugins/kingpro-setup-wizard/probe-firmware`.
#[derive(Debug, Deserialize)]
pub struct ProbeFirmwareInput {
    /// Bluetooth MAC address (Linux `BlueZ`) or serial device path (`/dev/cu.*`, `\\.\COMx`).
    pub bt_address: String,
}

/// JSON request payload for `POST /plugins/kingpro-setup-wizard/live-check`.
#[derive(Debug, Deserialize)]
pub struct LiveCheckInput {
    /// Optional override for Bluetooth MAC or device path (defaults to saved `bt_address`).
    pub bt_address: Option<String>,
    /// Target CAN bus slug (`hs-can` or `ms-can`).
    pub can_bus: Option<String>,
}

async fn find_kingpro_plugin_pk() -> laravel::Result<Option<i64>> {
    let row = db::table(installed_plugins::TABLE)
        .select([installed_plugins::ID])
        .filter(col(installed_plugins::PLUGIN_ID).eq(KINGPRO_PLUGIN_ID))
        .first::<IdOnlyRow>()
        .await?;
    Ok(row.map(|r| r.id))
}

async fn upsert_plain_value(plugin_pk: i64, key: &str, value: &str) -> laravel::Result<()> {
    let now = current_timestamp_string();
    let key_owned = key.to_owned();
    let val_owned = value.to_owned();
    db::transaction(async move |_tx| {
        let existing = db::table(plugin_config_values::TABLE)
            .select([plugin_config_values::ID])
            .filter(col(plugin_config_values::INSTALLED_PLUGIN_ID).eq(plugin_pk))
            .filter(col(plugin_config_values::CONFIG_KEY).eq(key_owned.as_str()))
            .first::<IdOnlyRow>()
            .await?;
        if let Some(ex) = existing {
            let vals = Values::new()
                .set(plugin_config_values::IS_SECRET, 0_i64)
                .set(plugin_config_values::PLAIN_VALUE, Some(val_owned))
                .set(plugin_config_values::CIPHERTEXT_HEX, Option::<String>::None)
                .set(plugin_config_values::NONCE_HEX, Option::<String>::None)
                .set(plugin_config_values::KEY_HINT, Option::<String>::None)
                .set(plugin_config_values::UPDATED_AT, now);
            db::table(plugin_config_values::TABLE)
                .filter(col(plugin_config_values::ID).eq(ex.id))
                .update(vals)
                .await?;
        } else {
            let vals = Values::new()
                .set(plugin_config_values::INSTALLED_PLUGIN_ID, plugin_pk)
                .set(plugin_config_values::CONFIG_KEY, key_owned)
                .set(plugin_config_values::IS_SECRET, 0_i64)
                .set(plugin_config_values::PLAIN_VALUE, Some(val_owned))
                .set(plugin_config_values::CIPHERTEXT_HEX, Option::<String>::None)
                .set(plugin_config_values::NONCE_HEX, Option::<String>::None)
                .set(plugin_config_values::KEY_HINT, Option::<String>::None)
                .set(plugin_config_values::CREATED_AT, now.clone())
                .set(plugin_config_values::UPDATED_AT, now);
            let _ = db::table(plugin_config_values::TABLE)
                .insert_get_id(vals, plugin_config_values::ID)
                .await?;
        }
        Ok(())
    })
    .await
}

async fn upsert_secret_value(plugin_pk: i64, key: &str, plaintext: &str) -> Result<(), String> {
    let encrypted = encrypt_secret(KINGPRO_PLUGIN_ID, key, plaintext)
        .map_err(|e| format!("failed to encrypt {key}: {e}"))?;
    let now = current_timestamp_string();
    let key_owned = key.to_owned();
    db::transaction(async move |_tx| {
        let existing = db::table(plugin_config_values::TABLE)
            .select([plugin_config_values::ID])
            .filter(col(plugin_config_values::INSTALLED_PLUGIN_ID).eq(plugin_pk))
            .filter(col(plugin_config_values::CONFIG_KEY).eq(key_owned.as_str()))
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
                .set(plugin_config_values::CONFIG_KEY, key_owned)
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
    .await
    .map_err(|e| format!("failed to persist encrypted {key}: {e}"))
}

/// Loads strictly non-secret `KingPro` wizard status metadata for injection into `PanelRequest.state`.
///
/// Raw unlock blobs are never decrypted or returned by this function.
///
/// # Errors
/// Returns a [`laravel::Error`] if querying plugin config storage fails.
pub async fn load_safe_host_status(
    last_error: Option<String>,
) -> laravel::Result<serde_json::Value> {
    let Some(plugin_pk) = find_kingpro_plugin_pk().await? else {
        return Ok(serde_json::json!({ "blobs_imported": false }));
    };

    let rows = db::table(plugin_config_values::TABLE)
        .select([
            plugin_config_values::CONFIG_KEY,
            plugin_config_values::IS_SECRET,
            plugin_config_values::PLAIN_VALUE,
            plugin_config_values::CIPHERTEXT_HEX,
        ])
        .filter(col(plugin_config_values::INSTALLED_PLUGIN_ID).eq(plugin_pk))
        .get::<ConfigStatusRow>()
        .await?;

    let mut has_auth = false;
    let mut has_sw = false;
    let mut plain: BTreeMap<String, String> = BTreeMap::new();

    for row in rows {
        if row.is_secret != 0 {
            let populated = row
                .ciphertext_hex
                .as_deref()
                .is_some_and(|c| !c.trim().is_empty());
            if row.config_key == SECRET_KEY_AUTH_TOKEN {
                has_auth = populated;
            } else if row.config_key == SECRET_KEY_SW_LOAD {
                has_sw = populated;
            }
        } else if let Some(val) = row.plain_value {
            plain.insert(row.config_key, val);
        }
    }

    let mut obj = serde_json::Map::new();
    obj.insert(
        "blobs_imported".to_owned(),
        serde_json::Value::Bool(has_auth && has_sw),
    );
    if let Some(n) = plain
        .get("auth_token_bytes")
        .and_then(|v| v.parse::<u64>().ok())
    {
        obj.insert("auth_token_bytes".to_owned(), serde_json::json!(n));
    }
    if let Some(n) = plain
        .get("sw_load_bytes")
        .and_then(|v| v.parse::<u64>().ok())
    {
        obj.insert("sw_load_bytes".to_owned(), serde_json::json!(n));
    }
    for key in [
        "pack_name",
        "bt_address",
        "can_bus",
        "fw_boot",
        "fw_download",
        "fw_warning",
        "masked_serial",
        "live_masked_vin",
    ] {
        if let Some(val) = plain.get(key)
            && !val.is_empty()
        {
            obj.insert(key.to_owned(), serde_json::Value::String(val.clone()));
        }
    }
    if let Some(b) = plain.get("fw_compatible").map(|v| v == "1" || v == "true") {
        obj.insert("fw_compatible".to_owned(), serde_json::Value::Bool(b));
    }
    if let Some(b) = plain.get("live_ok").map(|v| v == "1" || v == "true") {
        obj.insert("live_ok".to_owned(), serde_json::Value::Bool(b));
    }
    for key in ["live_rpm", "live_voltage_v", "live_coolant_c"] {
        if let Some(val) = plain.get(key).and_then(|v| v.parse::<f64>().ok()) {
            obj.insert(key.to_owned(), serde_json::json!(val));
        }
    }
    let paired_devices = tokio::task::spawn_blocking(discover_paired_adapters)
        .await
        .unwrap_or_default();
    obj.insert(
        "paired_devices".to_owned(),
        serde_json::to_value(paired_devices).unwrap_or_else(|_| serde_json::json!([])),
    );
    if let Some(err) =
        last_error.or_else(|| plain.get("last_error").filter(|s| !s.is_empty()).cloned())
    {
        obj.insert("last_error".to_owned(), serde_json::Value::String(err));
    }

    Ok(serde_json::Value::Object(obj))
}

/// Injects fresh read-only `host_status` into a `PanelRequest` `state` value without
/// creating any `__`-prefixed form controls.
#[must_use]
pub fn attach_host_status(
    state: Option<serde_json::Value>,
    host_status: serde_json::Value,
) -> serde_json::Value {
    let mut map = match state {
        Some(serde_json::Value::Object(m)) => m,
        _ => serde_json::Map::new(),
    };
    map.insert("host_status".to_owned(), host_status);
    serde_json::Value::Object(map)
}

/// Runs host-side `KingPro` wizard actions (`probe_firmware` / `run_live_check`) before
/// invoking the Tier-2 WASM UI hook, returning an optional user-facing error message.
pub async fn handle_wizard_host_action(
    action_id: Option<&str>,
    values: &BTreeMap<String, String>,
) -> Option<String> {
    match action_id {
        Some("probe_firmware") => {
            let manual = values
                .get("bt_address")
                .map(|s| s.trim().to_owned())
                .unwrap_or_default();
            let selected = values
                .get("paired_device")
                .map(|s| s.trim().to_owned())
                .unwrap_or_default();
            let bt = if manual.is_empty() { selected } else { manual };
            if bt.is_empty() {
                return Some(
                    "Select a paired Bluetooth adapter or enter a MAC / serial device path first."
                        .to_owned(),
                );
            }
            execute_probe_firmware(&bt).await.err()
        }
        Some("run_live_check") => {
            let bus_slug = values
                .get("can_bus")
                .map_or_else(|| "hs-can".to_owned(), |s| s.trim().to_owned());
            execute_live_check(None, &bus_slug).await.err()
        }
        _ => None,
    }
}

async fn scan_multipart_diagnoselog(
    mut multipart: Multipart,
) -> Result<veda_obd::kingpro::ExtractedLogBlobs, (StatusCode, String)> {
    let mut scanner = DiagnoseLogScanner::new(DEFAULT_MAX_LOG_BYTES);
    let mut saw_file = false;

    while let Ok(Some(mut field)) = multipart.next_field().await {
        if field.name() != Some("file") && field.name() != Some("diagnoselog") {
            continue;
        }
        saw_file = true;
        let mut pending_line: Vec<u8> = Vec::with_capacity(2048);

        while let Ok(Some(chunk)) = field.chunk().await {
            for &byte in &chunk {
                if byte == b'\n' {
                    let line = String::from_utf8_lossy(&pending_line);
                    match scanner.feed_line(&line) {
                        Ok(true) => {
                            pending_line.clear();
                            break;
                        }
                        Ok(false) => pending_line.clear(),
                        Err(err) => {
                            return Err((StatusCode::UNPROCESSABLE_ENTITY, err.to_string()));
                        }
                    }
                } else if pending_line.len() < MAX_LINE_BUFFER_BYTES {
                    pending_line.push(byte);
                }
            }
            if scanner.is_complete() {
                break;
            }
        }
        if !scanner.is_complete() && !pending_line.is_empty() {
            let line = String::from_utf8_lossy(&pending_line);
            scanner
                .feed_line(&line)
                .map_err(|err| (StatusCode::UNPROCESSABLE_ENTITY, err.to_string()))?;
        }
        break;
    }

    if !saw_file {
        return Err((
            StatusCode::BAD_REQUEST,
            "Missing multipart 'file' field containing DiagnoseLog.".to_owned(),
        ));
    }

    scanner
        .finish()
        .map_err(|err| (StatusCode::UNPROCESSABLE_ENTITY, err.to_string()))
}

/// Streams a multipart `DiagnoseLog` upload line-by-line with early stop, verifies and encrypts
/// both Layer 1 unlock blobs at rest (`ChaCha20-Poly1305`), and returns only safe summary metadata.
///
/// Route: `POST /plugins/kingpro-setup-wizard/import-diagnoselog`
///
/// # Errors
/// Returns a [`laravel::Error`] if database persistence fails.
pub async fn import_diagnoselog(
    headers: HeaderMap,
    multipart: Multipart,
) -> laravel::Result<Response> {
    let Some(plugin_pk) = find_kingpro_plugin_pk().await? else {
        return Ok((
            StatusCode::NOT_FOUND,
            "Install the kingpro-setup-wizard plugin before importing a DiagnoseLog.",
        )
            .into_response());
    };

    let extracted = match scan_multipart_diagnoselog(multipart).await {
        Ok(ext) => ext,
        Err((status, msg)) => {
            if wants_json(&headers) {
                return Ok((status, Json(serde_json::json!({ "error": msg }))).into_response());
            }
            upsert_plain_value(plugin_pk, "last_error", &msg).await?;
            return Ok(Redirect::to("/p/kingpro-setup-wizard/wizard?step=3").into_response());
        }
    };

    persist_extracted_blobs_response(plugin_pk, &headers, extracted).await
}

fn wants_json(headers: &HeaderMap) -> bool {
    headers
        .get(axum::http::header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|s| s.contains("application/json"))
}

async fn persist_extracted_blobs_response(
    plugin_pk: i64,
    headers: &HeaderMap,
    extracted: ExtractedLogBlobs,
) -> laravel::Result<Response> {
    let (auth_hex, sw_hex) = extracted.blobs.to_hex_pair();
    if let Err(err) = upsert_secret_value(plugin_pk, SECRET_KEY_AUTH_TOKEN, &auth_hex).await {
        return Ok((StatusCode::INTERNAL_SERVER_ERROR, err).into_response());
    }
    if let Err(err) = upsert_secret_value(plugin_pk, SECRET_KEY_SW_LOAD, &sw_hex).await {
        return Ok((StatusCode::INTERNAL_SERVER_ERROR, err).into_response());
    }

    upsert_plain_value(
        plugin_pk,
        "auth_token_bytes",
        &extracted.summary.auth_token_bytes.to_string(),
    )
    .await?;
    upsert_plain_value(
        plugin_pk,
        "sw_load_bytes",
        &extracted.summary.sw_load_bytes.to_string(),
    )
    .await?;
    if let Some(ref pack) = extracted.summary.pack_name {
        upsert_plain_value(plugin_pk, "pack_name", pack).await?;
    }
    upsert_plain_value(plugin_pk, "last_error", "").await?;

    if wants_json(headers) {
        return Ok((
            StatusCode::OK,
            Json(serde_json::json!({
                "imported": true,
                "auth_token_bytes": extracted.summary.auth_token_bytes,
                "sw_load_bytes": extracted.summary.sw_load_bytes,
                "pack_name": extracted.summary.pack_name,
            })),
        )
            .into_response());
    }

    Ok(Redirect::to("/p/kingpro-setup-wizard/wizard?step=3").into_response())
}

/// Pulls the newest `DiagnoseLog` from a USB-connected Android phone over ADB, streams it
/// directly into `veda-obd` with early stop, and encrypts both Layer 1 unlock blobs at rest.
///
/// Route: `POST /plugins/kingpro-setup-wizard/pull-diagnoselog-adb`
///
/// # Errors
/// Returns a [`laravel::Error`] if database persistence fails.
pub async fn pull_diagnoselog_adb(headers: HeaderMap) -> laravel::Result<Response> {
    let Some(plugin_pk) = find_kingpro_plugin_pk().await? else {
        return Ok((
            StatusCode::NOT_FOUND,
            "Install the kingpro-setup-wizard plugin before importing a DiagnoseLog.",
        )
            .into_response());
    };

    let pulled = tokio::task::spawn_blocking(pull_newest_diagnoselog_via_adb)
        .await
        .map_err(|e| format!("ADB worker failed: {e}"));

    let extracted = match pulled {
        Ok(Ok(ext)) => ext,
        Ok(Err(msg)) | Err(msg) => {
            if wants_json(&headers) {
                return Ok((
                    StatusCode::BAD_GATEWAY,
                    Json(serde_json::json!({ "error": msg })),
                )
                    .into_response());
            }
            upsert_plain_value(plugin_pk, "last_error", &msg).await?;
            return Ok(Redirect::to("/p/kingpro-setup-wizard/wizard?step=3").into_response());
        }
    };

    persist_extracted_blobs_response(plugin_pk, &headers, extracted).await
}

fn pull_newest_diagnoselog_via_adb() -> Result<ExtractedLogBlobs, String> {
    let serial = detect_adb_device()?;
    let find_out = Command::new("adb")
        .args([
            "-s",
            &serial,
            "shell",
            "find /sdcard/ -maxdepth 10 -type f -path '*/DiagnoseLog/*' ! -name '*.dat' ! -name '*.tmp' 2>/dev/null",
        ])
        .output()
        .map_err(|e| format!("failed to run adb find: {e}"))?;

    let stdout = String::from_utf8_lossy(&find_out.stdout);
    let mut candidates: Vec<String> = stdout
        .lines()
        .map(str::trim)
        .filter(|line| {
            line.starts_with("/sdcard/") && line.to_ascii_lowercase().contains("diagnoselog")
        })
        .map(ToOwned::to_owned)
        .collect();
    // Sort descending so newest timestamped logs are scanned first.
    candidates.sort();
    candidates.reverse();

    if candidates.is_empty() {
        return Err(
            "No DiagnoseLog files found under /sdcard/ on the connected Android phone. Run one EOBD2 session in eDiag first."
                .to_owned(),
        );
    }

    let mut last_err = String::from("no valid Layer 1 unlock frames found in DiagnoseLog files");
    for remote in candidates {
        let mut child = Command::new("adb")
            .args(["-s", &serial, "exec-out", "cat", &remote])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("failed to stream {remote} via adb: {e}"))?;

        if let Some(stdout_pipe) = child.stdout.take() {
            let res = extract_unlock_blobs_from_reader(
                BufReader::new(stdout_pipe),
                DEFAULT_MAX_LOG_BYTES,
            );
            let _ = child.kill();
            let _ = child.wait();
            match res {
                Ok(ext) => return Ok(ext),
                Err(err) => last_err = err.to_string(),
            }
        } else {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    Err(format!(
        "Scanned DiagnoseLog files on Android device {serial}, but could not extract unlock blobs: {last_err}"
    ))
}

fn detect_adb_device() -> Result<String, String> {
    let first = Command::new("adb")
        .arg("devices")
        .output()
        .map_err(|_| {
            "adb is not installed or not on PATH on the VEDA host. Install Android platform-tools or upload DiagnoseLog manually."
                .to_owned()
        })?;
    if let Some(serial) = first_ready_adb_serial(&String::from_utf8_lossy(&first.stdout)) {
        return Ok(serial);
    }
    // Never kill a host-side ADB daemon from inside a Docker container (the container
    // cannot enumerate host USB devices if it restarts the daemon itself).
    if !std::path::Path::new("/.dockerenv").exists() {
        let _ = Command::new("adb").arg("kill-server").output();
        let _ = Command::new("adb").arg("start-server").output();
        let retry = Command::new("adb")
            .arg("devices")
            .output()
            .map_err(|e| format!("failed to query adb devices: {e}"))?;
        if let Some(serial) = first_ready_adb_serial(&String::from_utf8_lossy(&retry.stdout)) {
            return Ok(serial);
        }
    }
    Err(
        "No authorized Android device detected over USB. Plug in your phone, enable USB Debugging, and accept the RSA prompt (if running in Docker, ensure `adb devices` shows your phone on the host)."
            .to_owned(),
    )
}

fn first_ready_adb_serial(stdout: &str) -> Option<String> {
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("List of devices") || trimmed.starts_with('*')
        {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let serial = parts.next()?;
        let state = parts.next()?;
        if state == "device" {
            return Some(serial.to_owned());
        }
    }
    None
}

/// Probes adapter identity (`21 03`) and firmware (`21 05`) via `veda-obd` offloaded onto a blocking worker.
///
/// Route: `POST /plugins/kingpro-setup-wizard/probe-firmware`
///
/// # Errors
/// Returns a [`laravel::Error`] if database persistence fails.
pub async fn probe_firmware_endpoint(
    Json(input): Json<ProbeFirmwareInput>,
) -> laravel::Result<Response> {
    let target = input.bt_address.trim();
    if target.is_empty() {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            "bt_address must not be empty.",
        )
            .into_response());
    }
    match execute_probe_firmware(target).await {
        Ok(summary) => Ok((StatusCode::OK, Json(summary)).into_response()),
        Err(msg) => Ok((
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "error": msg })),
        )
            .into_response()),
    }
}

/// Decrypts Layer 1 unlock blobs server-side and runs a live vehicle sanity check offloaded onto a blocking worker.
///
/// Route: `POST /plugins/kingpro-setup-wizard/live-check`
///
/// # Errors
/// Returns a [`laravel::Error`] if database persistence fails.
pub async fn live_check_endpoint(Json(input): Json<LiveCheckInput>) -> laravel::Result<Response> {
    let bus_slug = input.can_bus.as_deref().unwrap_or("hs-can");
    match execute_live_check(input.bt_address.as_deref(), bus_slug).await {
        Ok(summary) => Ok((StatusCode::OK, Json(summary)).into_response()),
        Err(msg) => Ok((
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "error": msg })),
        )
            .into_response()),
    }
}

async fn execute_probe_firmware(target: &str) -> Result<serde_json::Value, String> {
    let plugin_pk = find_kingpro_plugin_pk()
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "kingpro-setup-wizard plugin is not installed.".to_owned())?;

    upsert_plain_value(plugin_pk, "bt_address", target)
        .await
        .map_err(|e| e.to_string())?;

    let target_owned = target.to_owned();
    let (fw, masked_serial) = tokio::task::spawn_blocking(move || {
        let stream = open_kingpro_stream(&target_owned, Duration::from_secs(5))?;
        let mut session = KingProSession::new(stream).with_timeout(Duration::from_secs(3));
        let identity = session.query_identity()?;
        let fw = session.query_firmware()?;
        Ok::<_, veda_obd::ObdError>((fw, identity.masked_serial()))
    })
    .await
    .map_err(|e| format!("probe worker failed: {e}"))?
    .map_err(|e| e.to_string())?;

    let compatible = fw.is_known_compatible();
    let warning = fw.compatibility_warning();

    upsert_plain_value(plugin_pk, "fw_boot", &fw.boot)
        .await
        .map_err(|e| e.to_string())?;
    upsert_plain_value(plugin_pk, "fw_download", &fw.download)
        .await
        .map_err(|e| e.to_string())?;
    upsert_plain_value(
        plugin_pk,
        "fw_compatible",
        if compatible { "1" } else { "0" },
    )
    .await
    .map_err(|e| e.to_string())?;
    upsert_plain_value(plugin_pk, "fw_warning", warning.as_deref().unwrap_or(""))
        .await
        .map_err(|e| e.to_string())?;
    upsert_plain_value(plugin_pk, "masked_serial", &masked_serial)
        .await
        .map_err(|e| e.to_string())?;

    Ok(serde_json::json!({
        "fw_boot": fw.boot,
        "fw_download": fw.download,
        "fw_compatible": compatible,
        "fw_warning": warning,
        "masked_serial": masked_serial,
    }))
}

async fn execute_live_check(
    bt_override: Option<&str>,
    bus_slug: &str,
) -> Result<serde_json::Value, String> {
    let plugin_pk = find_kingpro_plugin_pk()
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "kingpro-setup-wizard plugin is not installed.".to_owned())?;

    let bus = CanBus::from_slug(bus_slug).unwrap_or(CanBus::HsCan500k);
    upsert_plain_value(plugin_pk, "can_bus", bus_slug)
        .await
        .map_err(|e| e.to_string())?;

    let target = if let Some(bt) = bt_override.map(str::trim).filter(|s| !s.is_empty()) {
        bt.to_owned()
    } else {
        let status = load_safe_host_status(None)
            .await
            .map_err(|e| e.to_string())?;
        status
            .get("bt_address")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| {
                "No Bluetooth MAC or serial device path configured (Step 4).".to_owned()
            })?
    };

    let auth_hex = load_decrypted_plugin_secret(KINGPRO_PLUGIN_ID, SECRET_KEY_AUTH_TOKEN)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| {
            "Missing Layer 1 auth token blob (import DiagnoseLog in Step 3).".to_owned()
        })?;
    let sw_hex = load_decrypted_plugin_secret(KINGPRO_PLUGIN_ID, SECRET_KEY_SW_LOAD)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| {
            "Missing Layer 1 software load blob (import DiagnoseLog in Step 3).".to_owned()
        })?;
    let blobs = UnlockBlobs::from_hex_pair(&auth_hex, &sw_hex).map_err(|e| e.to_string())?;

    let check = tokio::task::spawn_blocking(move || {
        let stream = open_kingpro_stream(&target, Duration::from_secs(5))?;
        let mut session = KingProSession::new(stream).with_timeout(Duration::from_secs(3));
        session.unlock_layer1(&blobs)?;
        session.open_can(bus, CanFilter::obd2_responses())?;
        let mut isotp = IsoTpChannel::new(session);
        let result = run_live_sanity_check(&mut isotp, bus, Duration::from_secs(2));
        let mut session = isotp.into_inner();
        let _ = session.close_can();
        result
    })
    .await
    .map_err(|e| format!("live check worker failed: {e}"))?
    .map_err(|e| e.to_string())?;

    upsert_plain_value(plugin_pk, "live_ok", "1")
        .await
        .map_err(|e| e.to_string())?;
    if let Some(rpm) = check.rpm {
        upsert_plain_value(plugin_pk, "live_rpm", &format!("{rpm:.1}"))
            .await
            .map_err(|e| e.to_string())?;
    }
    if let Some(v) = check.voltage_v {
        upsert_plain_value(plugin_pk, "live_voltage_v", &format!("{v:.2}"))
            .await
            .map_err(|e| e.to_string())?;
    }
    if let Some(c) = check.coolant_c {
        upsert_plain_value(plugin_pk, "live_coolant_c", &format!("{c:.1}"))
            .await
            .map_err(|e| e.to_string())?;
    }
    if let Some(ref vin) = check.masked_vin {
        upsert_plain_value(plugin_pk, "live_masked_vin", vin)
            .await
            .map_err(|e| e.to_string())?;
    }

    Ok(serde_json::json!({
        "live_ok": true,
        "bus": check.bus.label(),
        "rpm": check.rpm,
        "voltage_v": check.voltage_v,
        "coolant_c": check.coolant_c,
        "masked_vin": check.masked_vin,
    }))
}
