#![forbid(unsafe_code)]

//! Integration tests for `veda_core::data_pack`.
//!
//! Verifies Tier-1 declarative TOML Data Pack parsing, SHA-256 digests,
//! vehicle spec materialization, and security and schema rejections.

use veda_core::build_profile::ProfileSource;
use veda_core::data_pack::{data_pack_sha256, parse_data_pack_toml};

const SAMPLE_PACK_TOML: &str = r#"
[manifest]
id = "sample-turbo-pack"
name = "Sample Turbo Platform Pack"
version = "1.0.0"
tier = "data_pack"
targets = ["web", "cli", "tui", "mcp"]
description = "Factory targets and OEM trouble codes for turbocharged direct-injection engines."

[[vehicle_specs]]
key = "turbo-gdi-23"
name = "Turbo GDI 2.3L Factory Spec"
summary = "Factory 2.3L turbocharged direct-injection calibration targets."
make = "ExampleMotors"
model = "Hatch RS"
engine_code = "EX23T"
year_min = 2016
year_max = 2018
fuel_type = "gasoline"
fuel_octane_aki = 93
ethanol_content_pct = 10.0
induction_type = "turbo"
fueling_architecture = "gdi"
target_boost_gauge_kpa = 160.0
target_cruise_lambda = 1.00
target_wot_lambda = 0.81
target_frp_idle_kpa = 4500.0
target_frp_wot_kpa = 18500.0
idle_rpm_target = 800
redline_rpm = 6800
thermostat_open_c = 90.0
max_iat_c = 60.0

[[oem_dtcs]]
code = "P1450"
make = "ExampleMotors"
title_plain = "Fuel tank vacuum cannot bleed down"
title_technical = "Unable to Bleed Up Fuel Tank Vacuum"
summary_plain = "Check the fuel vapor purge valve and vent solenoid for sticking."
summary_technical = "Inspect EVAP purge solenoid stuck open or blocked canister vent."
channels = ["evap", "ftp", "stft"]
"#;

#[test]
fn valid_tier1_data_pack_parses_hashes_and_materializes_build_profile()
-> Result<(), Box<dyn std::error::Error>> {
    let pack = parse_data_pack_toml(SAMPLE_PACK_TOML)?;
    assert_eq!(pack.manifest.id, "sample-turbo-pack");
    assert_eq!(pack.vehicle_specs.len(), 1);
    assert_eq!(pack.oem_dtcs.len(), 1);

    let profile = pack.vehicle_specs[0].to_build_profile(&pack.manifest.id, &pack.manifest.version);
    assert_eq!(profile.profile_source, ProfileSource::DataPack);
    assert_eq!(
        profile.preset_key.as_deref(),
        Some("sample-turbo-pack/turbo-gdi-23")
    );
    assert_eq!(profile.preset_version.as_deref(), Some("1.0.0"));
    assert_eq!(profile.target_boost_gauge_kpa, Some(160.0));
    assert_eq!(profile.redline_rpm, Some(6_800));
    assert!(profile.validate().is_ok());

    let digest = data_pack_sha256(SAMPLE_PACK_TOML.as_bytes());
    assert_eq!(digest.len(), 64);
    assert!(digest.bytes().all(|b| b.is_ascii_hexdigit()));
    Ok(())
}

#[test]
fn data_pack_validator_rejects_network_hosts_wrong_tier_and_empty_packs() {
    let with_network = r#"
[manifest]
id = "bad-net-pack"
name = "Bad Network Pack"
version = "1.0.0"
tier = "data_pack"
targets = ["web"]
description = "Illegal network host."

[manifest.capabilities]
allowed_http_hosts = ["example.com"]

[[oem_dtcs]]
code = "P1450"
make = "Test"
title_plain = "Test"
title_technical = "Test"
summary_plain = "Test"
summary_technical = "Test"
"#;
    assert!(parse_data_pack_toml(with_network).is_err());

    let empty = r#"
[manifest]
id = "empty-pack"
name = "Empty Pack"
version = "1.0.0"
tier = "data_pack"
targets = ["web"]
description = "Contains no entries."
"#;
    assert!(parse_data_pack_toml(empty).is_err());
}

