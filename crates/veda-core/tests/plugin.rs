#![forbid(unsafe_code)]

//! Integration tests for `veda_core::plugin` manifest parsing and validation.
//!
//! Covers manifest schema validation and built-in dogfooded plugin manifests.

use veda_core::plugin::{PluginTarget, PluginTier, builtin_plugin_manifests, parse_manifest_toml};

#[test]
fn builtin_plugin_manifests_all_validate_and_distinguish_auth_requirements() {
    let manifests = builtin_plugin_manifests();
    assert!(manifests.len() >= 3);
    for m in &manifests {
        assert!(
            m.validate().is_ok(),
            "built-in plugin {} failed validation: {:?}",
            m.id,
            m.validate()
        );
    }

    let nhtsa = manifests.iter().find(|m| m.id == "nhtsa-vpic");
    assert!(nhtsa.is_some_and(|m| !m.requires_api_key() && m.supports_target(PluginTarget::Web)));

    let autodev = manifests.iter().find(|m| m.id == "auto-dev-vin");
    assert!(autodev.is_some_and(|m| m.requires_api_key() && m.tier == PluginTier::Builtin));
}

#[test]
fn manifest_toml_parser_accepts_valid_and_rejects_unsafe_secret_defaults() {
    let valid = r#"
id = "custom-ecoboost-pack"
name = "Ford EcoBoost Spec Pack"
version = "1.2.0"
tier = "data_pack"
targets = ["web", "cli", "tui", "mcp"]
description = "Factory targets for EcoBoost platforms."

[capabilities]
reads_masked_vin = false
reads_session_telemetry = false
allowed_http_hosts = []
max_memory_mb = 2
"#;
    let parsed = parse_manifest_toml(valid);
    assert!(parsed.is_ok());

    let bad_secret = r#"
id = "bad-secret-plugin"
name = "Bad Secret"
version = "1.0.0"
tier = "wasm"
targets = ["web"]
description = "Invalid hardcoded default on secret."

[[config_fields]]
key = "api_key"
label = "API Key"
description = "Should never have a default."
kind = "secret"
required = true
default_value = "hardcoded-secret"
"#;
    assert!(parse_manifest_toml(bad_secret).is_err());

    let bad_host = r#"
id = "bad-host-plugin"
name = "Bad Host"
version = "1.0.0"
tier = "wasm"
targets = ["web"]
description = "Invalid host URL with scheme."

[capabilities]
allowed_http_hosts = ["https://api.example.com/v1"]
"#;
    assert!(parse_manifest_toml(bad_host).is_err());
}
