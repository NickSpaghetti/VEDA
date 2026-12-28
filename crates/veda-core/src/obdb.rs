#![forbid(unsafe_code)]

//! Clean-room importer for open-source `OBDb` (`signalsets/v3/default.json`) definitions
//! into VEDA Tier-1 declarative TOML Data Packs (`[[signal_defs]]`).
//!
//! Zero executable code, zero regex, zero network access.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde::Deserialize;

use crate::data_pack::{DataPack, MAX_PACK_SIGNAL_DEFS, SignalDefPackEntry, parse_data_pack_toml};
use crate::plugin::{PluginCapabilities, PluginManifest, PluginTarget, PluginTier};

/// Schema header comment emitted at the top of imported Data Pack TOML files.
const DATA_PACK_SCHEMA_HEADER: &str = "#:schema https://raw.githubusercontent.com/NickSpaghetti/VEDA/main/schemas/data-pack.schema.json";

/// Result of converting an `OBDb` JSON signalset into a validated VEDA Data Pack.
#[derive(Debug, Clone)]
pub struct ObdbImportResult {
    /// Validated [`DataPack`] ready for immediate use or inspection.
    pub pack: DataPack,
    /// Rendered TOML text with schema directive, guaranteed to pass [`parse_data_pack_toml`].
    pub toml: String,
    /// Number of `OBDb` commands inspected.
    pub commands_seen: usize,
    /// Number of `[[signal_defs]]` imported.
    pub signals_imported: usize,
    /// Number of signals skipped due to unsupported command format, bit width, or scale.
    pub signals_skipped: usize,
}

#[derive(Debug, Deserialize)]
struct ObdbRoot {
    #[serde(default)]
    commands: Vec<ObdbCommand>,
}

#[derive(Debug, Deserialize)]
struct ObdbCommand {
    #[serde(default)]
    hdr: Option<String>,
    #[serde(default)]
    rax: Option<String>,
    #[serde(default)]
    cmd: BTreeMap<String, String>,
    #[serde(default)]
    bus: Option<String>,
    #[serde(default)]
    proto: Option<String>,
    #[serde(default)]
    signals: Vec<ObdbSignal>,
}

#[derive(Debug, Deserialize)]
struct ObdbSignal {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    fmt: Option<ObdbFormat>,
}

#[derive(Debug, Deserialize)]
struct ObdbFormat {
    #[serde(default)]
    bix: u16,
    #[serde(default = "default_obdb_len")]
    len: u16,
    #[serde(default = "default_obdb_one")]
    mul: f64,
    #[serde(default = "default_obdb_one")]
    div: f64,
    #[serde(default)]
    add: f64,
    #[serde(default)]
    sign: bool,
    #[serde(default)]
    endian: Option<String>,
    #[serde(default)]
    min: Option<f64>,
    #[serde(default)]
    max: Option<f64>,
    #[serde(default)]
    unit: Option<String>,
}

const fn default_obdb_len() -> u16 {
    8
}

const fn default_obdb_one() -> f64 {
    1.0
}

/// Imports an `OBDb` `signalsets/v3/default.json` payload into a validated VEDA Tier-1 Data Pack.
///
/// # Errors
/// Returns a descriptive error string if the JSON is malformed, if `pack_id` is invalid, if
/// `default_bus` is invalid, or if zero importable signals are found.
pub fn import_obdb_json(
    json_str: &str,
    pack_id: &str,
    pack_name: &str,
    default_bus: Option<&str>,
) -> Result<ObdbImportResult, String> {
    let normalized_bus = normalize_default_bus(default_bus)?;
    let root: ObdbRoot =
        serde_json::from_str(json_str).map_err(|e| format!("failed to parse OBDb JSON: {e}"))?;

    let commands_seen = root.commands.len();
    let (signal_defs, signals_skipped) =
        collect_obdb_signals(&root.commands, normalized_bus.as_deref());

    if signal_defs.is_empty() {
        return Err(
            "no importable OBD-II/UDS signals found in OBDb JSON (expected commands with 01/21/22 PIDs and 1..=32 bit formats)"
                .to_owned(),
        );
    }

    let pack = build_signal_data_pack(pack_id, pack_name, signal_defs)?;
    let toml = render_signal_pack_toml(&pack);

    // Round-trip validation guarantees emitted TOML satisfies size and schema limits.
    let verified = parse_data_pack_toml(&toml)?;
    let signals_imported = verified.signal_defs.len();

    Ok(ObdbImportResult {
        pack: verified,
        toml,
        commands_seen,
        signals_imported,
        signals_skipped,
    })
}

