//! Model Context Protocol (MCP) server over stdio and Streamable HTTP.
//!
//! Exposes three deterministic VEDA tools over JSON-RPC 2.0:
//!
//! - `veda_analyze`: deterministic KOEO parity, Closed-Loop fuel-trim bins,
//!   boost and FRP peaks, and EVAP purge correlation.
//! - `veda_query`: frame-sliced or filtered channel queries with exact
//!   aggregates (`count`, `min`, `max`, `mean`, `median`) and optional LTTB
//!   downsampling.
//! - `veda_validate`: deterministic guardrail verification of an
//!   agent-authored [`veda_core::DiagnosticReport`] against raw telemetry.
//!
//! The JSON-RPC dispatcher ([`handle_mcp_request`]) is transport-agnostic and
//! shared by both `--transport stdio` and `--transport http` (`axum` + `tokio`).

use std::fs::{self, File};
use std::io::{self, BufReader};
use std::path::Path;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader as TokioBufReader};
use tokio::net::TcpListener;
use tracing::{debug, info};
use veda_core::{
    ChannelValues, DownsampledPoint, FrameIndex, Session, ValidationOptions, analyze_session,
    downsample_lttb, parse_csv, parse_tc, validate_report,
};

const MCP_PROTOCOL_VERSION: &str = "2025-03-26";

/// Typed MCP tool identifiers exposed by VEDA.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum McpTool {
    /// Deterministic telemetry analysis tool (`veda_analyze`).
    Analyze,
    /// Channel query and LTTB downsampling tool (`veda_query`).
    Query,
    /// Diagnostic report guardrail validator (`veda_validate`).
    Validate,
}

impl McpTool {
    /// Canonical MCP tool name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Analyze => "veda_analyze",
            Self::Query => "veda_query",
            Self::Validate => "veda_validate",
        }
    }

    /// Parses an MCP tool name string into an [`McpTool`].
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "veda_analyze" => Some(Self::Analyze),
            "veda_query" => Some(Self::Query),
            "veda_validate" => Some(Self::Validate),
            _ => None,
        }
    }
}

/// Returns the pinned MCP tool definitions exposed by `tools/list`.
#[must_use]
pub fn pinned_tools_schema() -> Value {
    json!({
        "tools": [
            {
                "name": McpTool::Analyze.as_str(),
                "description": "Run deterministic telemetry analysis (KOEO sensor parity, Closed-Loop fuel-trim bins, boost/FRP peaks, EVAP correlation) on a .TC or CSV session.",
                "inputSchema": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["path"],
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Local path to a .TC or OBD-II .CSV recording."
                        }
                    }
                }
            },
            {
                "name": McpTool::Query.as_str(),
                "description": "Query a single channel by optional frame range or numeric filter channel, returning exact aggregates (count, min, max, mean, median) and optional LTTB-downsampled points.",
                "inputSchema": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["path", "channel"],
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Local path to a .TC or OBD-II .CSV recording."
                        },
                        "channel": {
                            "type": "string",
                            "description": "Target channel identifier or label."
                        },
                        "start_frame": {
                            "type": "integer",
                            "minimum": 0,
                            "description": "Optional inclusive zero-based start frame."
                        },
                        "end_frame": {
                            "type": "integer",
                            "minimum": 0,
                            "description": "Optional inclusive zero-based end frame."
                        },
                        "filter_channel": {
                            "type": "string",
                            "description": "Optional numeric channel used to filter frames."
                        },
                        "filter_min": {
                            "type": "number",
                            "description": "Optional inclusive lower bound on filter_channel."
                        },
                        "filter_max": {
                            "type": "number",
                            "description": "Optional inclusive upper bound on filter_channel."
                        },
                        "max_points": {
                            "type": "integer",
                            "minimum": 0,
                            "description": "Optional LTTB point budget for returned samples."
                        }
                    }
                }
            },
            {
                "name": McpTool::Validate.as_str(),
                "description": "Validate an agent-authored DiagnosticReport against raw session telemetry and return structured violations with expected ground-truth values.",
                "inputSchema": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["path", "report"],
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Local path to the raw .TC or OBD-II .CSV session."
                        },
                        "report": {
                            "type": "object",
                            "description": "Candidate DiagnosticReport matching schemas/report.schema.json."
                        }
                    }
                }
            }
        ]
    })
}

/// Dispatches a single JSON-RPC 2.0 MCP request.
///
/// Returns `None` for JSON-RPC notifications (requests without an `id` or
/// `notifications/*` methods).
#[must_use]
pub fn handle_mcp_request(req: &Value) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");

    if method.starts_with("notifications/") || (id.is_none() && method == "initialized") {
        return None;
    }

    let id_val = id.unwrap_or(Value::Null);
    match method {
        "initialize" => Some(jsonrpc_ok(
            &id_val,
            &json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "veda",
                    "version": veda_core::version()
                }
            }),
        )),
        "ping" => Some(jsonrpc_ok(&id_val, &json!({}))),
        "tools/list" => Some(jsonrpc_ok(&id_val, &pinned_tools_schema())),
        "tools/call" => {
            let params = req.get("params").cloned().unwrap_or(Value::Null);
            let result = dispatch_tool_call(&params);
            Some(jsonrpc_ok(&id_val, &result))
        }
        other => Some(jsonrpc_err(
            &id_val,
            -32601,
            &format!("method not found: {other}"),
        )),
    }
}

