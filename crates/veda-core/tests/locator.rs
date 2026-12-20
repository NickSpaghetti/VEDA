#![forbid(unsafe_code)]

//! Deterministic tests for the Engine and Wiring Locator ranking, specs, and directive validation.

use veda_core::dtc::parse_dtc;
use veda_core::locator::{
    EngineArchetype, LocatorDirective, SmokeTestMode, archetype_scene_spec, infer_archetype,
    rank_suspects, validate_directive,
};

#[test]
fn p0171_ranks_intake_boot_first_and_selects_intake_smoke_mode()
-> Result<(), Box<dyn std::error::Error>> {
    let dtc = parse_dtc("P0171").ok_or("expected valid P0171")?;
    let plan = rank_suspects(EngineArchetype::Inline4Na, None, &[], &[dtc]);

    assert_eq!(plan.recommended_smoke_mode, SmokeTestMode::Intake);
    assert_eq!(plan.status_label, "Running Lean");
    assert!(!plan.metrics.attached);
    assert!(plan.metrics.idle_trim_pct.is_none());
    assert_eq!(plan.pinouts.len(), 4);
    assert_eq!(plan.fault_models.len(), 4);

    let first = plan
        .suspects
        .first()
        .ok_or("expected at least one ranked suspect")?;
    assert_eq!(first.node_id, "intake-boot");
    assert_eq!(first.rank, 1);
    Ok(())
}

#[test]
fn p0030_ranks_upstream_o2_sensor_first_and_selects_exhaust_smoke_mode()
-> Result<(), Box<dyn std::error::Error>> {
    let dtc = parse_dtc("P0030").ok_or("expected valid P0030")?;
    let plan = rank_suspects(EngineArchetype::Inline4Na, None, &[], &[dtc]);

    assert_eq!(plan.recommended_smoke_mode, SmokeTestMode::Exhaust);
    let first = plan
        .suspects
        .first()
        .ok_or("expected at least one ranked suspect")?;
    assert_eq!(first.node_id, "b1s1-o2");
    Ok(())
}

#[test]
fn archetype_scene_spec_and_inference_cover_na_and_turbo_layouts() {
    assert_eq!(
        infer_archetype(Some("turbocharged"), Some("2.0L I4")),
        EngineArchetype::Inline4Turbo
    );
    assert_eq!(
        infer_archetype(None, Some("Subaru EJ25 Boxer")),
        EngineArchetype::Boxer4
    );
    assert_eq!(infer_archetype(None, Some("5.0L V8")), EngineArchetype::V8);

    let na_spec = archetype_scene_spec(EngineArchetype::Inline4Na);
    let turbo_spec = archetype_scene_spec(EngineArchetype::Inline4Turbo);
    assert!(turbo_spec.boxes.len() > na_spec.boxes.len());
    assert!(na_spec.smoke_profiles.contains_key("intake"));
    assert!(turbo_spec.smoke_profiles.contains_key("boost"));

    for arch in EngineArchetype::all() {
        let spec = archetype_scene_spec(arch);
        assert!(spec.boxes.len() >= 10);
        assert!(spec.tubes.len() >= 10);
        assert!(spec.camera_presets.contains_key("iso"));
    }
}

#[test]
fn directive_validator_accepts_known_nodes_and_rejects_hallucinated_ids() {
    let plan = rank_suspects(EngineArchetype::Inline4Na, None, &[], &[]);

    let ok_focus = LocatorDirective::FocusNode {
        node_id: "intake-boot".to_owned(),
        zoom: Some(1.4),
    };
    assert!(validate_directive(&ok_focus, &plan).is_ok());

    let bad_focus = LocatorDirective::FocusNode {
        node_id: "flux-capacitor".to_owned(),
        zoom: Some(1.0),
    };
    assert!(validate_directive(&bad_focus, &plan).is_err());

    let bad_zoom = LocatorDirective::FocusNode {
        node_id: "intake-boot".to_owned(),
        zoom: Some(99.0),
    };
    assert!(validate_directive(&bad_zoom, &plan).is_err());

    let bad_net = LocatorDirective::HighlightNets {
        net_ids: vec!["fake-net".to_owned()],
        pulse: true,
    };
    assert!(validate_directive(&bad_net, &plan).is_err());
}
