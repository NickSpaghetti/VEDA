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
use veda_core::dtc::{SyntheticFaultKind, synthesize_fault_draft};
use veda_core::inspect::{
    InspectionReport, TcDraftSpec, build_mdf4_draft, build_tc_draft, extract_tc_draft,
    inspect_binary,
};
use veda_core::{SourceFormat, export_mdf4, parse_csv, parse_tc};

use crate::blobs::{BlobStore, MAX_BLOB_BYTES};
use crate::routes::{views, web};
use crate::schema::{diagnostic_sessions, telemetry_blobs};

const DEFAULT_SLICE_LEN: usize = 4096;
const MAX_SLICE_LEN: usize = 16_384;

/// Active binary view or build format in the Inspector.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InspectorFormat {
    /// Raw original uploaded recording bytes.
    #[default]
    Raw,
    /// ASAM MDF4 binary container (`.mf4`).
    Mf4,
    /// `.TC` binary container (`.tc`).
    Tc,
}

impl InspectorFormat {
    /// Canonical wire string (`"raw"`, `"mf4"`, or `"tc"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::Mf4 => "mf4",
            Self::Tc => "tc",
        }
    }

    /// Parses a wire string into an [`InspectorFormat`].
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "raw" => Some(Self::Raw),
            "mf4" | "mdf4" => Some(Self::Mf4),
            "tc" => Some(Self::Tc),
            _ => None,
        }
    }
}

/// Built-in Binary Inspector playground preset names.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InspectorPreset {
    /// Starter valid `.TC` draft.
    #[default]
    Starter,
    /// Unsanitized `.TC` draft demonstrating PII warnings and Quick-Fix patches.
    Pii,
    /// Corrupt `.TC` draft demonstrating structural Quick-Fix patches.
    Corrupt,
    /// Starter ASAM MDF4 `.mf4` export draft.
    Mdf4,
}

impl InspectorPreset {
    /// Parses a route preset parameter into an [`InspectorPreset`].
    #[must_use]
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "pii" => Self::Pii,
            "corrupt" => Self::Corrupt,
            "mdf4" | "mf4" => Self::Mdf4,
            _ => Self::Starter,
        }
    }
}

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

/// Request payload for `POST /inspector/open-in-workbench`.
#[derive(Debug, Deserialize)]
pub struct OpenInWorkbenchRequest {
    /// Structured `.TC` draft to ingest into the session library.
    pub draft: TcDraftSpec,
    /// Optional DTC code to pre-filter in the workbench URL (`?dtc=P0171`).
    pub dtc_code: Option<String>,
    /// Optional session display title.
    pub title: Option<String>,
}

/// Option item for the "Synthesize Fault Draft" selector in `/inspector`.
#[derive(Debug, Clone, Serialize)]
pub struct SyntheticFaultOption {
    /// Canonical DTC code (`"P0171"`).
    pub code: &'static str,
    /// Plain-language selector label.
    pub label: &'static str,
}

fn synthetic_fault_options() -> Vec<SyntheticFaultOption> {
    SyntheticFaultKind::ALL
        .iter()
        .map(|k| SyntheticFaultOption {
            code: k.dtc_code(),
            label: k.label(),
        })
        .collect()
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
    public_id: String,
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
    id: String,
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
        views::INSPECTOR_INDEX,
        data! {
            sessions => sessions,
            active_session_id => Option::<String>::None,
            active_format => InspectorFormat::Raw.as_str(),
            back_to_charts_url => web::HOME,
            initial_payload_json => payload_json,
            synthetic_faults => synthetic_fault_options(),
        },
    ))
}

/// Renders the per-session Binary File Inspector (`GET /sessions/{id}/inspector`).
///
/// # Errors
///
/// Returns `404` if the session does not exist or a [`laravel::Error`] on failure.
pub async fn session_inspector(
    RoutePath(id): RoutePath<String>,
    Query(query): Query<InspectorQuery>,
) -> laravel::Result<View> {
    let sessions = list_sidebar_sessions().await?;
    let (filename, active_format, bytes) =
        load_session_binary(&id, query.format.as_deref()).await?;
    let offset = query.offset.unwrap_or(0);
    let len = query
        .len
        .unwrap_or(DEFAULT_SLICE_LEN)
        .clamp(16, MAX_SLICE_LEN);
    let draft = extract_tc_draft(&bytes).ok();
    let payload = build_inspector_payload(&filename, &bytes, offset, len, draft);
    let payload_json = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_owned());

    Ok(view(
        views::INSPECTOR_INDEX,
        data! {
            sessions => sessions,
            active_session_id => Some(id.clone()),
            active_format => active_format.as_str(),
            back_to_charts_url => web::session_url(&id),
            initial_payload_json => payload_json,
            synthetic_faults => synthetic_fault_options(),
        },
    ))
}

