#![forbid(unsafe_code)]

//! Interactive Rust E85 Blend Calculator built directly on `veda-plugin-sdk`.
//!
//! Compiles to `wasm32-wasip1` with zero `unsafe` code and zero hand-written JSON.

use veda_plugin_sdk::{BadgeTone, Panel, PanelRequest, run_panel_plugin};

fn main() {
    run_panel_plugin(|req: PanelRequest| {
        let tank_gal = req.f64_val("tank_gal", 12.0).clamp(1.0, 50.0);
        let pump_gas = req.str_val("pump_gas").unwrap_or("e10").to_owned();
        let pump_pct = if pump_gas == "e0" { 0.0 } else { 10.0 };
        let winter_blend = req.flag("winter_blend");
        let e85_pct = if winter_blend { 70.0 } else { 85.0 };
        let target_e = req.f64_val("target_e", 50.0).clamp(pump_pct, e85_pct);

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

        Panel::new("E85 Blend Advisor")
            .subtitle(format!("Target E{target_e:.0} mix for a {tank_gal:.1} gallon tank"))
            .stat("Target Mix", format!("E{target_e:.0}"), BadgeTone::Accent)
            .stat(
                "Stoich Air-Fuel Ratio",
                format!("{stoich_afr:.2}:1"),
                BadgeTone::Success,
            )
            .text(format!(
                "Add {e85_gal:.2} gallons of {e85_label} and {pump_gal:.2} gallons of {pump_label}."
            ))
            .divider()
            .number_input("target_e", "Target Ethanol Percent", target_e, pump_pct, e85_pct, 1.0, "%")
            .number_input("tank_gal", "Tank Capacity", tank_gal, 1.0, 50.0, 0.5, "gal")
            .select(
                "pump_gas",
                "Pump Fuel",
                [("e10", "Pump Gas E10 (10%)"), ("e0", "Ethanol-Free E0 (0%)")],
                pump_gas,
            )
            .toggle("winter_blend", "Assume Winter E70 (70%)", winter_blend)
            .button("recalculate", "Recalculate Mix")
            .table(
                ["Fuel", "Gallons"],
                vec![
                    vec![e85_label.to_owned(), format!("{e85_gal:.2}")],
                    vec![pump_label.to_owned(), format!("{pump_gal:.2}")],
                ],
            )
            .with_state(serde_json::json!({ "tank_gal": tank_gal, "target_e": target_e }))
    });
}