fn normalize_default_bus(default_bus: Option<&str>) -> Result<Option<String>, String> {
    let Some(raw) = default_bus else {
        return Ok(None);
    };
    let norm = raw.trim().to_ascii_lowercase();
    if norm != "hs-can" && norm != "ms-can" {
        return Err(format!(
            "invalid --bus '{raw}'; expected 'hs-can' or 'ms-can'"
        ));
    }
    Ok(Some(norm))
}

fn collect_obdb_signals(
    commands: &[ObdbCommand],
    default_bus: Option<&str>,
) -> (Vec<SignalDefPackEntry>, usize) {
    let mut signal_defs: Vec<SignalDefPackEntry> = Vec::new();
    let mut seen_ids: BTreeSet<String> = BTreeSet::new();
    let mut signals_skipped: usize = 0;

    for command in commands {
        let Some((service, pid)) = parse_obdb_cmd(&command.cmd) else {
            signals_skipped = signals_skipped.saturating_add(command.signals.len());
            continue;
        };

        let tx_id = match command.hdr.as_deref() {
            Some(h) => match parse_hex_u32(h) {
                Some(id) if id <= 0x1FFF_FFFF => id,
                _ => {
                    signals_skipped = signals_skipped.saturating_add(command.signals.len());
                    continue;
                }
            },
            None => 0x7E0,
        };

        let rx_id = match command.rax.as_deref() {
            Some(r) => match parse_hex_u32(r) {
                Some(id) if id <= 0x1FFF_FFFF => id,
                _ => {
                    signals_skipped = signals_skipped.saturating_add(command.signals.len());
                    continue;
                }
            },
            None => infer_rx_id(tx_id),
        };

        let cmd_bus = default_bus
            .map(str::to_owned)
            .or_else(|| infer_bus(command.bus.as_deref(), command.proto.as_deref()));

        for sig in &command.signals {
            if signal_defs.len() >= MAX_PACK_SIGNAL_DEFS {
                signals_skipped = signals_skipped.saturating_add(1);
                continue;
            }
            let Some(entry) = convert_signal(
                sig,
                tx_id,
                rx_id,
                service,
                pid,
                cmd_bus.clone(),
                &mut seen_ids,
            ) else {
                signals_skipped = signals_skipped.saturating_add(1);
                continue;
            };
            signal_defs.push(entry);
        }
    }

    (signal_defs, signals_skipped)
}

fn build_signal_data_pack(
    pack_id: &str,
    pack_name: &str,
    signal_defs: Vec<SignalDefPackEntry>,
) -> Result<DataPack, String> {
    let manifest = PluginManifest {
        id: pack_id.trim().to_owned(),
        name: pack_name.trim().to_owned(),
        version: "1.0.0".to_owned(),
        tier: PluginTier::DataPack,
        targets: vec![PluginTarget::Web, PluginTarget::Cli, PluginTarget::Tui],
        description: format!(
            "Declarative OBD-II/UDS signal pack imported from OBDb ({} signals).",
            signal_defs.len()
        ),
        capabilities: PluginCapabilities::default(),
        config_fields: Vec::new(),
        ui_panels: Vec::new(),
        ui_pages: Vec::new(),
        default_enabled: false,
    };

    let pack = DataPack {
        manifest,
        vehicle_specs: Vec::new(),
        oem_dtcs: Vec::new(),
        locations: Vec::new(),
        pinouts: Vec::new(),
        smoke_profiles: Vec::new(),
        pid_aliases: Vec::new(),
        signal_defs,
    };
    pack.validate()?;
    Ok(pack)
}

