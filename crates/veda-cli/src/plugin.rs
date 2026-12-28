#![forbid(unsafe_code)]

//! `veda plugin` subcommands for scaffolding, verifying, packing, and profiling plugins.
//!
//! Covers Tier-1 declarative Data Packs and Tier-2 sandboxed WebAssembly plugins.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Subcommand, ValueEnum};
use serde::Serialize;
use veda_core::data_pack::{data_pack_sha256, parse_data_pack_toml};
use veda_core::obdb::import_obdb_json;
use veda_core::plugin::{DEFAULT_WASM_MAX_MEM_MB, parse_manifest_toml};
use veda_core::plugin_ui::Panel;
use veda_core::wasm_runtime::{
    DEFAULT_WASM_FUEL_BUDGET, WasmLimits, embed_manifest_in_wasm, extract_manifest_from_wasm,
    invoke_wasm_plugin, validate_wasm_binary,
};

/// Starter template tier for `veda plugin init`.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum InitTier {
    /// Tier-1 declarative TOML Data Pack with zero executable code.
    DataPack,
    /// Tier-2 sandboxed WebAssembly plugin manifest in `veda-plugin.toml`.
    Wasm,
}

/// Subcommands under `veda plugin`.
#[derive(Debug, Subcommand)]
pub enum PluginAction {
    /// Scaffold a valid starter Data Pack or WASM plugin manifest template.
    Init {
        /// Unique lowercase plugin slug such as `my-platform-pack`.
        id: String,
        /// Plugin tier template, either `data-pack` or `wasm`.
        #[arg(long, value_enum, default_value_t = InitTier::DataPack)]
        tier: InitTier,
        /// Output file path; defaults to `<id>.toml` or `veda-plugin.toml`.
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Validate a Data Pack, plugin manifest TOML, or packed `.wasm` binary and print its SHA-256 digest.
    Verify {
        /// Path to the `.toml` Data Pack, `veda-plugin.toml` manifest, or packed `.wasm` plugin.
        path: PathBuf,
    },
    /// Embed a `veda-plugin.toml` manifest inside a `.wasm` custom section for single-file upload.
    Pack {
        /// Path to `veda-plugin.toml`.
        manifest: PathBuf,
        /// Path to the compiled `.wasm` binary.
        wasm: PathBuf,
        /// Output path for the self-contained `.wasm` file.
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Profile a Tier-2 `.wasm` plugin's peak memory, CPU fuel, latency, and optional UI preview.
    Bench {
        /// Path to the compiled `.wasm` plugin binary.
        wasm: PathBuf,
        /// Hook name to invoke, such as `render_panel`, `render_page`, or `vin_enrich`.
        #[arg(long, default_value = "vin_enrich")]
        hook: String,
        /// Inline JSON payload or `@path/to/input.json`; defaults to `{}`.
        #[arg(long, default_value = "{}")]
        input: String,
        /// Linear memory limit in MiB for the benchmark run.
        #[arg(long, default_value_t = DEFAULT_WASM_MAX_MEM_MB)]
        max_mem_mb: u16,
        /// CPU fuel budget in WASM instructions.
        #[arg(long, default_value_t = DEFAULT_WASM_FUEL_BUDGET)]
        fuel: u64,
        /// Render a plain-text UI preview when benchmarking `render_panel` or `render_page`.
        #[arg(long, default_value_t = false)]
        preview: bool,
    },
    /// Convert an open-source `OBDb` `signalsets/v3/default.json` file into a validated Tier-1 Data Pack TOML.
    ImportObdb {
        /// Path to the `OBDb` JSON file (e.g. `signalsets/v3/default.json`).
        input: PathBuf,
        /// Unique lowercase plugin slug for the generated Data Pack (e.g. `ford-escape-obdb`).
        #[arg(long)]
        id: String,
        /// Optional human-readable display name; defaults to `<id> OBDb Pack`.
        #[arg(long)]
        name: Option<String>,
        /// Optional default CAN bus override (`hs-can` or `ms-can`) applied to imported signals.
        #[arg(long)]
        bus: Option<String>,
        /// Output path for the generated `.toml` Data Pack; defaults to `<id>.toml`.
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
}

#[derive(Debug, Serialize)]
struct InitOutput<'a> {
    plugin_id: &'a str,
    tier: &'a str,
    path: String,
    sha256: String,
}

#[derive(Debug, Serialize)]
struct ImportObdbOutput<'a> {
    plugin_id: &'a str,
    path: String,
    commands_seen: usize,
    signals_imported: usize,
    signals_skipped: usize,
    sha256: String,
}

#[derive(Debug, Serialize)]
struct VerifyOutput<'a> {
    valid: bool,
    plugin_id: &'a str,
    name: &'a str,
    version: &'a str,
    tier: &'a str,
    vehicle_spec_count: usize,
    oem_dtc_count: usize,
    location_count: usize,
    pinout_count: usize,
    smoke_profile_count: usize,
    signal_def_count: usize,
    ui_panel_count: usize,
    ui_page_count: usize,
    sha256: String,
}

