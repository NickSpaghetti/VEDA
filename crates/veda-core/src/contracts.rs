//! Code-first open data contract and `OpenAPI` 3.1 specification generators.
//!
//! Emits canonical JSON Schema 2020-12 documents for [`crate::DiagnosticReport`],
//! normalized columnar [`crate::Session`] exports, [`crate::SessionAnalysis`],
//! and the `OpenAPI` 3.1.0 specification for versioned `/api/v1/*` Data API
//! endpoints. Internal Hypermedia HTML/HTMX routes are intentionally excluded
//! from `OpenAPI` versioning.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::report::REPORT_SCHEMA_VERSION;

/// Current semantic version of the VEDA Data API `OpenAPI` specification.
pub const OPENAPI_CONTRACT_VERSION: &str = "1.0.0";

/// Generates the canonical JSON Schema 2020-12 document for [`crate::DiagnosticReport`].
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "declarative JSON Schema 2020-12 literal is clearest inline"
)]
pub fn report_schema_json() -> Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "https://github.com/NickSpaghetti/VEDA/schemas/report.schema.json",
        "title": "VEDA Diagnostic Report",
        "description": "Versioned open data contract for evidence-backed, dual-register vehicle diagnostic reports.",
        "type": "object",
        "additionalProperties": false,
        "required": ["schema_version", "session_id", "urgency", "overview", "findings"],
        "properties": {
            "schema_version": {
                "type": "string",
                "const": REPORT_SCHEMA_VERSION,
                "description": "Semantic version of the VEDA report contract."
            },
            "session_id": {
                "type": "string",
                "minLength": 1,
                "description": "Opaque identifier for the analyzed telemetry session."
            },
            "urgency": { "$ref": "#/$defs/Urgency" },
            "overview": { "$ref": "#/$defs/DualRegisterText" },
            "findings": {
                "type": "array",
                "items": { "$ref": "#/$defs/Finding" }
            }
        },
        "$defs": {
            "Urgency": {
                "type": "string",
                "enum": ["info", "monitor", "service_soon", "stop_driving"],
                "description": "Strict vehicle urgency classification paired with explicit labels in UIs."
            },
            "FindingCategory": {
                "type": "string",
                "enum": ["observed", "ruled_out", "next_check", "limitation"],
                "description": "Role of a finding inside the diagnostic report."
            },
            "AggregateMetric": {
                "type": "string",
                "enum": ["mean", "min", "max", "median", "count"],
                "description": "Deterministic summary statistic verified by VEDA guardrails."
            },
            "DualRegisterText": {
                "type": "object",
                "additionalProperties": false,
                "required": ["plain_english", "technical"],
                "properties": {
                    "plain_english": {
                        "type": "string",
                        "minLength": 1,
                        "description": "Clear explanation written for a vehicle owner."
                    },
                    "technical": {
                        "type": "string",
                        "minLength": 1,
                        "description": "Precise shop-technician register with units and test terminology."
                    }
                }
            },
            "EvidenceAnchor": {
                "oneOf": [
                    {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["kind", "channel", "start_frame", "end_frame", "metric", "value", "unit"],
                        "properties": {
                            "kind": { "const": "frame_range" },
                            "channel": { "type": "string", "minLength": 1 },
                            "start_frame": { "type": "integer", "minimum": 0 },
                            "end_frame": { "type": "integer", "minimum": 0 },
                            "metric": { "$ref": "#/$defs/AggregateMetric" },
                            "value": { "type": "number" },
                            "unit": { "type": "string" }
                        }
                    },
                    {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["kind", "label", "value", "unit"],
                        "properties": {
                            "kind": { "const": "point_measurement" },
                            "label": { "type": "string", "minLength": 1 },
                            "value": { "type": "number" },
                            "unit": { "type": "string" }
                        }
                    },
                    {
                        "type": "object",
                        "additionalProperties": false,
                        "required": [
                            "kind",
                            "channel",
                            "filter_channel",
                            "filter_min",
                            "filter_max",
                            "metric",
                            "sample_count",
                            "value",
                            "unit"
                        ],
                        "properties": {
                            "kind": { "const": "filtered_aggregate" },
                            "channel": { "type": "string", "minLength": 1 },
                            "filter_channel": { "type": "string", "minLength": 1 },
                            "filter_min": { "type": ["number", "null"] },
                            "filter_max": { "type": ["number", "null"] },
                            "metric": { "$ref": "#/$defs/AggregateMetric" },
                            "sample_count": { "type": "integer", "minimum": 1 },
                            "value": { "type": "number" },
                            "unit": { "type": "string" }
                        }
                    }
                ]
            },
            "Finding": {
                "type": "object",
                "additionalProperties": false,
                "required": ["id", "category", "title", "detail", "evidence"],
                "properties": {
                    "id": {
                        "type": "string",
                        "minLength": 1,
                        "description": "Unique finding identifier within the report."
                    },
                    "category": { "$ref": "#/$defs/FindingCategory" },
                    "title": { "$ref": "#/$defs/DualRegisterText" },
                    "detail": { "$ref": "#/$defs/DualRegisterText" },
                    "evidence": {
                        "type": "array",
                        "items": { "$ref": "#/$defs/EvidenceAnchor" }
                    }
                }
            }
        }
    })
}