fn escape_toml_str(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('"');
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04X}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn render_signal_pack_toml(pack: &DataPack) -> String {
    let mut out = String::with_capacity(pack.signal_defs.len() * 192 + 512);
    let _ = writeln!(out, "{DATA_PACK_SCHEMA_HEADER}");
    let _ = writeln!(
        out,
        "# Imported from OBDb signalset JSON by `veda plugin import-obdb`\n"
    );
    let _ = writeln!(out, "[manifest]");
    let _ = writeln!(out, "id = {}", escape_toml_str(&pack.manifest.id));
    let _ = writeln!(out, "name = {}", escape_toml_str(&pack.manifest.name));
    let _ = writeln!(out, "version = {}", escape_toml_str(&pack.manifest.version));
    let _ = writeln!(out, "tier = \"data_pack\"");
    let _ = writeln!(out, "targets = [\"web\", \"cli\", \"tui\"]");
    let _ = writeln!(
        out,
        "description = {}",
        escape_toml_str(&pack.manifest.description)
    );

    for sig in &pack.signal_defs {
        let _ = writeln!(out, "\n[[signal_defs]]");
        let _ = writeln!(out, "id = {}", escape_toml_str(&sig.id));
        let _ = writeln!(out, "name = {}", escape_toml_str(&sig.name));
        if !sig.unit.is_empty() {
            let _ = writeln!(out, "unit = {}", escape_toml_str(&sig.unit));
        }
        let _ = writeln!(out, "tx_id = 0x{:X}", sig.tx_id);
        let _ = writeln!(out, "rx_id = 0x{:X}", sig.rx_id);
        let _ = writeln!(out, "service = 0x{:02X}", sig.service);
        let _ = writeln!(out, "pid = 0x{:X}", sig.pid);
        if sig.bit_offset != 0 {
            let _ = writeln!(out, "bit_offset = {}", sig.bit_offset);
        }
        let _ = writeln!(out, "bit_length = {}", sig.bit_length);
        if sig.signed {
            let _ = writeln!(out, "signed = true");
        }
        if sig.little_endian {
            let _ = writeln!(out, "little_endian = true");
        }
        if (sig.scale - 1.0).abs() > f64::EPSILON {
            let _ = writeln!(out, "scale = {}", sig.scale);
        }
        if sig.offset != 0.0 {
            let _ = writeln!(out, "offset = {}", sig.offset);
        }
        if let Some(min) = sig.min {
            let _ = writeln!(out, "min = {min}");
        }
        if let Some(max) = sig.max {
            let _ = writeln!(out, "max = {max}");
        }
        if let Some(ref bus) = sig.bus {
            let _ = writeln!(out, "bus = {}", escape_toml_str(bus));
        }
        if let Some(ref domain) = sig.domain {
            let _ = writeln!(out, "domain = {}", escape_toml_str(domain));
        }
    }

    out
}

