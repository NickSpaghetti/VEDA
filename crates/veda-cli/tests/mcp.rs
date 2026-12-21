#![forbid(unsafe_code)]

//! Contract and end-to-end transport tests for `veda mcp` over stdio and Streamable HTTP.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

fn veda_bin() -> &'static str {
    env!("CARGO_BIN_EXE_veda")
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join(name)
}

fn send_stdio_requests(messages: &[Value]) -> Result<Vec<Value>, Box<dyn std::error::Error>> {
    let mut child = Command::new(veda_bin())
        .args(["mcp", "--transport", "stdio"])
        .env("APP_ENV", "testing")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let mut stdin = child.stdin.take().ok_or("missing child stdin")?;
    for msg in messages {
        writeln!(stdin, "{msg}")?;
    }
    drop(stdin);

    let stdout = child.stdout.take().ok_or("missing child stdout")?;
    let mut reader = BufReader::new(stdout);
    let mut responses = Vec::new();
    let mut line = String::new();
    while reader.read_line(&mut line)? > 0 {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            responses.push(serde_json::from_str::<Value>(trimmed)?);
        }
        line.clear();
    }

    let status = child.wait()?;
    assert!(status.success());
    Ok(responses)
}

#[test]
fn mcp_stdio_pinned_tool_schema_contract() -> Result<(), Box<dyn std::error::Error>> {
    let responses = send_stdio_requests(&[
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
        // Notification must not produce a stdout response line.
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
    ])?;

    assert_eq!(responses.len(), 2);
    assert_eq!(responses[0]["id"], 1);
    assert_eq!(responses[0]["result"]["serverInfo"]["name"], "veda");

    assert_eq!(responses[1]["id"], 2);
    let tools = responses[1]["result"]["tools"]
        .as_array()
        .ok_or("missing tools array")?;
    let tool_names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(
        tool_names,
        vec![
            "veda_analyze",
            "veda_query",
            "veda_validate",
            "veda_locator_inspect",
            "veda_locator_focus"
        ]
    );
    assert_eq!(tools[0]["inputSchema"]["required"], json!(["path"]));
    assert_eq!(
        tools[1]["inputSchema"]["required"],
        json!(["path", "channel"])
    );
    assert_eq!(
        tools[2]["inputSchema"]["required"],
        json!(["path", "report"])
    );
    assert_eq!(tools[3]["inputSchema"]["required"], json!(["path"]));
    assert_eq!(tools[4]["inputSchema"]["required"], json!(["directives"]));
    Ok(())
}

#[test]
fn mcp_stdio_executes_analyze_query_and_validate() -> Result<(), Box<dyn std::error::Error>> {
    let fixture_str = fixture("sample_lsx9.tc").to_string_lossy().into_owned();
    let responses = send_stdio_requests(&[
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "veda_analyze", "arguments": { "path": fixture_str } }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "veda_query",
                "arguments": {
                    "path": fixture_str,
                    "channel": "Intake MAP",
                    "filter_channel": "Engine RPM",
                    "filter_min": 700.0,
                    "filter_max": 2500.0
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "veda_validate",
                "arguments": {
                    "path": fixture_str,
                    "report": {
                        "schema_version": "1.0.0",
                        "session_id": "sample_lsx9",
                        "urgency": "monitor",
                        "overview": {"plain_english": "ok", "technical": "ok"},
                        "findings": [{
                            "id": "obs_fake",
                            "category": "observed",
                            "title": {"plain_english": "t", "technical": "t"},
                            "detail": {"plain_english": "d", "technical": "d"},
                            "evidence": [{
                                "kind": "frame_range",
                                "channel": "Intake MAP",
                                "start_frame": 1,
                                "end_frame": 4,
                                "metric": "max",
                                "value": 999.0,
                                "unit": "kPa"
                            }]
                        }]
                    }
                }
            }
        }),
    ])?;

    assert_eq!(responses.len(), 3);

    let analyze_doc: Value = serde_json::from_str(
        responses[0]["result"]["content"][0]["text"]
            .as_str()
            .ok_or("missing analyze text")?,
    )?;
    assert_eq!(analyze_doc["frame_count"], 5);
    assert_eq!(analyze_doc["boost_peak"]["value"], 175.0);

    let query_doc: Value = serde_json::from_str(
        responses[1]["result"]["content"][0]["text"]
            .as_str()
            .ok_or("missing query text")?,
    )?;
    assert_eq!(query_doc["sample_count"], 2);
    assert_eq!(query_doc["mean"], 46.75);

    let val_doc: Value = serde_json::from_str(
        responses[2]["result"]["content"][0]["text"]
            .as_str()
            .ok_or("missing validate text")?,
    )?;
    assert_eq!(val_doc["valid"], false);
    assert_eq!(val_doc["violations"][0]["code"], "value_mismatch");
    assert_eq!(val_doc["violations"][0]["expected"], 175.0);
    Ok(())
}

