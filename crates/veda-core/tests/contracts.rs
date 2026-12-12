#![forbid(unsafe_code)]

//! Automated open data contract and `OpenAPI` 3.1 verification tests.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use veda_core::{
    analyze_session, core_contract_files, export_json_string, format_contract_json,
    openapi_spec_json, parse_tc,
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

#[test]
fn checked_in_core_contracts_match_code_generators() -> Result<(), Box<dyn std::error::Error>> {
    let schemas_dir = repo_root().join("schemas");
    for (filename, generated) in core_contract_files() {
        let expected = format_contract_json(&generated);
        let actual = fs::read_to_string(schemas_dir.join(filename))?;
        assert_eq!(
            actual, expected,
            "contract drift detected in schemas/{filename}; run `make contracts-generate`"
        );
    }
    Ok(())
}

#[test]
fn session_and_analysis_exports_satisfy_contract_required_fields()
-> Result<(), Box<dyn std::error::Error>> {
    let tc_bytes = fs::read(repo_root().join("fixtures").join("sample_lsx9.tc"))?;
    let session = parse_tc(&tc_bytes)?;

    // Session JSON export honors session.schema.json required keys.
    let session_json: Value = serde_json::from_str(&export_json_string(&session)?)?;
    let session_schema: Value = serde_json::from_str(&fs::read_to_string(
        repo_root().join("schemas").join("session.schema.json"),
    )?)?;
    let session_obj = session_json
        .as_object()
        .ok_or("session export must be an object")?;
    for req in session_schema["required"]
        .as_array()
        .ok_or("missing required array")?
    {
        let key = req.as_str().ok_or("required key must be string")?;
        assert!(
            session_obj.contains_key(key),
            "session JSON export missing required contract field `{key}`"
        );
    }

    // SessionAnalysis JSON honors analysis.schema.json required keys.
    let analysis_json = serde_json::to_value(analyze_session(&session))?;
    let analysis_schema: Value = serde_json::from_str(&fs::read_to_string(
        repo_root().join("schemas").join("analysis.schema.json"),
    )?)?;
    let analysis_obj = analysis_json
        .as_object()
        .ok_or("analysis must be an object")?;
    for req in analysis_schema["required"]
        .as_array()
        .ok_or("missing required array")?
    {
        let key = req.as_str().ok_or("required key must be string")?;
        assert!(
            analysis_obj.contains_key(key),
            "analysis JSON missing required contract field `{key}`"
        );
    }
    Ok(())
}

#[test]
fn openapi_spec_covers_only_versioned_data_api_routes() -> Result<(), Box<dyn std::error::Error>> {
    let spec = openapi_spec_json();
    assert_eq!(spec["openapi"], "3.1.0");
    let paths = spec["paths"].as_object().ok_or("paths must be an object")?;
    assert!(!paths.is_empty(), "OpenAPI paths must not be empty");
    for path in paths.keys() {
        assert!(
            path.starts_with("/api/v1/"),
            "OpenAPI spec must only version /api/v1/* Data API routes, found `{path}`"
        );
    }
    Ok(())
}