/// Runs the MCP server over newline-delimited stdin/stdout (`--transport stdio`).
///
/// # Errors
///
/// Returns [`io::Error`] if reading stdin or writing stdout fails.
pub async fn run_stdio() -> io::Result<()> {
    info!("starting VEDA MCP server on stdio");
    let stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    let mut reader = TokioBufReader::new(stdin);
    let mut line = String::new();

    loop {
        line.clear();
        let bytes_read = reader.read_line(&mut line).await?;
        if bytes_read == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        debug!(bytes = trimmed.len(), "received stdio JSON-RPC message");
        let response = match serde_json::from_str::<Value>(trimmed) {
            Ok(req) => handle_mcp_request(&req),
            Err(err) => Some(jsonrpc_err(
                &Value::Null,
                -32700,
                &format!("parse error: {err}"),
            )),
        };

        if let Some(resp) = response {
            let encoded = serde_json::to_string(&resp)
                .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
            stdout.write_all(encoded.as_bytes()).await?;
            stdout.write_all(b"\n").await?;
            stdout.flush().await?;
        }
    }

    Ok(())
}

/// Builds the `axum` [`Router`] implementing MCP Streamable HTTP (`POST /mcp`).
pub fn build_http_router() -> Router {
    Router::new()
        .route("/mcp", post(http_mcp_handler))
        .route("/health", get(http_health_handler))
}

/// Runs the MCP server over Streamable HTTP (`--transport http --bind <addr>`).
///
/// # Errors
///
/// Returns [`io::Error`] if binding the TCP listener or serving HTTP fails.
pub async fn run_http(bind_addr: &str) -> io::Result<()> {
    let listener = TcpListener::bind(bind_addr).await?;
    let local = listener.local_addr()?;
    info!(addr = %local, "starting VEDA MCP Streamable HTTP server");
    axum::serve(listener, build_http_router()).await
}

async fn http_health_handler() -> &'static str {
    "ok"
}

