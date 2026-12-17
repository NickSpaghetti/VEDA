#![forbid(unsafe_code)]

//! Real interactive E85 Blend Calculator compiled to `wasm32-wasip1` for VEDA.
//!
//! Reads the WASI `stdin` JSON envelope sent by `veda-web` (`values.target_e`,
//! `values.tank_gal`, `values.pump_gas`, `values.winter_blend`) and emits a
//! `veda_core::plugin_ui::Panel` JSON payload on `stdout`.

use std::io::{self, Read, Write};

fn extract_json_string(input: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let start = input.find(&needle)? + needle.len();
    let rest = input[start..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_owned())
}

fn parse_f64_or(raw: Option<String>, fallback: f64) -> f64 {
    raw.and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(fallback)
}

fn main() {
    let mut raw = String::new();
    let _ = io::stdin().read_to_string(&mut raw);

    let tank_gal = parse_f64_or(extract_json_string(&raw, "tank_gal"), 12.0).clamp(1.0, 50.0);
    let pump_gas = extract_json_string(&raw, "pump_gas").unwrap_or_else(|| "e10".to_owned());
    let pump_pct = if pump_gas == "e0" { 0.0 } else { 10.0 };
    let winter_blend = extract_json_string(&raw, "winter_blend").as_deref() == Some("1");
    let e85_pct = if winter_blend { 70.0 } else { 85.0 };

    let target_e = parse_f64_or(extract_json_string(&raw, "target_e"), 50.0)
        .clamp(pump_pct, e85_pct);

    let e85_gal = if (e85_pct - pump_pct).abs() > f64::EPSILON {
        tank_gal * (target_e - pump_pct) / (e85_pct - pump_pct)
    } else {
        0.0
    };
    let pump_gal = (tank_gal - e85_gal).max(0.0);
    let stoich_afr = 14.7 * (1.0 - target_e / 100.0) + 9.0 * (target_e / 100.0);

    let e85_label = if winter_blend {
        "Winter E70 (70%)"
    } else {
        "Summer E85 (85%)"
    };
    let pump_label = if pump_gas == "e0" {
        "Ethanol-Free E0 (0%)"
    } else {
        "Pump Gas E10 (10%)"
    };
    let target_badge = format!("E{target_e:.0}");
    let subtitle = format!("Target {target_badge} mix for a {tank_gal:.1} gallon tank");
    let summary = format!(
        "Add {e85_gal:.2} gallons of {e85_label} and {pump_gal:.2} gallons of {pump_label}. Estimated stoichiometric Air-Fuel Ratio is {stoich_afr:.2}:1."
    );
    let winter_json = if winter_blend { "true" } else { "false" };

    let out = format!(
        r#"{{"schema_version":1,"title":"E85 Blend Advisor","subtitle":"{subtitle}","blocks":[{{"kind":"stat","label":"Target Mix","value":"{target_badge}","tone":"accent"}},{{"kind":"stat","label":"Stoich Air-Fuel Ratio","value":"{stoich_afr:.2}:1","tone":"success"}},{{"kind":"text","text":"{summary}"}},{{"kind":"divider"}},{{"kind":"input","name":"target_e","label":"Target Ethanol Percent","placeholder":"50","value":"{target_e:.0}"}},{{"kind":"input","name":"tank_gal","label":"Tank Capacity (Gallons)","placeholder":"12","value":"{tank_gal:.1}"}},{{"kind":"select","name":"pump_gas","label":"Pump Fuel","options":[{{"value":"e10","label":"Pump Gas E10 (10%)"}},{{"value":"e0","label":"Ethanol-Free E0 (0%)"}}],"selected":"{pump_gas}"}},{{"kind":"toggle","name":"winter_blend","label":"Assume Winter E70 (70%)","checked":{winter_json}}},{{"kind":"button","action_id":"recalculate","label":"Recalculate Mix","tone":"accent"}},{{"kind":"table","headers":["Fuel","Gallons"],"rows":[["{e85_label}","{e85_gal:.2}"],["{pump_label}","{pump_gal:.2}"]]}}],"state":{{"tank_gal":{tank_gal:.1},"target_e":{target_e:.0}}}}}"#
    );

    let _ = io::stdout().write_all(out.as_bytes());
}