#[test]
fn mcp_stdio_executes_locator_inspect_and_focus() -> Result<(), Box<dyn std::error::Error>> {
    let fixture_str = fixture("sample_lsx9.tc").to_string_lossy().into_owned();
    let responses = send_stdio_requests(&[
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "veda_locator_inspect",
                "arguments": { "path": fixture_str, "archetype": "inline4-turbo" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "veda_locator_focus",
                "arguments": {
                    "session_id": "sample_lsx9",
                    "archetype": "inline4-turbo",
                    "directives": [{ "op": "focus_node", "node_id": "intake-boot", "zoom": 1.5 }],
                    "note": "Check charge coupler clamp"
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "veda_locator_focus",
                "arguments": {
                    "archetype": "inline4-turbo",
                    "directives": [{ "op": "focus_node", "node_id": "flux-capacitor", "zoom": 1.0 }]
                }
            }
        }),
    ])?;

    assert_eq!(responses.len(), 3);

    assert_eq!(responses[0]["result"]["isError"], false);
    let inspect_doc: Value = serde_json::from_str(
        responses[0]["result"]["content"][0]["text"]
            .as_str()
            .ok_or("missing locator inspect text")?,
    )?;
    assert_eq!(inspect_doc["archetype"], "inline4_turbo");
    assert!(
        inspect_doc["status_label"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    assert!(
        inspect_doc["headline_plain"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    assert!(
        inspect_doc["headline_technical"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    assert!(inspect_doc["recommended_smoke_mode"].is_string());
    let suspects = inspect_doc["suspects"]
        .as_array()
        .ok_or("missing suspects array")?;
    assert_ne!(suspects.len(), 0);
    let valid_node_ids = inspect_doc["valid_node_ids"]
        .as_array()
        .ok_or("missing valid_node_ids array")?;
    assert!(valid_node_ids.iter().any(|id| id == "intake-boot"));
    let valid_net_ids = inspect_doc["valid_net_ids"]
        .as_array()
        .ok_or("missing valid_net_ids array")?;
    assert_ne!(valid_net_ids.len(), 0);
    let valid_schematic_slugs = inspect_doc["valid_schematic_slugs"]
        .as_array()
        .ok_or("missing valid_schematic_slugs array")?;
    assert_ne!(valid_schematic_slugs.len(), 0);

    assert_eq!(responses[1]["result"]["isError"], false);
    let focus_ok: Value = serde_json::from_str(
        responses[1]["result"]["content"][0]["text"]
            .as_str()
            .ok_or("missing locator focus ok text")?,
    )?;
    assert_eq!(focus_ok["valid"], true);
    assert_eq!(focus_ok["directive_count"], 1);
    assert_eq!(focus_ok["delivered"], false);
    assert_eq!(focus_ok["directives"][0]["op"], "focus_node");
    assert_eq!(focus_ok["directives"][0]["node_id"], "intake-boot");
    assert_eq!(focus_ok["note"], "Check charge coupler clamp");

    assert_eq!(responses[2]["result"]["isError"], true);
    let focus_err_text = responses[2]["result"]["content"][0]["text"]
        .as_str()
        .ok_or("missing locator focus error text")?;
    assert!(focus_err_text.contains("flux-capacitor"));
    Ok(())
}

#[test]
fn mcp_streamable_http_serves_initialize_and_tool_calls() -> Result<(), Box<dyn std::error::Error>>
{
    let probe = TcpListener::bind("127.0.0.1:0")?;
    let addr = probe.local_addr()?;
    drop(probe);

    let mut child = Command::new(veda_bin())
        .args(["mcp", "--transport", "http", "--bind", &addr.to_string()])
        .env("APP_ENV", "testing")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;

    let mut stream = None;
    for _ in 0..40 {
        if let Ok(s) = TcpStream::connect(addr) {
            stream = Some(s);
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    let Some(mut conn) = stream else {
        let _ = child.kill();
        return Err("MCP HTTP server did not start in time".into());
    };

    let body = serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": 7,
        "method": "tools/list"
    }))?;
    let req = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    conn.write_all(req.as_bytes())?;
    conn.flush()?;

    let mut raw_resp = String::new();
    conn.read_to_string(&mut raw_resp)?;

    let _ = child.kill();
    let _ = child.wait();

    assert!(raw_resp.starts_with("HTTP/1.1 200 OK"), "resp: {raw_resp}");
    let (_, json_body) = raw_resp
        .split_once("\r\n\r\n")
        .ok_or("missing HTTP body separator")?;
    let doc: Value = serde_json::from_str(json_body)?;
    assert_eq!(doc["id"], 7);
    let tools = doc["result"]["tools"]
        .as_array()
        .ok_or("missing tools array")?;
    assert_eq!(tools.len(), 5);

    Ok(())
}