/// Generates the canonical JSON Schema 2020-12 document for [`crate::Session`] JSON exports.
///
/// Matches the wire format emitted by `veda_core::export_json_string`.
#[must_use]
pub fn session_schema_json() -> Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "https://github.com/NickSpaghetti/VEDA/schemas/session.schema.json",
        "title": "VEDA Normalized Telemetry Session",
        "description": "Open columnar JSON contract emitted by veda_core::export_json and stored in content-addressed blobs.",
        "type": "object",
        "additionalProperties": false,
        "required": [
            "metadata",
            "frame_count",
            "timestamps_ms",
            "channels",
            "faults",
            "point_measurements"
        ],
        "properties": {
            "metadata": {
                "type": "object",
                "additionalProperties": false,
                "required": [
                    "source_format",
                    "protocol",
                    "sanitized",
                    "recorded_at_unix_s",
                    "sample_rate_hz",
                    "notes"
                ],
                "properties": {
                    "source_format": { "type": "string", "minLength": 1 },
                    "protocol": { "type": "string", "minLength": 1 },
                    "sanitized": { "type": "boolean" },
                    "recorded_at_unix_s": { "type": ["integer", "null"] },
                    "sample_rate_hz": { "type": ["number", "null"] },
                    "notes": { "type": ["string", "null"] }
                }
            },
            "frame_count": { "type": "integer", "minimum": 0 },
            "timestamps_ms": {
                "type": "array",
                "items": { "type": "integer", "minimum": 0 }
            },
            "channels": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["id", "label", "unit", "kind", "values"],
                    "properties": {
                        "id": { "type": "string", "minLength": 1 },
                        "label": { "type": "string" },
                        "unit": { "type": "string" },
                        "kind": { "type": "string", "enum": ["numeric", "categorical"] },
                        "values": {
                            "type": "array",
                            "items": { "type": ["number", "string", "null"] }
                        }
                    }
                }
            },
            "faults": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["code", "system", "status"],
                    "properties": {
                        "code": { "type": "string", "minLength": 1 },
                        "system": { "type": "string" },
                        "status": { "type": "string" },
                        "description": { "type": ["string", "null"] }
                    }
                }
            },
            "point_measurements": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["label", "value", "unit"],
                    "properties": {
                        "label": { "type": "string", "minLength": 1 },
                        "value": { "type": "number" },
                        "unit": { "type": "string" }
                    }
                }
            }
        }
    })
}

