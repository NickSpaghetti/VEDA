#![forbid(unsafe_code)]

//! Integration tests for the declarative 2D automotive wiring schematic engine.

use std::collections::BTreeSet;

use veda_core::schematics::{
    ComponentKind, SchematicDiagram, WaveformKind, WireRole, all_schematics, find_schematic,
    render_svg, schematic_for_node, schematic_summaries,
};

const EXPECTED_SLUGS: [&str; 10] = [
    "5v-3wire",
    "o2-narrowband",
    "o2-wideband",
    "maf-iat",
    "ntc-thermistor",
    "ckp-cmp",
    "smart-alternator",
    "can-bus",
    "switched-actuators",
    "power-ground-tree",
];

#[test]
fn all_ten_schematics_exist_with_unique_slugs_and_valid_geometry()
-> Result<(), Box<dyn std::error::Error>> {
    let diagrams = all_schematics();
    let summaries = schematic_summaries();

    assert_eq!(diagrams.len(), 10);
    assert_eq!(summaries.len(), 10);

    let mut seen_slugs = BTreeSet::new();
    for diagram in &diagrams {
        assert!(seen_slugs.insert(diagram.slug.as_str()));
        assert_eq!(diagram.view_box_w, 680);
        assert_eq!(diagram.view_box_h, 380);
        assert!(diagram.components.len() >= 3);
        assert!(diagram.wires.len() >= 3);
        assert!(diagram.pins.len() >= 3);
        assert!(diagram.fault_outcomes.len() >= 3);

        let wire_ids: BTreeSet<&str> = diagram.wires.iter().map(|w| w.id.as_str()).collect();
        for pin in &diagram.pins {
            assert!(wire_ids.contains(pin.wire_id.as_str()));
        }
        for outcome in &diagram.fault_outcomes {
            assert!(wire_ids.contains(outcome.highlighted_wire_id.as_str()));
        }
        for wire in &diagram.wires {
            assert!(wire.points.len() >= 2);
            for segment in wire.points.windows(2) {
                let start = segment[0];
                let end = segment[1];
                assert!(start[0] == end[0] || start[1] == end[1]);
            }
        }
    }

    for expected in EXPECTED_SLUGS {
        assert!(seen_slugs.contains(expected));
        let found = find_schematic(expected).ok_or("expected catalog schematic by slug")?;
        assert_eq!(found.slug, expected);
    }

    assert!(find_schematic("nonexistent-circuit").is_none());
    Ok(())
}

#[test]
fn schematic_for_node_maps_known_nodes_and_defaults_to_o2_narrowband() {
    assert_eq!(schematic_for_node("intake-boot").slug, "maf-iat");
    assert_eq!(schematic_for_node("maf-sensor").slug, "maf-iat");
    assert_eq!(schematic_for_node("b1s1-o2").slug, "o2-narrowband");
    assert_eq!(schematic_for_node("exhaust-flange").slug, "o2-narrowband");
    assert_eq!(schematic_for_node("fuel-rail").slug, "switched-actuators");
    assert_eq!(schematic_for_node("coil-pack").slug, "switched-actuators");
    assert_eq!(schematic_for_node("g101").slug, "power-ground-tree");
    assert_eq!(schematic_for_node("g102").slug, "power-ground-tree");
    assert_eq!(schematic_for_node("can-bus").slug, "can-bus");
    assert_eq!(schematic_for_node("unknown-node-id").slug, "o2-narrowband");
}

#[test]
fn render_svg_emits_flat_matte_markup_for_both_registers() {
    for diagram in all_schematics() {
        let plain_svg = render_svg(&diagram, false);
        let tech_svg = render_svg(&diagram, true);

        for svg in [&plain_svg, &tech_svg] {
            assert!(svg.starts_with(
                "<svg id=\"wiring-svg\" class=\"loc-wiring-svg\" viewBox=\"0 0 680 380\" role=\"img\""
            ));
            assert!(svg.ends_with("</svg>"));
            assert!(svg.contains("class=\"wire-hit\""));
            assert!(svg.contains("class=\"wire-base\""));
            assert!(svg.contains("class=\"wire-flow\""));
            assert!(svg.contains("class=\"pin-node\""));
            assert!(svg.contains("text-anchor=\"middle\""));
            assert!(svg.contains("dominant-baseline=\"central\""));
            assert!(!svg.contains("<linearGradient"));
            assert!(!svg.contains("<radialGradient"));
            assert!(!svg.contains("<filter"));
        }

        assert!(plain_svg.contains(&diagram.sheet_label_plain));
        assert!(tech_svg.contains(&diagram.sheet_label_technical));
    }
}

#[test]
fn plain_english_strings_have_no_forbidden_punctuation_or_abbreviations() {
    let forbidden_tokens = [
        "ECU", "PCM", "MAF", "IAT", "STFT", "LTFT", "KOEO", "KOER", "PWM", "GND", "REF", "SIG",
        "RTN", "HTR", "NTC", "CKP", "CMP", "AFR", "MAP", "TPS", "FRP", "EVAP", "DLC", "RPM",
    ];

    for diagram in all_schematics() {
        let mut plain_strings = vec![
            diagram.title_plain.as_str(),
            diagram.sheet_label_plain.as_str(),
            diagram.summary_plain.as_str(),
        ];
        for comp in &diagram.components {
            plain_strings.push(comp.title_plain.as_str());
            plain_strings.push(comp.subtitle_plain.as_str());
        }
        for wire in &diagram.wires {
            plain_strings.push(wire.label_plain.as_str());
        }
        for pin in &diagram.pins {
            plain_strings.push(pin.label_plain.as_str());
        }
        for outcome in &diagram.fault_outcomes {
            plain_strings.push(outcome.label_plain.as_str());
            plain_strings.push(outcome.guidance_plain.as_str());
        }

        for text in plain_strings {
            assert!(!text.contains('\u{2014}'));
            assert!(!text.contains('\u{00b7}'));
            for word in text.split(|ch: char| !ch.is_ascii_alphanumeric()) {
                assert!(!forbidden_tokens.contains(&word));
            }
        }
    }
}

#[test]
fn roles_waveforms_and_json_roundtrip_are_consistent() -> Result<(), Box<dyn std::error::Error>> {
    let roles = [
        WireRole::Battery12V,
        WireRole::Ignition12V,
        WireRole::Ref5V,
        WireRole::SignalAnalog,
        WireRole::SignalPwm,
        WireRole::SignalAcVr,
        WireRole::CanHigh,
        WireRole::CanLow,
        WireRole::LinBus,
        WireRole::SensorGround,
        WireRole::ChassisGround,
    ];
    for role in roles {
        assert_ne!(role.css_color(), "");
        assert!(role.hex_color().starts_with('#'));
    }

    let waveforms = [
        WaveformKind::FlatDc,
        WaveformKind::NarrowbandSwitch,
        WaveformKind::WidebandPump,
        WaveformKind::SquareHall,
        WaveformKind::SineVrAc,
        WaveformKind::PwmLowSide,
        WaveformKind::CanDifferential,
        WaveformKind::LinSerial,
    ];
    for waveform in waveforms {
        assert_ne!(waveform.scope_mode(), "");
    }

    let diagram = find_schematic("o2-narrowband").ok_or("expected o2-narrowband")?;
    assert!(
        diagram
            .components
            .iter()
            .any(|c| c.kind == ComponentKind::Ecu)
    );
    let json = serde_json::to_string(&diagram)?;
    let decoded: SchematicDiagram = serde_json::from_str(&json)?;
    assert_eq!(decoded, diagram);
    Ok(())
}
