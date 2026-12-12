//! Hypermedia HTTP handlers for VEDA vehicles, uploads, sessions, and exports.
//!
//! Every browser route returns rendered HTML views or redirects (redirect-after-POST),
//! keeping the UI strictly hypermedia-driven with no general-purpose JSON CRUD API.

use std::io::Cursor;

use laravel::axum::extract::Path as RoutePath;
use laravel::axum::http::{HeaderValue, StatusCode, header};
use laravel::db::{self, FromRow, Values, col};
use laravel::http::{IntoResponse, Response, UploadedFile};
use laravel::prelude::*;
use laravel::view::View;
use serde::Serialize;
use veda_core::{
    FrameIndex, Session, SessionAnalysis, analyze_session, export_csv_string, export_json_string,
    export_mdf4, parse_csv, parse_tc,
};

use crate::blobs::{BlobStore, MAX_BLOB_BYTES};

#[derive(Debug, FromRow)]
struct VehicleRow {
    id: i64,
    name: String,
    make: Option<String>,
    model: Option<String>,
    year: Option<i64>,
    protocol: String,
}

#[derive(Debug, Serialize)]
struct VehicleView {
    id: i64,
    name: String,
    summary: String,
    protocol: String,
}

#[derive(Debug, FromRow)]
struct SessionListRow {
    id: i64,
    title: String,
    original_filename: String,
    source_format: String,
    frame_count: i64,
    channel_count: i64,
    duration_ms: i64,
}

#[derive(Debug, Serialize)]
struct SessionListView {
    id: i64,
    title: String,
    original_filename: String,
    source_format: String,
    frame_count: i64,
    channel_count: i64,
    duration_label: String,
}

#[derive(Debug, FromRow)]
struct SessionDetailRow {
    id: i64,
    title: String,
    original_filename: String,
    source_format: String,
    frame_count: i64,
    channel_count: i64,
    duration_ms: i64,
    raw_blob_id: i64,
    normalized_blob_id: i64,
    analysis_blob_id: i64,
}

#[derive(Debug, FromRow)]
struct BlobRow {
    id: i64,
    sha256: String,
}

#[derive(Debug, Serialize)]
struct SessionDetailView {
    id: i64,
    title: String,
    original_filename: String,
    source_format: String,
    frame_count: i64,
    channel_count: i64,
    duration_label: String,
    raw_sha256: String,
    normalized_sha256: String,
}

#[derive(Debug, Serialize)]
struct TrimBinView {
    label: String,
    sample_count: usize,
    mean_stft: String,
    mean_ltft: String,
    mean_total: String,
}

#[laravel::input]
struct CreateVehicleInput {
    name: Option<String>,
    make: Option<String>,
    model: Option<String>,
    year: Option<String>,
    protocol: Option<String>,
    notes: Option<String>,
}

/// Validated multipart upload payload for creating a diagnostic session.
#[laravel::input]
#[validate(anyone)]
#[derive(Debug)]
pub struct UploadSessionInput {
    title: Option<String>,
    vehicle_id: Option<String>,
    recording: Option<UploadedFile>,
}

/// Health check endpoint for container orchestration.
pub async fn health() -> &'static str {
    "ok"
}

/// Versioned Data API health check (`GET /api/v1/health`).
pub async fn api_v1_health() -> Response {
    let body = serde_json::json!({
        "status": "ok",
        "version": veda_core::version(),
    });
    json_response(StatusCode::OK, &body)
}

/// Versioned Data API ingestion endpoint (`POST /api/v1/sessions`).
///
/// # Errors
///
/// Returns a [`laravel::Error`] if database or blob storage writes fail.
pub async fn api_v1_sessions_store(
    Valid(form): Valid<UploadSessionInput>,
) -> laravel::Result<Response> {
    match ingest_session_upload(form).await? {
        Ok(created) => Ok(json_response(StatusCode::CREATED, &created)),
        Err(message) => Ok(json_response(
            StatusCode::UNPROCESSABLE_ENTITY,
            &serde_json::json!({ "error": message }),
        )),
    }
}

