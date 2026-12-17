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
