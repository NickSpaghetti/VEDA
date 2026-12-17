#![forbid(unsafe_code)]

//! Unit tests for the `veda_core::plugin_ui` fluent native builder SDK.

use veda_core::plugin_ui::{BadgeTone, Panel};

#[test]
fn fluent_panel_builder_round_trips_wire_json_and_renders_plain_text() {
    let panel = Panel::new("E85 Blend Advisor")
        .subtitle("Target ethanol concentration calculator")
        .stat("Target Mix", "E50", BadgeTone::Accent)
        .text("Add 6.4 gallons of E85 and 5.6 gallons of 93 octane pump gas.")
        .divider()
        .toggle("winter_blend", "Assume Winter E70", false)
        .input("target_e", "Target Ethanol Percent", "50", "50")
        .select(
            "pump_gas",
            "Pump Fuel",
            [("e10", "Pump Gas E10"), ("e0", "Ethanol-Free E0")],
            "e10",
        )
        .button("calculate", "Calculate Mix")
        .table(
            ["Fuel", "Gallons"],
            vec![
                vec!["E85".to_owned(), "6.4".to_owned()],
                vec!["Pump E10".to_owned(), "5.6".to_owned()],
            ],
        )
        .with_state(serde_json::json!({ "tank_gal": 12.0 }));

    let wire = panel.to_json_value();
    assert!(wire.is_ok(), "panel serialization failed: {wire:?}");
    if let Ok(json_val) = wire {
        let decoded = Panel::from_json_value(json_val);
        assert_eq!(decoded, Ok(panel.clone()));
    }

    let text = panel.render_plain_text();
    assert!(text.contains("E85 Blend Advisor"));
    assert!(text.contains("Target Mix: E50"));
    assert!(text.contains("<Calculate Mix>"));
}

#[test]
fn panel_validator_rejects_bad_action_slugs_and_empty_titles() {
    let bad_title = Panel::new("   ");
    assert!(bad_title.validate().is_err());

    let bad_action = Panel::new("Valid").button("BAD ACTION!", "Click");
    assert!(bad_action.validate().is_err());

    let reserved_name = Panel::new("Valid").input("__state", "Spoofed", "", "");
    assert!(reserved_name.validate().is_err());
}
