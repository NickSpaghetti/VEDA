//! Binary File Inspector, Structured Builder, and Live Validator Playground handlers.
//!
//! Serves standalone scratchpad mode (`/inspector`), per-session inspection
//! (`/sessions/{id}/inspector`), windowed hex slicing for large files, and
//! live in-memory `.TC` / `.MF4` building and validation without mutating
//! stored sessions.

use std::io::Cursor;

use laravel::axum::Json;
use laravel::axum::extract::{Path as RoutePath, Query};
use laravel::axum::http::{HeaderValue, StatusCode, header};
use laravel::db::{self, FromRow, col};
use laravel::http::{IntoResponse, Response};
use laravel::prelude::*;
use laravel::view::View;
use serde::{Deserialize, Serialize};
use veda_core::inspect::{
    InspectionReport, TcDraftSpec, build_mdf4_draft, build_tc_draft, extract_tc_draft,
    inspect_binary,
};
use veda_core::{export_mdf4, parse_csv, parse_tc};

use crate::blobs::{BlobStore, MAX_BLOB_BYTES};

const DEFAULT_SLICE_LEN: usize = 4096;
const MAX_SLICE_LEN: usize = 16_384;

/// Query parameters for `GET /sessions/{id}/inspector` and `/slice`.
#[derive(Debug, Default, Deserialize)]
pub struct InspectorQuery {
    /// Binary view format: `raw` (default) or `mf4`.
    pub format: Option<String>,
    /// Starting byte offset for windowed hex slicing.
    pub offset: Option<usize>,
    /// Number of bytes to include in the hex window.
    pub len: Option<usize>,
}

/// Request payload for `POST /inspector/inspect`.
#[derive(Debug, Deserialize)]
pub struct InspectRequest {
    /// Display filename for the inspected buffer.
    pub filename: Option<String>,
    /// Hex-encoded binary buffer (spaces/newlines allowed).
    pub hex_bytes: String,
    /// Optional window start offset.
    pub offset: Option<usize>,
    /// Optional window byte length.
    pub len: Option<usize>,
}

/// Request payload for `POST /inspector/build`.
#[derive(Debug, Deserialize)]
pub struct BuildRequest {
    /// Structured `.TC` draft specification.
    pub draft: TcDraftSpec,
    /// Target format: `"tc"` (default) or `"mf4"`.
    pub format: Option<String>,
    /// When `true`, return the raw binary as a downloadable file attachment.
    pub download: Option<bool>,
}

/// JSON response payload returned to the Inspector UI for live updates.
#[derive(Debug, Serialize)]
pub struct InspectorPayload {
    /// Display filename.
    pub filename: String,
    /// Full semantic byte-span tree, diagnostics, and sanitizer diff.
    pub report: InspectionReport,
    /// Starting offset of `slice_bytes`.
    pub slice_offset: usize,
    /// Windowed byte slice for rendering the 16-byte Hex + ASCII view.
    pub slice_bytes: Vec<u8>,
    /// Full hex string when the buffer is small enough for in-memory playground editing (<= 64 KB).
    pub editable_hex: Option<String>,
    /// Extracted structured draft when the buffer is a parseable `.TC` file.
    pub draft: Option<TcDraftSpec>,
}

/// Windowed hex slice payload for `GET /sessions/{id}/inspector/slice`.
#[derive(Debug, Serialize)]
pub struct HexSlicePayload {
    /// Starting byte offset.
    pub offset: usize,
    /// Total file size in bytes.
    pub total_len: usize,
    /// Slice bytes.
    pub bytes: Vec<u8>,
}

#[derive(Debug, FromRow)]
struct SessionSummaryRow {
    id: i64,
    title: String,
    original_filename: String,
    source_format: String,
    frame_count: i64,
}

#[derive(Debug, FromRow)]
struct SessionBlobRow {
    title: String,
    original_filename: String,
    source_format: String,
    raw_blob_id: i64,
}

#[derive(Debug, FromRow)]
struct BlobShaRow {
    sha256: String,
}

#[derive(Debug, Serialize)]
struct SidebarSessionItem {
    id: i64,
    title: String,
    filename: String,
    source_format: String,
    frame_count: i64,
}

/// Renders the standalone Binary File Inspector & Playground (`GET /inspector`).
///
/// # Errors
///
/// Returns a [`laravel::Error`] if database lookup or template rendering fails.
pub async fn inspector_index() -> laravel::Result<View> {
    let sessions = list_sidebar_sessions().await?;
    let draft = TcDraftSpec::starter_valid();
    let bytes = build_tc_draft(&draft);
    let payload =
        build_inspector_payload("draft_lsx9.tc", &bytes, 0, DEFAULT_SLICE_LEN, Some(draft));
    let payload_json = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_owned());

    Ok(view(
        "veda::inspector.index",
        data! {
            sessions => sessions,
            active_session_id => Option::<i64>::None,
            active_format => "raw",
            back_to_charts_url => "/",
            initial_payload_json => payload_json,
        },
    ))
}