#[derive(Debug, Serialize)]
struct PluginError<'a> {
    code: &'a str,
    error: String,
}

fn emit_json<T: Serialize>(value: &T) -> ExitCode {
    match serde_json::to_string_pretty(value) {
        Ok(s) => {
            println!("{s}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("serialization failed: {e}");
            ExitCode::FAILURE
        }
    }
}

fn emit_err(code: &'static str, msg: String) -> ExitCode {
    if let Ok(s) = serde_json::to_string_pretty(&PluginError { code, error: msg }) {
        eprintln!("{s}");
    }
    ExitCode::FAILURE
}

fn valid_slug(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn render_data_pack_template(id: &str) -> String {
    format!(
        r#"#:schema https://raw.githubusercontent.com/NickSpaghetti/VEDA/main/schemas/data-pack.schema.json
# VEDA Tier-1 Declarative Data Pack
# Verify before uploading to /settings#sec-plugins:
#   veda plugin verify {id}.toml

[manifest]
id = "{id}"
name = "{id} Pack"
version = "1.0.0"
tier = "data_pack"
targets = ["web", "cli", "tui", "mcp"]
description = "Custom vehicle build targets, OEM trouble codes, 3D locations, pinouts, and smoke profiles."

[manifest.capabilities]
reads_masked_vin = false
reads_session_telemetry = false
allowed_http_hosts = []
max_memory_mb = 1

[[vehicle_specs]]
key = "example-spec"
name = "Example Build Spec"
summary = "Replace these canonical SI targets with your platform values."
fuel_type = "gasoline"
fuel_octane_aki = 93
ethanol_content_pct = 10.0
induction_type = "turbo"
fueling_architecture = "gdi"
target_boost_gauge_kpa = 140.0
target_cruise_lambda = 1.00
target_wot_lambda = 0.82
target_frp_idle_kpa = 4500.0
target_frp_wot_kpa = 18000.0
idle_rpm_target = 750
redline_rpm = 6800
thermostat_open_c = 90.0
max_iat_c = 60.0

[[oem_dtcs]]
code = "P1450"
make = "Example"
title_plain = "Fuel tank vacuum cannot bleed down"
title_technical = "Unable to Bleed Up Fuel Tank Vacuum"
summary_plain = "Inspect the fuel vapor purge valve and canister vent solenoid."
summary_technical = "Check EVAP purge solenoid stuck open or blocked canister vent."
channels = ["evap", "ftp", "stft"]

[[locations]]
node_id = "b1s1-o2"
archetype = "inline4-turbo"
label_plain = "Upstream Oxygen Sensor"
label_technical = "B1S1 Wideband O2 Sensor"
connector_id = "C134"
access_note = "Top of downpipe behind heat shield. Use a 22mm slotted oxygen sensor socket."
layer = "exhaust"

[[pinouts]]
node_id = "b1s1-o2"
archetype = "inline4-turbo"
connector_id = "C134"
pin = "Pin 1"
wire_color = "BLU/WHT"
circuit_id = "F18 15A"
role = "Heater 12V Power"
koeo_spec = "12.4 V"
koer_spec = "14.1 V"
resistance_spec = "4.8 Ohms cold"

[[smoke_profiles]]
mode = "boost"
archetype = "inline4-turbo"
hookup_point = "Disconnect intake boot at turbocharger compressor inlet and install cone adapter."
pressure_psi = 12.0
blockoff_points = ["Pinch off PCV breather hose at valve cover"]
known_leak_points = ["Intercooler hot-side silicone coupler", "Diverter valve diaphragm"]
"#
    )
}

fn render_wasm_manifest_template(id: &str) -> String {
    format!(
        r#"# VEDA Tier-2 Sandboxed WASM Plugin Manifest
# Verify with:
#   veda plugin verify veda-plugin.toml

id = "{id}"
name = "{id} Plugin"
version = "1.0.0"
tier = "wasm"
targets = ["web", "cli"]
description = "Sandboxed WebAssembly plugin for VEDA."

[capabilities]
reads_masked_vin = true
reads_session_telemetry = false
allowed_http_hosts = []
max_memory_mb = 8

[[config_fields]]
key = "api_key"
label = "API Key"
description = "Optional personal API key stored AEAD-encrypted at rest."
kind = "secret"
required = false
"#
    )
}

/// Dispatches `veda plugin init` and `veda plugin verify`.
#[must_use]
pub fn run_plugin(action: PluginAction) -> ExitCode {
    match action {
        PluginAction::Init { id, tier, output } => run_init(&id, tier, output.as_deref()),
        PluginAction::Verify { path } => run_verify(&path),
        PluginAction::Pack {
            manifest,
            wasm,
            output,
        } => run_pack(&manifest, &wasm, &output),
        PluginAction::Bench {
            wasm,
            hook,
            input,
            max_mem_mb,
            fuel,
            preview,
        } => run_bench(&wasm, &hook, &input, max_mem_mb, fuel, preview),
        PluginAction::ImportObdb {
            input,
            id,
            name,
            bus,
            output,
        } => run_import_obdb(
            &input,
            &id,
            name.as_deref(),
            bus.as_deref(),
            output.as_deref(),
        ),
    }
}

fn run_import_obdb(
    input: &Path,
    id: &str,
    name: Option<&str>,
    bus: Option<&str>,
    output: Option<&Path>,
) -> ExitCode {
    if !valid_slug(id) {
        return emit_err(
            "validation_error",
            format!(
                "Plugin id '{id}' must use 1-64 lowercase ASCII letters, digits, hyphens, or underscores."
            ),
        );
    }
    let json_text = match fs::read_to_string(input) {
        Ok(s) => s,
        Err(e) => {
            return emit_err(
                "io_error",
                format!("Failed to read {}: {e}", input.display()),
            );
        }
    };
    let display_name = name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| format!("{id} OBDb Pack"), str::to_owned);
    let imported = match import_obdb_json(&json_text, id, &display_name, bus) {
        Ok(res) => res,
        Err(msg) => return emit_err("validation_error", msg),
    };
    let out_path = output.map_or_else(|| PathBuf::from(format!("{id}.toml")), Path::to_path_buf);
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
        && let Err(e) = fs::create_dir_all(parent)
    {
        return emit_err(
            "io_error",
            format!("Failed to create output directory: {e}"),
        );
    }
    if let Err(e) = fs::write(&out_path, imported.toml.as_bytes()) {
        return emit_err(
            "io_error",
            format!("Failed to write {}: {e}", out_path.display()),
        );
    }
    let sha256 = data_pack_sha256(imported.toml.as_bytes());
    emit_json(&ImportObdbOutput {
        plugin_id: id,
        path: out_path.display().to_string(),
        commands_seen: imported.commands_seen,
        signals_imported: imported.signals_imported,
        signals_skipped: imported.signals_skipped,
        sha256,
    })
}

fn run_pack(manifest: &Path, wasm: &Path, output: &Path) -> ExitCode {
    let manifest_text = match fs::read_to_string(manifest) {
        Ok(s) => s,
        Err(e) => {
            return emit_err(
                "io_error",
                format!("Failed to read {}: {e}", manifest.display()),
            );
        }
    };
    let wasm_bytes = match fs::read(wasm) {
        Ok(b) => b,
        Err(e) => {
            return emit_err(
                "io_error",
                format!("Failed to read {}: {e}", wasm.display()),
            );
        }
    };
    let packed = match embed_manifest_in_wasm(&wasm_bytes, &manifest_text) {
        Ok(b) => b,
        Err(msg) => return emit_err("validation_error", msg),
    };
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
        && let Err(e) = fs::create_dir_all(parent)
    {
        return emit_err(
            "io_error",
            format!("Failed to create output directory: {e}"),
        );
    }
    if let Err(e) = fs::write(output, &packed) {
        return emit_err("io_error", format!("Failed to write packed wasm: {e}"));
    }
    let sha256 = data_pack_sha256(&packed);
    let parsed_id = parse_manifest_toml(&manifest_text)
        .map(|m| m.id)
        .unwrap_or_default();
    emit_json(&InitOutput {
        plugin_id: &parsed_id,
        tier: "wasm",
        path: output.display().to_string(),
        sha256,
    })
}

fn run_bench(
    wasm: &Path,
    hook: &str,
    input: &str,
    max_mem_mb: u16,
    fuel: u64,
    preview: bool,
) -> ExitCode {
    let bytes = match fs::read(wasm) {
        Ok(b) => b,
        Err(e) => {
            return emit_err(
                "io_error",
                format!("Failed to read {}: {e}", wasm.display()),
            );
        }
    };
    let input_raw = if let Some(path) = input.strip_prefix('@') {
        match fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => return emit_err("io_error", format!("Failed to read {path}: {e}")),
        }
    } else {
        input.to_owned()
    };
    let input_json: serde_json::Value = match serde_json::from_str(&input_raw) {
        Ok(v) => v,
        Err(e) => return emit_err("parse_error", format!("Invalid --input JSON: {e}")),
    };
    let report = invoke_wasm_plugin(
        &bytes,
        hook,
        &input_json,
        WasmLimits::from_mb(max_mem_mb, fuel),
    );
    let ok = report.status == veda_core::wasm_runtime::WasmStatus::Ok;
    if ok && matches!(hook, "render_panel" | "render_page") {
        let Some(out) = report.output.clone() else {
            return emit_err(
                "validation_error",
                "UI hook returned no JSON panel output.".to_owned(),
            );
        };
        let panel = match Panel::from_json_value(out) {
            Ok(p) => p,
            Err(msg) => return emit_err("validation_error", msg),
        };
        if preview {
            println!("{}", panel.render_plain_text());
            println!(
                "metrics: peak_mem={}B fuel={} duration={}ms",
                report.peak_memory_bytes, report.fuel_consumed, report.duration_ms
            );
            if let Some(stderr) = &report.stderr {
                eprintln!("stderr:\n{stderr}");
            }
            return ExitCode::SUCCESS;
        }
    }
    let code = emit_json(&report);
    if ok { code } else { ExitCode::FAILURE }
}