/// Versioned Data API deterministic analysis endpoint (`GET /api/v1/sessions/{id}/analysis`).
///
/// # Errors
///
/// Returns `404` if the session does not exist or a [`laravel::Error`] on I/O failure.
pub async fn api_v1_sessions_analysis(RoutePath(id): RoutePath<i64>) -> laravel::Result<Response> {
    let row = db::table("diagnostic_sessions")
        .select([
            "id",
            "title",
            "original_filename",
            "source_format",
            "frame_count",
            "channel_count",
            "duration_ms",
            "raw_blob_id",
            "normalized_blob_id",
            "analysis_blob_id",
        ])
        .filter(col("id").eq(id))
        .first::<SessionDetailRow>()
        .await?
        .or_abort(404)?;

    let analysis_sha256 = lookup_blob_sha256(row.analysis_blob_id).await?;
    let analysis_bytes = BlobStore::from_env().get(&analysis_sha256)?;
    let mut response = Response::new(laravel::axum::body::Body::from(analysis_bytes));
    let _ = response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    Ok(response)
}

#[derive(Debug, Serialize)]
struct IngestedSession {
    id: i64,
    title: String,
    source_format: String,
    frame_count: i64,
    channel_count: i64,
    raw_sha256: String,
    normalized_sha256: String,
    analysis_sha256: String,
}

fn json_response<T: Serialize>(status: StatusCode, payload: &T) -> Response {
    let bytes = serde_json::to_vec(payload).unwrap_or_else(|_| b"{}".to_vec());
    let mut response = Response::new(laravel::axum::body::Body::from(bytes));
    *response.status_mut() = status;
    let _ = response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    response
}

/// Renders the diagnostic session library home page.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying sessions fails.
pub async fn home() -> laravel::Result<View> {
    let rows = db::table("diagnostic_sessions")
        .select([
            "id",
            "title",
            "original_filename",
            "source_format",
            "frame_count",
            "channel_count",
            "duration_ms",
        ])
        .order_by(col("id").desc())
        .get::<SessionListRow>()
        .await?;

    let sessions: Vec<SessionListView> = rows
        .into_iter()
        .map(|r| SessionListView {
            id: r.id,
            title: r.title,
            original_filename: r.original_filename,
            source_format: r.source_format.to_ascii_uppercase(),
            frame_count: r.frame_count,
            channel_count: r.channel_count,
            duration_label: format_duration_ms(r.duration_ms),
        })
        .collect();

    Ok(view("veda::home", data! { sessions => sessions }))
}

/// Renders the vehicle garage list and create form.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying vehicles fails.
pub async fn vehicles_index() -> laravel::Result<View> {
    let vehicles = load_vehicle_views().await?;
    Ok(view(
        "veda::vehicles.index",
        data! { vehicles => vehicles, error => Option::<String>::None },
    ))
}

/// Stores a new vehicle and redirects back to `/vehicles`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if parsing or database insert fails.
pub async fn vehicles_store(request: Request) -> laravel::Result<Response> {
    let form = request.parse::<CreateVehicleInput>()?;
    let name = form.name.unwrap_or_default().trim().to_owned();
    if name.is_empty() || name.len() > 120 {
        let vehicles = load_vehicle_views().await?;
        let rendered = view(
            "veda::vehicles.index",
            data! {
                vehicles => vehicles,
                error => Some("Vehicle name is required (1 to 120 characters).".to_owned()),
            },
        );
        return Ok((StatusCode::UNPROCESSABLE_ENTITY, rendered).into_response());
    }

    let protocol = match form.protocol.as_deref().map(str::trim) {
        Some("obd1" | "oem" | "analog") => form.protocol.unwrap_or_else(|| "obd2".to_owned()),
        _ => "obd2".to_owned(),
    };
    let year: Option<i64> = form
        .year
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|&y| (1950..=2035).contains(&y));

    let now = current_timestamp_string();
    let values = Values::new()
        .set("name", name)
        .set("make", trim_opt(form.make))
        .set("model", trim_opt(form.model))
        .set("year", year)
        .set("protocol", protocol)
        .set("notes", trim_opt(form.notes))
        .set("created_at", now.clone())
        .set("updated_at", now);

    let _id = db::table("vehicles").insert_get_id(values, "id").await?;
    Ok(Redirect::to("/vehicles").into_response())
}

/// Renders the `.TC` / `.CSV` recording upload form.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying vehicles fails.
pub async fn sessions_new() -> laravel::Result<View> {
    let vehicles = load_vehicle_views().await?;
    Ok(view(
        "veda::sessions.new",
        data! { vehicles => vehicles, error => Option::<String>::None },
    ))
}