async fn http_mcp_handler(Json(payload): Json<Value>) -> Response {
    match handle_mcp_request(&payload) {
        Some(resp) => (StatusCode::OK, Json(resp)).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AnalyzeArgs {
    path: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct QueryArgs {
    path: String,
    channel: String,
    start_frame: Option<usize>,
    end_frame: Option<usize>,
    filter_channel: Option<String>,
    filter_min: Option<f64>,
    filter_max: Option<f64>,
    max_points: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ValidateArgs {
    path: String,
    report: Value,
}

#[derive(Debug, Serialize)]
struct QueryResult {
    channel: String,
    unit: String,
    sample_count: usize,
    min: Option<f64>,
    max: Option<f64>,
    mean: Option<f64>,
    median: Option<f64>,
    points: Vec<DownsampledPoint>,
}

fn dispatch_tool_call(params: &Value) -> Value {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return tool_error("missing tool name in params");
    };
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    match McpTool::parse(name) {
        Some(McpTool::Analyze) => call_analyze(args),
        Some(McpTool::Query) => call_query(args),
        Some(McpTool::Validate) => call_validate(args),
        None => tool_error(&format!("unknown tool: {name}")),
    }
}

fn call_analyze(args: Value) -> Value {
    let parsed: AnalyzeArgs = match serde_json::from_value(args) {
        Ok(a) => a,
        Err(err) => return tool_error(&format!("invalid veda_analyze arguments: {err}")),
    };
    let session = match load_session_path(Path::new(&parsed.path)) {
        Ok(s) => s,
        Err(msg) => return tool_error(&msg),
    };
    let analysis = analyze_session(&session);
    tool_json(&analysis)
}

fn call_query(args: Value) -> Value {
    let parsed: QueryArgs = match serde_json::from_value(args) {
        Ok(a) => a,
        Err(err) => return tool_error(&format!("invalid veda_query arguments: {err}")),
    };
    let session = match load_session_path(Path::new(&parsed.path)) {
        Ok(s) => s,
        Err(msg) => return tool_error(&msg),
    };

    let Some(target_ch) = find_channel(&session, &parsed.channel) else {
        return tool_error(&format!("channel {:?} not found", parsed.channel));
    };
    let ChannelValues::Numeric(_) = target_ch.values() else {
        return tool_error(&format!("channel {:?} is not numeric", parsed.channel));
    };

    let filter_ch = match parsed.filter_channel.as_deref() {
        Some(name) => {
            let Some(ch) = find_channel(&session, name) else {
                return tool_error(&format!("filter channel {name:?} not found"));
            };
            if ch.values().as_numeric().is_none() {
                return tool_error(&format!("filter channel {name:?} is not numeric"));
            }
            Some(ch)
        }
        None => None,
    };

    if session.frame_count() == 0 {
        return tool_json(&QueryResult {
            channel: target_ch.label().to_owned(),
            unit: target_ch.unit().as_str().to_owned(),
            sample_count: 0,
            min: None,
            max: None,
            mean: None,
            median: None,
            points: Vec::new(),
        });
    }

    let start = parsed.start_frame.unwrap_or(0);
    let end = parsed
        .end_frame
        .unwrap_or(session.frame_count() - 1)
        .min(session.frame_count() - 1);
    if start > end {
        return tool_error(&format!("invalid frame range: {start} > {end}"));
    }

    let mut samples = Vec::new();
    let mut points = Vec::new();
    for idx in start..=end {
        let frame = FrameIndex::new(idx);
        if let Some(fch) = filter_ch {
            let Some(fv) = fch
                .numeric_at(frame)
                .filter(|v| v.is_finite())
                .map(f64::from)
            else {
                continue;
            };
            if parsed.filter_min.is_some_and(|lo| fv < lo)
                || parsed.filter_max.is_some_and(|hi| fv > hi)
            {
                continue;
            }
        }
        if let Some(v) = target_ch.numeric_at(frame).filter(|v| v.is_finite()) {
            let y = f64::from(v);
            samples.push(y);
            points.push(DownsampledPoint {
                frame,
                x: f64::from(session.timestamp_ms(frame).unwrap_or(0)),
                y,
            });
        }
    }

    let (min, max, mean, median) = summarize_samples(&samples);
    let final_points = match parsed.max_points {
        Some(limit) => downsample_lttb(&points, limit),
        None => points,
    };

    tool_json(&QueryResult {
        channel: target_ch.label().to_owned(),
        unit: target_ch.unit().as_str().to_owned(),
        sample_count: samples.len(),
        min,
        max,
        mean,
        median,
        points: final_points,
    })
}

fn call_validate(args: Value) -> Value {
    let parsed: ValidateArgs = match serde_json::from_value(args) {
        Ok(a) => a,
        Err(err) => return tool_error(&format!("invalid veda_validate arguments: {err}")),
    };
    let session = match load_session_path(Path::new(&parsed.path)) {
        Ok(s) => s,
        Err(msg) => return tool_error(&msg),
    };
    let report = match serde_json::from_value(parsed.report) {
        Ok(r) => r,
        Err(err) => return tool_error(&format!("invalid report payload: {err}")),
    };

    let result = validate_report(&session, &report, ValidationOptions::new());
    tool_json(&result)
}

fn load_session_path(path: &Path) -> Result<Session, String> {
    let is_csv = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("csv"));
    if is_csv {
        let file =
            File::open(path).map_err(|e| format!("failed to open {}: {e}", path.display()))?;
        parse_csv(BufReader::new(file))
            .map_err(|e| format!("failed to parse CSV {}: {e}", path.display()))
    } else {
        let bytes =
            fs::read(path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        parse_tc(&bytes).map_err(|e| format!("failed to parse .TC {}: {e}", path.display()))
    }
}

fn find_channel<'a>(session: &'a Session, name: &str) -> Option<&'a veda_core::Channel> {
    let target = name.trim();
    session.channels().iter().find(|ch| {
        ch.id().as_str().eq_ignore_ascii_case(target) || ch.label().eq_ignore_ascii_case(target)
    })
}

fn summarize_samples(samples: &[f64]) -> (Option<f64>, Option<f64>, Option<f64>, Option<f64>) {
    if samples.is_empty() {
        return (None, None, None, None);
    }
    let min = samples.iter().copied().reduce(f64::min);
    let max = samples.iter().copied().reduce(f64::max);
    #[expect(
        clippy::cast_precision_loss,
        reason = "sample count fits well within f64 mantissa"
    )]
    let mean = Some(samples.iter().sum::<f64>() / samples.len() as f64);

    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let center = sorted.len() / 2;
    let median = if sorted.len().is_multiple_of(2) {
        Some(f64::midpoint(sorted[center - 1], sorted[center]))
    } else {
        Some(sorted[center])
    };
    (min, max, mean, median)
}

fn jsonrpc_ok(id: &Value, result: &Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn jsonrpc_err(id: &Value, code: i32, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

fn tool_json<T: Serialize>(value: &T) -> Value {
    let text = serde_json::to_string(value).unwrap_or_else(|_| "{}".to_owned());
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false
    })
}

fn tool_error(message: &str) -> Value {
    json!({
        "content": [{ "type": "text", "text": message }],
        "isError": true
    })
}