fn convert_signal(
    sig: &ObdbSignal,
    tx_id: u32,
    rx_id: u32,
    service: u8,
    pid: u16,
    bus: Option<String>,
    seen_ids: &mut BTreeSet<String>,
) -> Option<SignalDefPackEntry> {
    let base_id = sanitize_slug(&sig.id);
    if base_id.is_empty() {
        return None;
    }

    let fmt = sig.fmt.as_ref()?;
    if fmt.len == 0 || fmt.len > 32 {
        return None;
    }
    let little_endian = match fmt.endian.as_deref().map(str::trim) {
        None | Some("") => false,
        Some(e) if e.eq_ignore_ascii_case("big") => false,
        Some(e) if e.eq_ignore_ascii_case("little") => true,
        Some(_) => return None,
    };
    if !fmt.mul.is_finite() || !fmt.div.is_finite() || fmt.div == 0.0 || !fmt.add.is_finite() {
        return None;
    }
    let scale = fmt.mul / fmt.div;
    if !scale.is_finite() || scale == 0.0 {
        return None;
    }

    let (min, max) = match (fmt.min, fmt.max) {
        (Some(lo), Some(hi)) if lo.is_finite() && hi.is_finite() && lo <= hi => {
            (Some(lo), Some(hi))
        }
        (Some(lo), None) if lo.is_finite() => (Some(lo), None),
        (None, Some(hi)) if hi.is_finite() => (None, Some(hi)),
        _ => (None, None),
    };

    let display_name = sig
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(sig.id.trim())
        .to_owned();

    let unit = fmt
        .unit
        .as_deref()
        .map(normalize_obdb_unit)
        .unwrap_or_default();

    let domain = infer_domain(sig.path.as_deref(), &display_name);

    let unique_id = deduplicate_id(base_id, seen_ids);
    #[allow(clippy::cast_possible_truncation)]
    let bit_length = fmt.len as u8;

    Some(SignalDefPackEntry {
        id: unique_id,
        name: display_name,
        unit,
        tx_id,
        rx_id,
        service,
        pid,
        bit_offset: fmt.bix,
        bit_length,
        signed: fmt.sign,
        little_endian,
        scale,
        offset: fmt.add,
        min,
        max,
        bus,
        domain,
        canonical_role: None,
    })
}

fn parse_obdb_cmd(cmd: &BTreeMap<String, String>) -> Option<(u8, u16)> {
    if cmd.len() != 1 {
        return None;
    }
    let (svc_hex, pid_hex) = cmd.iter().next()?;
    let service = u8::from_str_radix(svc_hex.trim(), 16).ok()?;
    if service == 0 {
        return None;
    }
    let pid = u16::from_str_radix(pid_hex.trim(), 16).ok()?;
    Some((service, pid))
}

fn parse_hex_u32(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    let hex = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    u32::from_str_radix(hex, 16).ok()
}

fn infer_rx_id(tx_id: u32) -> u32 {
    if tx_id == 0x7DF {
        0x7E8
    } else if (0x700..=0x7F7).contains(&tx_id) {
        tx_id + 8
    } else if (tx_id & 0xFFFF_00FF) == 0x18DA_00F1 {
        let ecu = (tx_id >> 8) & 0xFF;
        0x18DA_F100 | ecu
    } else {
        0x7E8
    }
}

fn infer_bus(bus: Option<&str>, proto: Option<&str>) -> Option<String> {
    for raw in [bus, proto].into_iter().flatten() {
        let lower = raw.trim().to_ascii_lowercase();
        if lower.contains("ms-can") || lower.contains("mscan") || lower.contains("125") {
            return Some("ms-can".to_owned());
        }
        if lower.contains("hs-can") || lower.contains("hscan") || lower.contains("500") {
            return Some("hs-can".to_owned());
        }
    }
    None
}

fn infer_domain(path: Option<&str>, name: &str) -> Option<String> {
    let combined = format!(
        "{} {}",
        path.unwrap_or_default().to_ascii_lowercase(),
        name.to_ascii_lowercase()
    );
    if combined.contains("misfire") {
        return Some("misfire".to_owned());
    }
    if combined.contains("fuel trim")
        || combined.contains("stft")
        || combined.contains("ltft")
        || combined.contains("lambda")
        || combined.contains("afr")
    {
        return Some("fuel_trim".to_owned());
    }
    if combined.contains("boost")
        || combined.contains("turbo")
        || combined.contains("wastegate")
        || combined.contains("charge air")
    {
        return Some("boost".to_owned());
    }
    if combined.contains("cam") || combined.contains("vct") || combined.contains("vvt") {
        return Some("cam_timing".to_owned());
    }
    if combined.contains("evap") || combined.contains("purge") {
        return Some("evap".to_owned());
    }
    if combined.contains("trans") || combined.contains("gear") || combined.contains("clutch") {
        return Some("transmission".to_owned());
    }
    if combined.contains("batt") || combined.contains("soc") || combined.contains("hv") {
        return Some("battery".to_owned());
    }
    if combined.contains("coolant")
        || combined.contains("oil temp")
        || combined.contains("thermostat")
    {
        return Some("cooling".to_owned());
    }
    if combined.contains("fuel") || combined.contains("rail") || combined.contains("injector") {
        return Some("fuel".to_owned());
    }
    let from_path = path.map(sanitize_slug).unwrap_or_default();
    if from_path.is_empty() {
        None
    } else {
        Some(from_path)
    }
}