/// Imports an uploaded `.TC` or `.CSV` recording into content-addressed blob storage
/// and redirects to its session detail page.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if database writes or I/O fail.
pub async fn sessions_store(Valid(form): Valid<UploadSessionInput>) -> laravel::Result<Response> {
    match ingest_session_upload(form).await? {
        Ok(created) => Ok(Redirect::to(format!("/sessions/{}", created.id)).into_response()),
        Err(message) => render_upload_error(&message).await,
    }
}

async fn ingest_session_upload(
    form: UploadSessionInput,
) -> laravel::Result<Result<IngestedSession, String>> {
    let Some(upload) = form.recording else {
        return Ok(Err("Please select a .TC or .CSV recording file.".to_owned()));
    };

    let filename = sanitize_filename(upload.client_name());
    let raw_bytes = upload.bytes().await?;
    if raw_bytes.is_empty() {
        return Ok(Err("Uploaded file is empty.".to_owned()));
    }
    if raw_bytes.len() > MAX_BLOB_BYTES {
        return Ok(Err(
            "Uploaded recording exceeds the 128 MiB limit.".to_owned()
        ));
    }

    let (source_format, session) = match parse_uploaded_session(&filename, &raw_bytes) {
        Ok(parsed) => parsed,
        Err(msg) => return Ok(Err(msg)),
    };

    let analysis = analyze_session(&session);
    let analysis_json = serde_json::to_string(&analysis)?;
    let normalized_json = export_json_string(&session)?;

    let store = BlobStore::from_env();
    let raw_blob = store.put(&raw_bytes)?;
    let norm_blob = store.put(normalized_json.as_bytes())?;
    let analysis_blob = store.put(analysis_json.as_bytes())?;

    let raw_blob_id = upsert_blob_record(
        &raw_blob.sha256,
        raw_blob.byte_size,
        &raw_blob.relative_path,
    )
    .await?;
    let normalized_blob_id = upsert_blob_record(
        &norm_blob.sha256,
        norm_blob.byte_size,
        &norm_blob.relative_path,
    )
    .await?;
    let analysis_blob_id = upsert_blob_record(
        &analysis_blob.sha256,
        analysis_blob.byte_size,
        &analysis_blob.relative_path,
    )
    .await?;

    let title = form
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| filename.clone(), ToOwned::to_owned);
    let vehicle_id: Option<i64> = form
        .vehicle_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<i64>().ok());

    let frame_count = i64::try_from(session.frame_count()).unwrap_or(0);
    let channel_count = i64::try_from(session.channels().len()).unwrap_or(0);
    let duration_ms = session
        .frame_count()
        .checked_sub(1)
        .and_then(|last| session.timestamp_ms(FrameIndex::new(last)))
        .map_or(0_i64, i64::from);

    let now = current_timestamp_string();
    let values = Values::new()
        .set("vehicle_id", vehicle_id)
        .set("title", title.clone())
        .set("original_filename", filename)
        .set("source_format", source_format)
        .set("protocol", "obd2")
        .set("frame_count", frame_count)
        .set("channel_count", channel_count)
        .set("duration_ms", duration_ms)
        .set("raw_blob_id", raw_blob_id)
        .set("normalized_blob_id", normalized_blob_id)
        .set("analysis_blob_id", analysis_blob_id)
        .set("created_at", now.clone())
        .set("updated_at", now);

    let session_id = db::table("diagnostic_sessions")
        .insert_get_id(values, "id")
        .await?;

    Ok(Ok(IngestedSession {
        id: session_id,
        title,
        source_format: source_format.to_owned(),
        frame_count,
        channel_count,
        raw_sha256: raw_blob.sha256,
        normalized_sha256: norm_blob.sha256,
        analysis_sha256: analysis_blob.sha256,
    }))
}