/// Generates the canonical JSON Schema 2020-12 document for [`crate::SessionAnalysis`].
#[must_use]
pub fn analysis_schema_json() -> Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "https://github.com/NickSpaghetti/VEDA/schemas/analysis.schema.json",
        "title": "VEDA Deterministic Session Analysis",
        "description": "Open data contract for deterministic KOEO parity, closed-loop fuel-trim bins, boost/FRP peaks, and EVAP correlation.",
        "type": "object",
        "additionalProperties": false,
        "required": [
            "frame_count",
            "closed_loop_frames",
            "has_fuel_system_channel",
            "koeo_map_baro",
            "koeo_iat_ambient",
            "trim_by_map",
            "trim_by_rpm",
            "trim_by_airflow",
            "boost_peak",
            "frp_peak",
            "evap_correlation"
        ],
        "properties": {
            "frame_count": { "type": "integer", "minimum": 0 },
            "closed_loop_frames": { "type": "integer", "minimum": 0 },
            "has_fuel_system_channel": { "type": "boolean" },
            "koeo_map_baro": { "oneOf": [{ "$ref": "#/$defs/SensorParity" }, { "type": "null" }] },
            "koeo_iat_ambient": { "oneOf": [{ "$ref": "#/$defs/SensorParity" }, { "type": "null" }] },
            "trim_by_map": { "type": "array", "items": { "$ref": "#/$defs/TrimBin" } },
            "trim_by_rpm": { "type": "array", "items": { "$ref": "#/$defs/TrimBin" } },
            "trim_by_airflow": { "type": "array", "items": { "$ref": "#/$defs/TrimBin" } },
            "boost_peak": { "oneOf": [{ "$ref": "#/$defs/PeakReading" }, { "type": "null" }] },
            "frp_peak": { "oneOf": [{ "$ref": "#/$defs/PeakReading" }, { "type": "null" }] },
            "evap_correlation": { "oneOf": [{ "$ref": "#/$defs/EvapTrimSplit" }, { "type": "null" }] }
        },
        "$defs": {
            "SensorParity": {
                "type": "object",
                "additionalProperties": false,
                "required": ["primary_mean", "reference_mean", "abs_delta", "sample_count", "start_frame", "end_frame"],
                "properties": {
                    "primary_mean": { "type": "number" },
                    "reference_mean": { "type": "number" },
                    "abs_delta": { "type": "number", "minimum": 0 },
                    "sample_count": { "type": "integer", "minimum": 1 },
                    "start_frame": { "type": "integer", "minimum": 0 },
                    "end_frame": { "type": "integer", "minimum": 0 }
                }
            },
            "TrimBin": {
                "type": "object",
                "additionalProperties": false,
                "required": ["label", "sample_count", "mean_stft", "mean_ltft", "mean_total"],
                "properties": {
                    "label": { "type": "string", "minLength": 1 },
                    "sample_count": { "type": "integer", "minimum": 1 },
                    "mean_stft": { "type": "number" },
                    "mean_ltft": { "type": "number" },
                    "mean_total": { "type": "number" }
                }
            },
            "PeakReading": {
                "type": "object",
                "additionalProperties": false,
                "required": ["value", "frame", "lambda_at_peak", "frp_at_peak"],
                "properties": {
                    "value": { "type": "number" },
                    "frame": { "type": "integer", "minimum": 0 },
                    "lambda_at_peak": { "type": ["number", "null"] },
                    "frp_at_peak": { "type": ["number", "null"] }
                }
            },
            "EvapTrimSplit": {
                "type": "object",
                "additionalProperties": false,
                "required": [
                    "purge_off_samples",
                    "purge_off_mean_total",
                    "purge_active_samples",
                    "purge_active_mean_total"
                ],
                "properties": {
                    "purge_off_samples": { "type": "integer", "minimum": 0 },
                    "purge_off_mean_total": { "type": ["number", "null"] },
                    "purge_active_samples": { "type": "integer", "minimum": 0 },
                    "purge_active_mean_total": { "type": ["number", "null"] }
                }
            }
        }
    })
}