fn normalize_obdb_unit(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "scalar" | "none" | "count" => String::new(),
        "kpa" | "kilopascal" | "kilopascals" => "kPa".to_owned(),
        "psi" => "psi".to_owned(),
        "bar" => "bar".to_owned(),
        "rpm" => "rpm".to_owned(),
        "percent" | "pct" | "%" => "%".to_owned(),
        "celsius" | "degc" | "c" => "C".to_owned(),
        "fahrenheit" | "degf" | "f" => "F".to_owned(),
        "volt" | "volts" | "v" => "V".to_owned(),
        "amp" | "amps" | "ampere" | "amperes" | "a" => "A".to_owned(),
        "kmh" | "kph" | "km/h" | "kilometersperhour" => "km/h".to_owned(),
        "mph" | "milesperhour" => "mph".to_owned(),
        "deg" | "degree" | "degrees" => "deg".to_owned(),
        "second" | "seconds" | "sec" | "s" => "s".to_owned(),
        "millisecond" | "milliseconds" | "ms" => "ms".to_owned(),
        "gramspersecond" | "g/s" | "gps" => "g/s".to_owned(),
        other => other.to_owned(),
    }
}

fn sanitize_slug(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_sep = true;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_sep = false;
        } else if !last_sep && (ch == '_' || ch == '-' || ch == ' ' || ch == '/' || ch == '.') {
            out.push('_');
            last_sep = true;
        }
    }
    while out.ends_with('_') || out.ends_with('-') {
        out.pop();
    }
    out
}