fn run_init(id: &str, tier: InitTier, output: Option<&Path>) -> ExitCode {
    if !valid_slug(id) {
        return emit_err(
            "validation_error",
            "Plugin ID must be 1 to 64 lowercase ASCII letters, digits, hyphens, or underscores."
                .to_owned(),
        );
    }
    let (tier_str, default_name, body) = match tier {
        InitTier::DataPack => (
            "data_pack",
            format!("{id}.toml"),
            render_data_pack_template(id),
        ),
        InitTier::Wasm => (
            "wasm",
            "veda-plugin.toml".to_owned(),
            render_wasm_manifest_template(id),
        ),
    };
    let dest = output.map_or_else(|| PathBuf::from(&default_name), Path::to_path_buf);
    if let Some(parent) = dest.parent()
        && !parent.as_os_str().is_empty()
        && let Err(e) = fs::create_dir_all(parent)
    {
        return emit_err(
            "io_error",
            format!("Failed to create output directory: {e}"),
        );
    }
    if let Err(e) = fs::write(&dest, body.as_bytes()) {
        return emit_err("io_error", format!("Failed to write template: {e}"));
    }
    let sha256 = data_pack_sha256(body.as_bytes());
    emit_json(&InitOutput {
        plugin_id: id,
        tier: tier_str,
        path: dest.display().to_string(),
        sha256,
    })
}