/// Generates the `OpenAPI` 3.1.0 specification for VEDA's `/api/v1/*` Data API.
///
/// Excludes internal Hypermedia HTML routes.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "declarative OpenAPI 3.1 specification literal is clearest inline"
)]
pub fn openapi_spec_json() -> Value {
    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "VEDA Data API",
            "version": OPENAPI_CONTRACT_VERSION,
            "description": "Versioned Data API for programmatic telemetry ingestion, deterministic analysis retrieval, and open-standard exports. Browser UI routes are Hypermedia HTML/HTMX and are intentionally excluded."
        },
        "paths": {
            "/api/v1/health": {
                "get": {
                    "operationId": "getHealth",
                    "summary": "Check Data API health and version",
                    "responses": {
                        "200": {
                            "description": "Service is healthy",
                            "content": {
                                "application/json": {
                                    "schema": {
                                        "type": "object",
                                        "required": ["status", "version"],
                                        "properties": {
                                            "status": { "type": "string", "const": "ok" },
                                            "version": { "type": "string" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            },
            "/api/v1/sessions": {
                "post": {
                    "operationId": "ingestSession",
                    "summary": "Ingest a .TC or OBD-II .CSV recording into content-addressed blob storage",
                    "requestBody": {
                        "required": true,
                        "content": {
                            "multipart/form-data": {
                                "schema": {
                                    "type": "object",
                                    "required": ["recording"],
                                    "properties": {
                                        "title": { "type": "string" },
                                        "vehicle_id": { "type": "string", "pattern": "^[0-9a-z]{12}$" },
                                        "recording": { "type": "string", "format": "binary" }
                                    }
                                }
                            }
                        }
                    },
                    "responses": {
                        "201": {
                            "description": "Recording parsed and persisted",
                            "content": {
                                "application/json": {
                                    "schema": {
                                        "type": "object",
                                        "required": [
                                            "id",
                                            "title",
                                            "source_format",
                                            "frame_count",
                                            "channel_count",
                                            "raw_sha256",
                                            "normalized_sha256",
                                            "analysis_sha256"
                                        ],
                                        "properties": {
                                            "id": { "type": "string", "pattern": "^[0-9a-z]{12}$" },
                                            "title": { "type": "string" },
                                            "source_format": { "type": "string", "enum": ["tc", "csv"] },
                                            "frame_count": { "type": "integer", "minimum": 0 },
                                            "channel_count": { "type": "integer", "minimum": 0 },
                                            "raw_sha256": { "type": "string", "minLength": 64, "maxLength": 64 },
                                            "normalized_sha256": { "type": "string", "minLength": 64, "maxLength": 64 },
                                            "analysis_sha256": { "type": "string", "minLength": 64, "maxLength": 64 }
                                        }
                                    }
                                }
                            }
                        },
                        "422": { "description": "Invalid or unparseable recording" }
                    }
                }
            },
            "/api/v1/sessions/{id}/analysis": {
                "get": {
                    "operationId": "getSessionAnalysis",
                    "summary": "Retrieve deterministic SessionAnalysis JSON for a stored session",
                    "parameters": [
                        {
                            "name": "id",
                            "in": "path",
                            "required": true,
                            "schema": { "type": "string", "pattern": "^[0-9a-z]{12}$" }
                        }
                    ],
                    "responses": {
                        "200": {
                            "description": "Deterministic analysis payload matching analysis.schema.json",
                            "content": {
                                "application/json": {
                                    "schema": { "$ref": "./analysis.schema.json" }
                                }
                            }
                        },
                        "404": { "description": "Session not found" }
                    }
                }
            },
            "/api/v1/sessions/{id}/export/{format}": {
                "get": {
                    "operationId": "exportSession",
                    "summary": "Download a stored session in an open standard format (csv, json, or mf4)",
                    "parameters": [
                        {
                            "name": "id",
                            "in": "path",
                            "required": true,
                            "schema": { "type": "string", "pattern": "^[0-9a-z]{12}$" }
                        },
                        {
                            "name": "format",
                            "in": "path",
                            "required": true,
                            "schema": { "type": "string", "enum": ["csv", "json", "mf4"] }
                        }
                    ],
                    "responses": {
                        "200": { "description": "Open-standard telemetry export" },
                        "404": { "description": "Session or format not found" }
                    }
                }
            },
            "/api/v1/sessions/{id}/reports": {
                "post": {
                    "operationId": "publishValidatedReport",
                    "summary": "Validate an agent-authored DiagnosticReport against raw session telemetry and persist it",
                    "parameters": [
                        {
                            "name": "id",
                            "in": "path",
                            "required": true,
                            "schema": { "type": "string", "pattern": "^[0-9a-z]{12}$" }
                        }
                    ],
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "./report.schema.json" }
                            }
                        }
                    },
                    "responses": {
                        "201": {
                            "description": "Report passed deterministic guardrails, persisted, and broadcast to live viewers",
                            "content": {
                                "application/json": {
                                    "schema": {
                                        "type": "object",
                                        "required": [
                                            "id",
                                            "session_id",
                                            "share_token",
                                            "share_url",
                                            "urgency",
                                            "finding_count",
                                            "report_sha256"
                                        ],
                                        "properties": {
                                            "id": { "type": "string", "pattern": "^[0-9a-z]{12}$" },
                                            "session_id": { "type": "string", "pattern": "^[0-9a-z]{12}$" },
                                            "share_token": { "type": "string", "minLength": 16 },
                                            "share_url": { "type": "string" },
                                            "urgency": { "type": "string", "enum": ["info", "monitor", "service_soon", "stop_driving"] },
                                            "finding_count": { "type": "integer", "minimum": 0 },
                                            "report_sha256": { "type": "string", "minLength": 64, "maxLength": 64 }
                                        }
                                    }
                                }
                            }
                        },
                        "404": { "description": "Session not found" },
                        "422": { "description": "Report rejected by deterministic veda_core::validate guardrails" }
                    }
                }
            }
        }
    })
}

/// Formats a JSON contract [`Value`] with alphabetically sorted object keys.
///
/// Output order is deterministic regardless of Cargo `serde_json/preserve_order`
/// feature unification.
#[must_use]
pub fn format_contract_json(value: &Value) -> String {
    let mut out = String::new();
    write_canonical_json(value, 0, &mut out);
    out.push('\n');
    out
}

fn write_canonical_json(value: &Value, indent: usize, out: &mut String) {
    match value {
        Value::Object(map) => {
            if map.is_empty() {
                out.push_str("{}");
                return;
            }
            let sorted: BTreeMap<&str, &Value> = map.iter().map(|(k, v)| (k.as_str(), v)).collect();
            out.push_str("{\n");
            let len = sorted.len();
            for (idx, (k, v)) in sorted.into_iter().enumerate() {
                push_indent(indent + 2, out);
                let encoded_key = serde_json::to_string(k).unwrap_or_default();
                out.push_str(&encoded_key);
                out.push_str(": ");
                write_canonical_json(v, indent + 2, out);
                if idx + 1 < len {
                    out.push(',');
                }
                out.push('\n');
            }
            push_indent(indent, out);
            out.push('}');
        }
        Value::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push_str("[\n");
            let len = items.len();
            for (idx, item) in items.iter().enumerate() {
                push_indent(indent + 2, out);
                write_canonical_json(item, indent + 2, out);
                if idx + 1 < len {
                    out.push(',');
                }
                out.push('\n');
            }
            push_indent(indent, out);
            out.push(']');
        }
        _ => {
            out.push_str(&serde_json::to_string(value).unwrap_or_default());
        }
    }
}