#[test]
fn reference_example_data_pack_overlays_locator_locations_pinouts_and_smoke_profiles()
-> Result<(), Box<dyn std::error::Error>> {
    let example_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("data-packs")
        .join("inline4-turbo-gdi-reference.toml");
    let raw = std::fs::read_to_string(example_path)?;
    let pack = parse_data_pack_toml(&raw)?;
    assert_eq!(pack.locations.len(), 2);
    assert_eq!(pack.pinouts.len(), 2);
    assert_eq!(pack.smoke_profiles.len(), 1);
    assert!(pack.has_locator_data());
    assert!(pack.matches_vehicle_hint("2020 Reference Turbo GDI TGDI20"));

    let mut plan = veda_core::locator::rank_suspects(
        veda_core::locator::EngineArchetype::Inline4Turbo,
        None,
        &[],
        &[],
    );
    veda_core::locator::select_and_apply_data_pack(
        &mut plan,
        std::slice::from_ref(&pack),
        None,
        Some("2020 Turbo GDI TGDI20"),
    )?;

    let active = plan
        .active_pack
        .as_ref()
        .ok_or("active pack provenance missing")?;
    assert_eq!(active.id, "inline4-turbo-gdi-reference");
    assert_eq!(active.locations_applied, 2);
    assert_eq!(active.pinouts_applied, 2);
    assert_eq!(active.smoke_profiles_available, 1);

    let o2 = plan
        .nodes
        .iter()
        .find(|n| n.id == "b1s1-o2")
        .ok_or("b1s1-o2 node missing")?;
    assert_eq!(o2.connector_id.as_deref(), Some("C134"));
    assert!(
        o2.access_note
            .as_deref()
            .is_some_and(|n| n.contains("22mm"))
    );
    assert_eq!(plan.pinouts.len(), 6);
    assert_eq!(plan.pinouts[0].pin_number, "C134-1");
    assert_eq!(plan.pinouts[0].node_id.as_deref(), Some("b1s1-o2"));
    assert!(
        plan.smoke_guide
            .as_ref()
            .is_some_and(|s| (s.pressure_psi - 14.0).abs() < 0.01)
    );

    let mut no_pack_plan = veda_core::locator::rank_suspects(
        veda_core::locator::EngineArchetype::Inline4Turbo,
        None,
        &[],
        &[],
    );
    veda_core::locator::select_and_apply_data_pack(
        &mut no_pack_plan,
        std::slice::from_ref(&pack),
        Some("none"),
        Some("2020 Turbo GDI TGDI20"),
    )?;
    assert!(no_pack_plan.active_pack.is_none());

    assert!(
        veda_core::locator::select_and_apply_data_pack(
            &mut no_pack_plan,
            &[pack],
            Some("unknown-pack"),
            None,
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn data_pack_validation_and_token_boundary_matching_reject_bad_inputs()
-> Result<(), Box<dyn std::error::Error>> {
    let short_model_pack = parse_data_pack_toml(
        r#"
[manifest]
id = "civic-si-pack"
name = "Civic Si Pack"
version = "1.0.0"
tier = "data_pack"
targets = ["web"]
description = "Short model token test."

[[vehicle_specs]]
key = "civic-si"
name = "Civic Si"
summary = "Test."
make = "Honda"
model = "Si"
engine_code = "LS"
fuel_type = "gasoline"
induction_type = "na"
fueling_architecture = "pfi"
"#,
    )?;
    assert!(!short_model_pack.matches_vehicle_hint("Diagnosis session 2024"));
    assert!(!short_model_pack.matches_vehicle_hint("Idle controls log"));

    let bad_archetype = r#"
[manifest]
id = "bad-arch"
name = "Bad Arch"
version = "1.0.0"
tier = "data_pack"
targets = ["web"]
description = "Invalid archetype."

[[locations]]
node_id = "b1s1-o2"
archetype = "inline4-turboo"
label_plain = "O2"
label_technical = "B1S1"
access_note = "Top"
"#;
    let err = parse_data_pack_toml(bad_archetype)
        .err()
        .ok_or("expected bad archetype error")?;
    assert!(err.contains("locations[0].archetype"));

    let bad_pressure = r#"
[manifest]
id = "bad-smoke"
name = "Bad Smoke"
version = "1.0.0"
tier = "data_pack"
targets = ["web"]
description = "Overpressure."

[[smoke_profiles]]
mode = "boost"
hookup_point = "Intake boot"
pressure_psi = 99.0
"#;
    let err = parse_data_pack_toml(bad_pressure)
        .err()
        .ok_or("expected bad pressure error")?;
    assert!(err.contains("smoke_profiles[0].pressure_psi"));

    let unknown_field = r#"
[manifest]
id = "typo-pack"
name = "Typo Pack"
version = "1.0.0"
tier = "data_pack"
targets = ["web"]
description = "Unknown key."

[[smoke_profiles]]
mode = "boost"
hookup_point = "Intake boot"
pressure_psi = 10.0
note = "typo should fail deny_unknown_fields"
"#;
    assert!(parse_data_pack_toml(unknown_field).is_err());

    let reserved_id = r#"
[manifest]
id = "none"
name = "Reserved"
version = "1.0.0"
tier = "data_pack"
targets = ["web"]
description = "Reserved id."

[[smoke_profiles]]
mode = "boost"
hookup_point = "Intake boot"
pressure_psi = 10.0
"#;
    assert!(parse_data_pack_toml(reserved_id).is_err());
    Ok(())
}

#[test]
fn data_pack_pid_aliases_parse_and_validate() -> Result<(), Box<dyn std::error::Error>> {
    let pid_alias_pack = parse_data_pack_toml(
        r#"
[manifest]
id = "ford-pcm-aliases"
name = "Ford PCM Aliases"
version = "1.0.0"
tier = "data_pack"
targets = ["web", "cli"]
description = "OEM PID alias test."

[[pid_aliases]]
channel_match = "Measured Boost At Throttle Inlet Pressure Sensor"
canonical_role = "boost_actual"
make = "Ford"
unit_hint = "kPa"
"#,
    )?;
    assert_eq!(pid_alias_pack.pid_aliases.len(), 1);
    Ok(())
}