/// Renders the per-session Binary File Inspector (`GET /sessions/{id}/inspector`).
///
/// # Errors
///
/// Returns `404` if the session does not exist or a [`laravel::Error`] on failure.
pub async fn session_inspector(
    RoutePath(id): RoutePath<i64>,
    Query(query): Query<InspectorQuery>,
) -> laravel::Result<View> {
    let sessions = list_sidebar_sessions().await?;
    let (filename, active_format, bytes) = load_session_binary(id, query.format.as_deref()).await?;
    let offset = query.offset.unwrap_or(0);
    let len = query
        .len
        .unwrap_or(DEFAULT_SLICE_LEN)
        .clamp(16, MAX_SLICE_LEN);
    let draft = extract_tc_draft(&bytes).ok();
    let payload = build_inspector_payload(&filename, &bytes, offset, len, draft);
    let payload_json = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_owned());

    Ok(view(
        "veda::inspector.index",
        data! {
            sessions => sessions,
            active_session_id => Some(id),
            active_format => active_format,
            back_to_charts_url => format!("/sessions/{id}"),
            initial_payload_json => payload_json,
        },
    ))
}

/// Returns a windowed byte slice for large session files (`GET /sessions/{id}/inspector/slice`).
///
/// # Errors
///
/// Returns `404` if the session does not exist or a [`laravel::Error`] on failure.
pub async fn session_inspector_slice(
    RoutePath(id): RoutePath<i64>,
    Query(query): Query<InspectorQuery>,
) -> laravel::Result<Response> {
    let (_, _, bytes) = load_session_binary(id, query.format.as_deref()).await?;
    let total_len = bytes.len();
    let offset = query.offset.unwrap_or(0).min(total_len);
    let len = query
        .len
        .unwrap_or(DEFAULT_SLICE_LEN)
        .clamp(16, MAX_SLICE_LEN);
    let end = offset.saturating_add(len).min(total_len);
    let payload = HexSlicePayload {
        offset,
        total_len,
        bytes: bytes[offset..end].to_vec(),
    };
    Ok(Json(payload).into_response())
}

/// Returns a built-in playground draft (`GET /inspector/preset/{name}`).
pub async fn inspector_preset(RoutePath(name): RoutePath<String>) -> Response {
    let (filename, draft, bytes) = match name.as_str() {
        "pii" => {
            let d = TcDraftSpec::starter_pii_demo();
            let b = build_tc_draft(&d);
            ("unsanitized_pii_demo.tc", Some(d), b)
        }
        "corrupt" => {
            let d = TcDraftSpec::starter_valid();
            let mut b = build_tc_draft(&d);
            // Introduce two educational errors with one-click quick-fixes:
            // 1. Corrupt string-table block type at 0x36 (0x34 + 2)
            if b.len() > 0x37 {
                b[0x36] = 0xFF;
            }
            // 2. Put an unsanitized serial at 0x24
            if b.len() >= 0x34 {
                b[0x24..0x34].copy_from_slice(b"9891400999888777");
            }
            ("corrupt_block_demo.tc", Some(d), b)
        }
        "mdf4" => {
            let d = TcDraftSpec::starter_valid();
            let b = build_mdf4_draft(&d).unwrap_or_default();
            ("draft_export.mf4", Some(d), b)
        }
        _ => {
            let d = TcDraftSpec::starter_valid();
            let b = build_tc_draft(&d);
            ("draft_lsx9.tc", Some(d), b)
        }
    };
    let payload = build_inspector_payload(filename, &bytes, 0, DEFAULT_SLICE_LEN, draft);
    Json(payload).into_response()
}

/// Inspects an in-memory hex buffer (`POST /inspector/inspect`).
pub async fn inspector_inspect(Json(req): Json<InspectRequest>) -> Response {
    let Ok(bytes) = decode_hex_bytes(&req.hex_bytes) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Invalid hex byte input." })),
        )
            .into_response();
    };
    if bytes.len() > MAX_BLOB_BYTES {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(serde_json::json!({ "error": "Input exceeds maximum inspectable size." })),
        )
            .into_response();
    }
    let filename = req.filename.unwrap_or_else(|| "scratchpad.bin".to_owned());
    let offset = req.offset.unwrap_or(0);
    let len = req
        .len
        .unwrap_or(DEFAULT_SLICE_LEN)
        .clamp(16, MAX_SLICE_LEN);
    let draft = extract_tc_draft(&bytes).ok();
    let payload = build_inspector_payload(&filename, &bytes, offset, len, draft);
    Json(payload).into_response()
}