fn push_indent(spaces: usize, out: &mut String) {
    for _ in 0..spaces {
        out.push(' ');
    }
}

/// Generates the JSON Schema 2020-12 contract for Tier-1 Declarative TOML Data Packs.
///
/// Derived directly from [`crate::data_pack::DataPack`] via `schemars::JsonSchema` so
/// Rust struct fields, enum variants, and doc comments are the single source of truth.
#[must_use]
pub fn data_pack_schema_json() -> Value {
    let schema = schemars::schema_for!(crate::data_pack::DataPack);
    let mut val = serde_json::to_value(schema).unwrap_or_else(|_| json!({}));
    if let Some(obj) = val.as_object_mut() {
        obj.insert(
            "$id".to_owned(),
            Value::String(
                "https://raw.githubusercontent.com/NickSpaghetti/VEDA/main/schemas/data-pack.schema.json".to_owned(),
            ),
        );
    }
    val
}

/// Returns all canonical `veda-core` open data contract `(filename, json)` pairs.
#[must_use]
pub fn core_contract_files() -> Vec<(&'static str, Value)> {
    vec![
        ("report.schema.json", report_schema_json()),
        ("session.schema.json", session_schema_json()),
        ("analysis.schema.json", analysis_schema_json()),
        ("data-pack.schema.json", data_pack_schema_json()),
        ("openapi.json", openapi_spec_json()),
    ]
}