/// Renders a single diagnostic session with deterministic analysis and SHA-256 blob hashes.
///
/// # Errors
///
/// Returns `404` if the session does not exist or a [`laravel::Error`] on query failure.
pub async fn sessions_show(RoutePath(id): RoutePath<i64>) -> laravel::Result<View> {
    let row = db::table("diagnostic_sessions")
        .select([
            "id",
            "title",
            "original_filename",
            "source_format",
            "frame_count",
            "channel_count",
            "duration_ms",
            "raw_blob_id",
            "normalized_blob_id",
            "analysis_blob_id",
        ])
        .filter(col("id").eq(id))
        .first::<SessionDetailRow>()
        .await?
        .or_abort(404)?;

    let raw_sha256 = lookup_blob_sha256(row.raw_blob_id).await?;
    let normalized_sha256 = lookup_blob_sha256(row.normalized_blob_id).await?;
    let analysis_sha256 = lookup_blob_sha256(row.analysis_blob_id).await?;
    let analysis_bytes = BlobStore::from_env().get(&analysis_sha256)?;
    let analysis: SessionAnalysis = serde_json::from_slice(&analysis_bytes)?;

    let session_view = SessionDetailView {
        id: row.id,
        title: row.title,
        original_filename: row.original_filename,
        source_format: row.source_format.to_ascii_uppercase(),
        frame_count: row.frame_count,
        channel_count: row.channel_count,
        duration_label: format_duration_ms(row.duration_ms),
        raw_sha256,
        normalized_sha256,
    };

    let koeo_map_baro = analysis.koeo_map_baro.as_ref().map(|p| {
        format!(
            "MAP {:.1} kPa vs Baro {:.1} kPa (delta {:.1} kPa, n={})",
            p.primary_mean, p.reference_mean, p.abs_delta, p.sample_count
        )
    });
    let boost_peak = analysis
        .boost_peak
        .as_ref()
        .map(|p| format!("{:.1} kPa at frame {}", p.value, p.frame.as_usize()));
    let frp_peak = analysis
        .frp_peak
        .as_ref()
        .map(|p| format!("{:.0} kPa at frame {}", p.value, p.frame.as_usize()));
    let evap_summary = analysis.evap_correlation.as_ref().and_then(|ev| {
        ev.purge_off_mean_total
            .map(|off| format!("{off:+.1}% (n={})", ev.purge_off_samples))
    });

    let airflow_bins: Vec<TrimBinView> = analysis
        .trim_by_airflow
        .iter()
        .map(|b| TrimBinView {
            label: b.label.to_string(),
            sample_count: b.sample_count,
            mean_stft: format!("{:+.1}%", b.mean_stft),
            mean_ltft: format!("{:+.1}%", b.mean_ltft),
            mean_total: format!("{:+.1}%", b.mean_total),
        })
        .collect();

    Ok(view(
        "veda::sessions.show",
        data! {
            session => session_view,
            analysis => analysis,
            koeo_map_baro => koeo_map_baro,
            boost_peak => boost_peak,
            frp_peak => frp_peak,
            evap_summary => evap_summary,
            airflow_bins => airflow_bins,
        },
    ))
}

/// Exports a stored diagnostic session in an open standard format (`csv`, `json`, or `mf4`).
///
/// # Errors
///
/// Returns `404` if the session or format is unknown, or a [`laravel::Error`] on failure.
pub async fn sessions_export(
    RoutePath((id, format)): RoutePath<(i64, String)>,
) -> laravel::Result<Response> {
    let row = db::table("diagnostic_sessions")
        .select([
            "id",
            "title",
            "original_filename",
            "source_format",
            "frame_count",
            "channel_count",
            "duration_ms",
            "raw_blob_id",
            "normalized_blob_id",
            "analysis_blob_id",
        ])
        .filter(col("id").eq(id))
        .first::<SessionDetailRow>()
        .await?
        .or_abort(404)?;

    let raw_sha256 = lookup_blob_sha256(row.raw_blob_id).await?;
    let raw_bytes = BlobStore::from_env().get(&raw_sha256)?;
    let session: Session = if row.source_format.eq_ignore_ascii_case("csv") {
        parse_csv(Cursor::new(&raw_bytes))?
    } else {
        parse_tc(&raw_bytes)?
    };

    let (content_type, ext, payload): (&str, &str, Vec<u8>) =
        match format.to_ascii_lowercase().as_str() {
            "csv" => (
                "text/csv; charset=utf-8",
                "csv",
                export_csv_string(&session)?.into_bytes(),
            ),
            "json" => (
                "application/json; charset=utf-8",
                "json",
                export_json_string(&session)?.into_bytes(),
            ),
            "mf4" => ("application/octet-stream", "mf4", export_mdf4(&session)?),
            _ => return Err(laravel::abort(404)),
        };

    let disposition = format!("attachment; filename=\"veda-session-{id}.{ext}\"");
    let mut response = Response::new(laravel::axum::body::Body::from(payload));
    if let Ok(ct) = HeaderValue::from_str(content_type) {
        let _ = response.headers_mut().insert(header::CONTENT_TYPE, ct);
    }
    if let Ok(cd) = HeaderValue::from_str(&disposition) {
        let _ = response
            .headers_mut()
            .insert(header::CONTENT_DISPOSITION, cd);
    }
    Ok(response)
}