/// Builds a `.TC` or `.MF4` binary from a [`TcDraftSpec`] (`POST /inspector/build`).
pub async fn inspector_build(Json(req): Json<BuildRequest>) -> Response {
    let want_mdf4 = req
        .format
        .as_deref()
        .is_some_and(|f| f.eq_ignore_ascii_case("mf4"));

    let (filename, bytes) = if want_mdf4 {
        match build_mdf4_draft(&req.draft) {
            Ok(b) => ("veda_draft.mf4".to_owned(), b),
            Err(err) => {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(serde_json::json!({ "error": err.to_string() })),
                )
                    .into_response();
            }
        }
    } else {
        ("veda_draft.tc".to_owned(), build_tc_draft(&req.draft))
    };

    if req.download.unwrap_or(false) {
        let mut resp = bytes.into_response();
        let headers = resp.headers_mut();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        );
        if let Ok(disp) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")) {
            headers.insert(header::CONTENT_DISPOSITION, disp);
        }
        return resp;
    }

    let payload = build_inspector_payload(&filename, &bytes, 0, DEFAULT_SLICE_LEN, Some(req.draft));
    Json(payload).into_response()
}

fn build_inspector_payload(
    filename: &str,
    bytes: &[u8],
    offset: usize,
    len: usize,
    draft: Option<TcDraftSpec>,
) -> InspectorPayload {
    let report = inspect_binary(bytes);
    let clamped_offset = offset.min(bytes.len());
    let end = clamped_offset.saturating_add(len).min(bytes.len());
    let editable_hex = (bytes.len() <= 65_536).then(|| encode_hex_compact(bytes));
    InspectorPayload {
        filename: filename.to_owned(),
        report,
        slice_offset: clamped_offset,
        slice_bytes: bytes[clamped_offset..end].to_vec(),
        editable_hex,
        draft,
    }
}

async fn list_sidebar_sessions() -> laravel::Result<Vec<SidebarSessionItem>> {
    let rows = db::table("diagnostic_sessions")
        .select([
            "id",
            "title",
            "original_filename",
            "source_format",
            "frame_count",
        ])
        .order_by(col("id").desc())
        .limit(20)
        .get::<SessionSummaryRow>()
        .await?;

    Ok(rows
        .into_iter()
        .map(|r| SidebarSessionItem {
            id: r.id,
            title: r.title,
            filename: r.original_filename,
            source_format: r.source_format,
            frame_count: r.frame_count,
        })
        .collect())
}

async fn load_session_binary(
    id: i64,
    format: Option<&str>,
) -> laravel::Result<(String, &'static str, Vec<u8>)> {
    let row = db::table("diagnostic_sessions")
        .select(["title", "original_filename", "source_format", "raw_blob_id"])
        .filter(col("id").eq(id))
        .first::<SessionBlobRow>()
        .await?
        .or_abort(404)?;

    let blob = db::table("telemetry_blobs")
        .select(["sha256"])
        .filter(col("id").eq(row.raw_blob_id))
        .first::<BlobShaRow>()
        .await?
        .or_abort(404)?;

    let raw_bytes = BlobStore::from_env().get(&blob.sha256)?;
    if format.is_some_and(|f| f.eq_ignore_ascii_case("mf4")) {
        let session = if row.source_format.eq_ignore_ascii_case("csv") {
            parse_csv(Cursor::new(&raw_bytes))?
        } else {
            parse_tc(&raw_bytes)?
        };
        let mdf4 = export_mdf4(&session)?;
        let stem = row
            .original_filename
            .rsplit_once('.')
            .map_or(row.title.as_str(), |(s, _)| s);
        return Ok((format!("{stem}.mf4"), "mf4", mdf4));
    }

    Ok((row.original_filename, "raw", raw_bytes))
}

fn decode_hex_bytes(input: &str) -> Result<Vec<u8>, ()> {
    let mut nibbles = Vec::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_whitespace() || b == b',' {
            continue;
        }
        let val = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ => return Err(()),
        };
        nibbles.push(val);
    }
    if !nibbles.len().is_multiple_of(2) {
        return Err(());
    }
    let mut out = Vec::with_capacity(nibbles.len() / 2);
    for &[hi, lo] in nibbles.as_chunks::<2>().0 {
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn encode_hex_compact(bytes: &[u8]) -> String {
    use core::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        let _ = write!(&mut out, "{b:02X}");
    }
    out
}