fn run_verify(path: &Path) -> ExitCode {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            return emit_err(
                "io_error",
                format!("Failed to read {}: {e}", path.display()),
            );
        }
    };
    let sha256 = data_pack_sha256(&bytes);

    let is_wasm = bytes.starts_with(b"\0asm")
        || path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wasm"));

    if is_wasm {
        if let Err(msg) = validate_wasm_binary(&bytes) {
            return emit_err("validation_error", msg);
        }
        let manifest_text = match extract_manifest_from_wasm(&bytes) {
            Ok(Some(text)) => text,
            Ok(None) => {
                return emit_err(
                    "validation_error",
                    "WASM binary has no embedded veda_manifest custom section. Run `veda plugin pack` first."
                        .to_owned(),
                );
            }
            Err(msg) => return emit_err("validation_error", msg),
        };
        return match parse_manifest_toml(&manifest_text) {
            Ok(m) => emit_json(&VerifyOutput {
                valid: true,
                plugin_id: &m.id,
                name: &m.name,
                version: &m.version,
                tier: m.tier.as_str(),
                vehicle_spec_count: 0,
                oem_dtc_count: 0,
                location_count: 0,
                pinout_count: 0,
                smoke_profile_count: 0,
                signal_def_count: 0,
                ui_panel_count: m.ui_panels.len(),
                ui_page_count: m.ui_pages.len(),
                sha256,
            }),
            Err(msg) => emit_err("validation_error", msg),
        };
    }

    let Ok(raw) = std::str::from_utf8(&bytes) else {
        return emit_err(
            "parse_error",
            "File must be valid UTF-8 TOML or .wasm binary.".to_owned(),
        );
    };

    if raw.contains("[manifest]") {
        match parse_data_pack_toml(raw) {
            Ok(pack) => emit_json(&VerifyOutput {
                valid: true,
                plugin_id: &pack.manifest.id,
                name: &pack.manifest.name,
                version: &pack.manifest.version,
                tier: pack.manifest.tier.as_str(),
                vehicle_spec_count: pack.vehicle_specs.len(),
                oem_dtc_count: pack.oem_dtcs.len(),
                location_count: pack.locations.len(),
                pinout_count: pack.pinouts.len(),
                smoke_profile_count: pack.smoke_profiles.len(),
                signal_def_count: pack.signal_defs.len(),
                ui_panel_count: pack.manifest.ui_panels.len(),
                ui_page_count: pack.manifest.ui_pages.len(),
                sha256,
            }),
            Err(msg) => emit_err("validation_error", msg),
        }
    } else {
        match parse_manifest_toml(raw) {
            Ok(m) => emit_json(&VerifyOutput {
                valid: true,
                plugin_id: &m.id,
                name: &m.name,
                version: &m.version,
                tier: m.tier.as_str(),
                vehicle_spec_count: 0,
                oem_dtc_count: 0,
                location_count: 0,
                pinout_count: 0,
                smoke_profile_count: 0,
                signal_def_count: 0,
                ui_panel_count: m.ui_panels.len(),
                ui_page_count: m.ui_pages.len(),
                sha256,
            }),
            Err(msg) => emit_err("validation_error", msg),
        }
    }
}