/// Returns a windowed byte slice for large session files (`GET /sessions/{id}/inspector/slice`).
///
/// # Errors
///
/// Returns `404` if the session does not exist or a [`laravel::Error`] on failure.
pub async fn session_inspector_slice(
    RoutePath(id): RoutePath<String>,
    Query(query): Query<InspectorQuery>,
) -> laravel::Result<Response> {
    let (_, _, bytes) = load_session_binary(&id, query.format.as_deref()).await?;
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
    let (filename, draft, bytes) = match InspectorPreset::parse(&name) {
        InspectorPreset::Pii => {
            let d = TcDraftSpec::starter_pii_demo();
            let b = build_tc_draft(&d);
            ("unsanitized_pii_demo.tc", Some(d), b)
        }
        InspectorPreset::Corrupt => {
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
        InspectorPreset::Mdf4 => {
            let d = TcDraftSpec::starter_valid();
            let b = build_mdf4_draft(&d).unwrap_or_default();
            ("draft_export.mf4", Some(d), b)
        }
        InspectorPreset::Starter => {
            let d = TcDraftSpec::starter_valid();
            let b = build_tc_draft(&d);
            ("draft_lsx9.tc", Some(d), b)
        }
    };
    let payload = build_inspector_payload(filename, &bytes, 0, DEFAULT_SLICE_LEN, draft);
    Json(payload).into_response()
}

/// Generates a deterministic synthetic fault `.TC` draft (`GET /inspector/fault/{code}`).
pub async fn inspector_fault(RoutePath(code): RoutePath<String>) -> Response {
    let Some(kind) = SyntheticFaultKind::parse(&code) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Unknown synthetic fault template." })),
        )
            .into_response();
    };
    let draft = synthesize_fault_draft(kind);
    let bytes = build_tc_draft(&draft);
    let filename = format!("synthetic_{}.tc", kind.dtc_code().to_ascii_lowercase());
    let payload = build_inspector_payload(&filename, &bytes, 0, DEFAULT_SLICE_LEN, Some(draft));
    Json(payload).into_response()
}

/// Builds a `.TC` draft, ingests it into the session library, and returns a
/// redirect URL to open it directly in the Waveform Workbench (`POST /inspector/open-in-workbench`).
///
/// # Errors
///
/// Returns a [`laravel::Error`] if database writes or blob storage fail.
pub async fn inspector_open_in_workbench(
    Json(req): Json<OpenInWorkbenchRequest>,
) -> laravel::Result<Response> {
    let bytes = build_tc_draft(&req.draft);
    let clean_dtc = req
        .dtc_code
        .as_deref()
        .and_then(veda_core::dtc::parse_dtc)
        .map(|p| p.canonical);
    let filename = clean_dtc.as_deref().map_or_else(
        || "inspector_draft.tc".to_owned(),
        |c| format!("synthetic_{}.tc", c.to_ascii_lowercase()),
    );
    let title = req
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(
            || {
                clean_dtc.as_deref().map_or_else(
                    || "Inspector Draft".to_owned(),
                    |c| format!("Synthetic {c} Fault Recording"),
                )
            },
            ToOwned::to_owned,
        );

    match crate::handlers::ingest_raw_tc_session(&filename, &title, &bytes).await? {
        Ok(session_public_id) => {
            let mut redirect_url = web::session_url(&session_public_id);
            if let Some(code) = clean_dtc {
                use core::fmt::Write;
                let _ = write!(&mut redirect_url, "?dtc={code}");
            }
            Ok((
                StatusCode::CREATED,
                Json(serde_json::json!({
                    "session_id": session_public_id,
                    "redirect_url": redirect_url,
                })),
            )
                .into_response())
        }
        Err(msg) => Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({ "error": msg })),
        )
            .into_response()),
    }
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
    let want_mdf4 =
        req.format.as_deref().and_then(InspectorFormat::parse) == Some(InspectorFormat::Mf4);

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
    let rows = db::table(diagnostic_sessions::TABLE)
        .select([
            diagnostic_sessions::PUBLIC_ID,
            diagnostic_sessions::TITLE,
            diagnostic_sessions::ORIGINAL_FILENAME,
            diagnostic_sessions::SOURCE_FORMAT,
            diagnostic_sessions::FRAME_COUNT,
        ])
        .order_by(col(diagnostic_sessions::ID).desc())
        .limit(20)
        .get::<SessionSummaryRow>()
        .await?;

    Ok(rows
        .into_iter()
        .map(|r| SidebarSessionItem {
            id: r.public_id,
            title: r.title,
            filename: r.original_filename,
            source_format: r.source_format,
            frame_count: r.frame_count,
        })
        .collect())
}

async fn load_session_binary(
    public_id: &str,
    format: Option<&str>,
) -> laravel::Result<(String, InspectorFormat, Vec<u8>)> {
    let row = db::table(diagnostic_sessions::TABLE)
        .select([
            diagnostic_sessions::TITLE,
            diagnostic_sessions::ORIGINAL_FILENAME,
            diagnostic_sessions::SOURCE_FORMAT,
            diagnostic_sessions::RAW_BLOB_ID,
        ])
        .filter(col(diagnostic_sessions::PUBLIC_ID).eq(public_id))
        .first::<SessionBlobRow>()
        .await?
        .or_abort(404)?;

    let blob = db::table(telemetry_blobs::TABLE)
        .select([telemetry_blobs::SHA256])
        .filter(col(telemetry_blobs::ID).eq(row.raw_blob_id))
        .first::<BlobShaRow>()
        .await?
        .or_abort(404)?;

    let raw_bytes = BlobStore::from_env().get(&blob.sha256)?;
    if format.and_then(InspectorFormat::parse) == Some(InspectorFormat::Mf4) {
        let session = if SourceFormat::parse(&row.source_format) == Some(SourceFormat::Csv) {
            parse_csv(Cursor::new(&raw_bytes))?
        } else {
            parse_tc(&raw_bytes)?
        };
        let mdf4 = export_mdf4(&session)?;
        let stem = row
            .original_filename
            .rsplit_once('.')
            .map_or(row.title.as_str(), |(s, _)| s);
        return Ok((format!("{stem}.mf4"), InspectorFormat::Mf4, mdf4));
    }

    Ok((row.original_filename, InspectorFormat::Raw, raw_bytes))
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