async fn load_vehicle_views() -> laravel::Result<Vec<VehicleView>> {
    let rows = db::table("vehicles")
        .select(["id", "name", "make", "model", "year", "protocol"])
        .order_by(col("id").desc())
        .get::<VehicleRow>()
        .await?;

    Ok(rows
        .into_iter()
        .map(|r| {
            let mut parts = Vec::new();
            if let Some(y) = r.year {
                parts.push(y.to_string());
            }
            if let Some(mk) = r.make {
                parts.push(mk);
            }
            if let Some(md) = r.model {
                parts.push(md);
            }
            let summary = if parts.is_empty() {
                "-".to_owned()
            } else {
                parts.join(" ")
            };
            VehicleView {
                id: r.id,
                name: r.name,
                summary,
                protocol: r.protocol.to_ascii_uppercase(),
            }
        })
        .collect())
}

async fn upsert_blob_record(
    sha256: &str,
    byte_size: u64,
    storage_path: &str,
) -> laravel::Result<i64> {
    if let Some(existing) = db::table("telemetry_blobs")
        .select(["id", "sha256"])
        .filter(col("sha256").eq(sha256))
        .first::<BlobRow>()
        .await?
    {
        return Ok(existing.id);
    }

    let now = current_timestamp_string();
    let values = Values::new()
        .set("sha256", sha256)
        .set("byte_size", i64::try_from(byte_size).unwrap_or(i64::MAX))
        .set("storage_path", storage_path)
        .set("created_at", now.clone())
        .set("updated_at", now);

    db::table("telemetry_blobs")
        .insert_get_id(values, "id")
        .await
}

async fn lookup_blob_sha256(blob_id: i64) -> laravel::Result<String> {
    let row = db::table("telemetry_blobs")
        .select(["id", "sha256"])
        .filter(col("id").eq(blob_id))
        .first::<BlobRow>()
        .await?
        .or_abort(404)?;
    Ok(row.sha256)
}

async fn render_upload_error(message: &str) -> laravel::Result<Response> {
    let vehicles = load_vehicle_views().await?;
    let rendered = view(
        "veda::sessions.new",
        data! { vehicles => vehicles, error => Some(message.to_owned()) },
    );
    Ok((StatusCode::UNPROCESSABLE_ENTITY, rendered).into_response())
}

fn parse_uploaded_session(
    filename: &str,
    raw_bytes: &[u8],
) -> Result<(&'static str, Session), String> {
    let is_csv = filename
        .rsplit('.')
        .next()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("csv"));
    if is_csv {
        parse_csv(Cursor::new(raw_bytes))
            .map(|s| ("csv", s))
            .map_err(|err| format!("Could not parse CSV recording: {err}"))
    } else {
        parse_tc(raw_bytes)
            .map(|s| ("tc", s))
            .map_err(|err| format!("Could not parse .TC recording: {err}"))
    }
}

fn trim_opt(raw: Option<String>) -> Option<String> {
    raw.and_then(|s| {
        let t = s.trim();
        if t.is_empty() {
            None
        } else {
            Some(t.to_owned())
        }
    })
}

fn sanitize_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("recording.tc");
    let clean: String = base.chars().filter(|c| !c.is_control()).take(120).collect();
    if clean.is_empty() {
        "recording.tc".to_owned()
    } else {
        clean
    }
}

fn format_duration_ms(ms: i64) -> String {
    let total_secs = u64::try_from(ms.max(0)).unwrap_or(0) / 1_000;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{mins}:{secs:02}")
}

fn current_timestamp_string() -> String {
    laravel::now().to_string()
}