fn deduplicate_id(base: String, seen: &mut BTreeSet<String>) -> String {
    if seen.insert(base.clone()) {
        return base;
    }
    let mut suffix: usize = 2;
    loop {
        let candidate = format!("{base}_{suffix}");
        if seen.insert(candidate.clone()) {
            return candidate;
        }
        suffix = suffix.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::import_obdb_json;

    const SAMPLE_OBDB: &str = r#"{
      "commands": [
        {
          "hdr": "7E0",
          "rax": "7E8",
          "cmd": { "22": "115E" },
          "signals": [
            {
              "id": "OEM_BOOST_ACTUAL",
              "path": "Engine",
              "name": "Turbo Boost Pressure",
              "fmt": {
                "bix": 0,
                "len": 16,
                "mul": 0.01,
                "div": 1,
                "add": -100,
                "sign": false,
                "min": -100,
                "max": 300,
                "unit": "kpa"
              }
            },
            {
              "id": "OEM_VCT_ERROR",
              "path": "Engine",
              "name": "Intake Cam Timing Error",
              "fmt": {
                "bix": 16,
                "len": 16,
                "mul": 1,
                "div": 16,
                "add": 0,
                "sign": true,
                "unit": "degrees"
              }
            }
          ]
        },
        {
          "hdr": "726",
          "bus": "ms-can",
          "cmd": { "22": "DD01" },
          "signals": [
            {
              "id": "BCM_BATT_VOLT",
              "path": "Body",
              "name": "Battery Voltage",
              "fmt": {
                "bix": 0,
                "len": 8,
                "mul": 0.1,
                "unit": "volts"
              }
            }
          ]
        }
      ]
    }"#;

    #[test]
    fn imports_obdb_json_into_validated_toml_pack_and_decodes_signals() -> Result<(), String> {
        let imported = import_obdb_json(SAMPLE_OBDB, "sample-obdb-pack", "Sample OBDb Pack", None)?;

        assert_eq!(imported.commands_seen, 2);
        assert_eq!(imported.signals_imported, 3);
        assert_eq!(imported.signals_skipped, 0);
        assert!(imported.toml.starts_with("#:schema "));

        let boost = &imported.pack.signal_defs[0];
        assert_eq!(boost.id, "oem_boost_actual");
        assert_eq!(boost.tx_id, 0x7E0);
        assert_eq!(boost.rx_id, 0x7E8);
        assert_eq!(boost.service, 0x22);
        assert_eq!(boost.pid, 0x115E);
        assert_eq!(boost.unit, "kPa");
        assert_eq!(boost.domain.as_deref(), Some("boost"));
        assert_eq!(boost.effective_bus(), "hs-can");

        // Decode UDS 62 11 5E + 25000 (0x61A8 -> 250.00 - 100 = 150.0 kPa) + -32 (0xFFE0 -> -2.0 deg)
        let resp = [0x62, 0x11, 0x5E, 0x61, 0xA8, 0xFF, 0xE0];
        let boost_val = boost.decode_response(&resp).ok_or("boost decode failed")?;
        assert!((boost_val - 150.0).abs() < 1e-6);

        let vct = &imported.pack.signal_defs[1];
        assert_eq!(vct.domain.as_deref(), Some("cam_timing"));
        let vct_val = vct.decode_response(&resp).ok_or("vct decode failed")?;
        assert!((vct_val - (-2.0)).abs() < 1e-6);

        // BCM on MS-CAN with inferred rx_id = 0x726 + 8 = 0x72E
        let bcm = &imported.pack.signal_defs[2];
        assert_eq!(bcm.rx_id, 0x72E);
        assert_eq!(bcm.bus.as_deref(), Some("ms-can"));
        assert_eq!(bcm.domain.as_deref(), Some("battery"));
        assert_eq!(bcm.unit, "V");
        Ok(())
    }

    #[test]
    fn rejects_empty_obdb_json() {
        let res = import_obdb_json(r#"{"commands": []}"#, "empty-pack", "Empty", None);
        assert!(res.is_err());
        if let Err(err) = res {
            assert!(err.contains("no importable"));
        }
    }

    #[test]
    fn imports_little_endian_signals_and_skips_unknown_endian() -> Result<(), String> {
        let json = r#"{
          "commands": [
            {
              "hdr": "7E0",
              "rax": "7E8",
              "cmd": { "22": "2001" },
              "signals": [
                {
                  "id": "LE_U16",
                  "name": "LE Unsigned",
                  "fmt": { "bix": 0, "len": 16, "endian": "little", "mul": 1 }
                },
                {
                  "id": "LE_S16",
                  "name": "LE Signed",
                  "fmt": { "bix": 16, "len": 16, "endian": "little", "sign": true, "mul": 1 }
                },
                {
                  "id": "BAD_ENDIAN",
                  "name": "Middle Endian",
                  "fmt": { "bix": 0, "len": 16, "endian": "mixed" }
                }
              ]
            }
          ]
        }"#;
        let res = import_obdb_json(json, "le-pack", "LE Pack", None)?;
        assert_eq!(res.signals_imported, 2);
        assert_eq!(res.signals_skipped, 1);
        assert!(res.toml.contains("little_endian = true"));

        // Little-endian bytes: 0x34 0x12 => 0x1234 (4660), 0xFE 0xFF => -2
        let wire = [0x62, 0x20, 0x01, 0x34, 0x12, 0xFE, 0xFF];
        let u16_val = res.pack.signal_defs[0]
            .decode_response(&wire)
            .ok_or("LE u16 decode failed")?;
        assert!((u16_val - 4660.0).abs() < 1e-6);

        let s16_val = res.pack.signal_defs[1]
            .decode_response(&wire)
            .ok_or("LE s16 decode failed")?;
        assert!((s16_val - (-2.0)).abs() < 1e-6);
        Ok(())
    }
}
