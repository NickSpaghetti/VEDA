//! Hypermedia HTTP handlers for VEDA vehicles, uploads, sessions, and exports.
//!
//! Every browser route returns rendered HTML views or redirects via redirect-after-POST,
//! keeping the UI strictly hypermedia-driven with no general-purpose JSON CRUD API.

use std::io::Cursor;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use laravel::axum::extract::{Path as RoutePath, Query};
use laravel::axum::http::{HeaderValue, StatusCode, header};
use laravel::db::{self, FromRow, Values, col};
use laravel::http::{IntoResponse, Response, UploadedFile};
use laravel::prelude::*;
use laravel::view::View;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use veda_core::{
    BinAxis, DiagnosticReport, EvidenceAnchor, ExportFormat, FindingCategory, FrameIndex,
    ReadingRegister, Session, SessionAnalysis, SourceFormat, Urgency, ValidationOptions,
    analyze_session, export_csv_string, export_json_string, export_mdf4, parse_csv, parse_tc,
    report_to_json, validate_report_json,
};

use crate::blobs::{BlobStore, MAX_BLOB_BYTES};
use crate::charts::{
    HighlightView, SeriesQuery, build_chart_series_with_profile, build_highlights,
    list_channel_summaries, select_trim_bins,
};
use crate::public_id;
use crate::realtime::{ReportPublishedEvent, publish_report_update, subscribe_report_updates};
use crate::routes::{env_keys, views, web};
use crate::schema::{diagnostic_reports, diagnostic_sessions, telemetry_blobs, vehicles};
use crate::settings::VinDecodeSource;

/// Active left-sidebar tab in the session workbench.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SidebarTab {
    /// Diagnostic findings and report overview.
    #[default]
    Report,
    /// Interactive channel selector and diagnostic presets.
    Channels,
    /// Two-channel X/Y scatter plot explorer.
    Scatter,
}

impl SidebarTab {
    /// Canonical wire string: `"report"`, `"channels"`, or `"scatter"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Report => "report",
            Self::Channels => "channels",
            Self::Scatter => "scatter",
        }
    }

    /// Parses a query parameter into a [`SidebarTab`].
    #[must_use]
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "channels" => Self::Channels,
            "scatter" => Self::Scatter,
            _ => Self::Report,
        }
    }
}

/// Persisted vehicle diagnostic protocol code stored in `vehicles.protocol`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VehicleProtocolCode {
    /// Standard OBD-II, the default protocol.
    #[default]
    Obd2,
    /// Pre-OBD-II blink / serial protocol.
    Obd1,
    /// Manufacturer-specific OEM protocol.
    Oem,
    /// Analog / standalone sensor capture.
    Analog,
}

impl VehicleProtocolCode {
    /// Canonical lowercase wire string stored in `vehicles.protocol`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Obd2 => "obd2",
            Self::Obd1 => "obd1",
            Self::Oem => "oem",
            Self::Analog => "analog",
        }
    }

    /// Parses a form protocol string into a [`VehicleProtocolCode`].
    #[must_use]
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "obd1" => Self::Obd1,
            "oem" => Self::Oem,
            "analog" => Self::Analog,
            _ => Self::Obd2,
        }
    }
}

const UPLOT_JS: &str = include_str!("../resources/static/uplot.min.js");
const UPLOT_CSS: &str = include_str!("../resources/static/uplot.min.css");
const HTMX_JS: &str = include_str!("../resources/static/htmx.min.js");

/// Query parameters for `GET /sessions/{id}/dtc` and `GET /reports/{token}/dtc`.
#[derive(Debug, Default, Deserialize)]
pub struct DtcQuery {
    /// Single 5-character OBD-II code such as `P0171` or 7-character UDS code such as `P0299-13`.
    pub code: Option<String>,
    /// Comma- or space-separated list of trouble codes such as `P0171,P0300`.
    pub codes: Option<String>,
}

/// Query parameters for `GET /dtc/suggest`.
#[derive(Debug, Default, Deserialize)]
pub struct DtcSuggestQuery {
    /// Code prefix or symptom keyword such as `P017`, `lean`, `boost`, or `misfire`.
    pub q: Option<String>,
}

/// Query parameters for `GET /guide/sensor`.
#[derive(Debug, Default, Deserialize)]
pub struct GuideSensorQuery {
    /// Channel ID or human-readable label such as `ltft` or `Long Term Fuel Trim`.
    pub channel: Option<String>,
}

/// Query parameters for `GET /sessions/{id}/bins`.
#[derive(Debug, Default, Deserialize)]
pub struct BinsQuery {
    /// Grouping axis: `airflow` by default, `map`, or `rpm`.
    pub by: Option<String>,
}

/// Query parameters for `GET /sessions/{id}/sidebar` and `GET /reports/{token}/sidebar`.
#[derive(Debug, Default, Deserialize)]
pub struct SidebarQuery {
    /// Sidebar tab: `report` by default, `channels`, or `scatter`.
    pub tab: Option<String>,
    /// Register mode: `plain` for Plain English or `technical` for Shop Tech.
    pub register: Option<String>,
}

#[derive(Debug, FromRow)]
struct VehicleRow {
    public_id: String,
    name: String,
    make: Option<String>,
    model: Option<String>,
    year: Option<i64>,
    protocol: String,
}

#[derive(Debug, Serialize)]
struct VehicleView {
    id: String,
    name: String,
    summary: String,
    protocol: String,
}

#[derive(Debug, FromRow)]
struct SessionListRow {
    public_id: String,
    title: String,
    original_filename: String,
    source_format: String,
    frame_count: i64,
    channel_count: i64,
    duration_ms: i64,
}

#[derive(Debug, Serialize)]
struct SessionListView {
    id: String,
    title: String,
    original_filename: String,
    source_format: String,
    frame_count: i64,
    channel_count: i64,
    duration_label: String,
}

#[derive(Debug, FromRow)]
pub(crate) struct SessionDetailRow {
    pub(crate) id: i64,
    pub(crate) public_id: String,
    pub(crate) vehicle_id: Option<i64>,
    pub(crate) build_profile_id: Option<i64>,
    pub(crate) title: String,
    pub(crate) original_filename: String,
    pub(crate) source_format: String,
    pub(crate) frame_count: i64,
    pub(crate) channel_count: i64,
    pub(crate) duration_ms: i64,
    pub(crate) raw_blob_id: i64,
    pub(crate) normalized_blob_id: i64,
    pub(crate) analysis_blob_id: i64,
}

#[derive(Debug, FromRow)]
struct BlobRow {
    id: i64,
    sha256: String,
}

#[derive(Debug, Serialize)]
struct SessionDetailView {
    id: String,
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
    anomaly: bool,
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

/// Serves embedded `uPlot` 1.6.31 minified JavaScript.
pub async fn asset_uplot_js() -> Response {
    static_asset_response("application/javascript; charset=utf-8", UPLOT_JS)
}

/// Serves embedded `uPlot` 1.6.31 minified CSS.
pub async fn asset_uplot_css() -> Response {
    static_asset_response("text/css; charset=utf-8", UPLOT_CSS)
}

/// Serves embedded `htmx` 2.0.4 minified JavaScript.
pub async fn asset_htmx_js() -> Response {
    static_asset_response("application/javascript; charset=utf-8", HTMX_JS)
}

const FAVICON_SVG: &str = include_str!("../resources/assets/favicon.svg");
const FAVICON_PNG: &[u8] = include_bytes!("../resources/assets/favicon-32.png");

/// Serves the embedded Ice-Cyan VFD V-Sweep SVG favicon and brand mark.
pub async fn asset_favicon_svg() -> Response {
    static_asset_response("image/svg+xml; charset=utf-8", FAVICON_SVG)
}

/// Serves the embedded 32x32 Veda logo.
pub async fn asset_favicon_png() -> Response {
    let mut response = Response::new(laravel::axum::body::Body::from(FAVICON_PNG));
    let _ = response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
    let _ = response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    response
}

fn static_asset_response(content_type: &'static str, body: &'static str) -> Response {
    let mut response = Response::new(laravel::axum::body::Body::from(body));
    let _ = response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    let _ = response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    response
}

/// Versioned Data API health check for `GET /api/v1/health`.
pub async fn api_v1_health() -> Response {
    let body = serde_json::json!({
        "status": "ok",
        "version": veda_core::version(),
    });
    json_response(StatusCode::OK, &body)
}

/// Versioned Data API ingestion endpoint for `POST /api/v1/sessions`.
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

/// Versioned Data API analysis endpoint for `GET /api/v1/sessions/{id}/analysis`.
///
/// # Errors
///
/// Returns `404` if the session does not exist or a [`laravel::Error`] on I/O failure.
pub async fn api_v1_sessions_analysis(
    RoutePath(id): RoutePath<String>,
) -> laravel::Result<Response> {
    let row = db::table(diagnostic_sessions::TABLE)
        .select([
            diagnostic_sessions::ID,
            diagnostic_sessions::PUBLIC_ID,
            diagnostic_sessions::VEHICLE_ID,
            diagnostic_sessions::BUILD_PROFILE_ID,
            diagnostic_sessions::TITLE,
            diagnostic_sessions::ORIGINAL_FILENAME,
            diagnostic_sessions::SOURCE_FORMAT,
            diagnostic_sessions::FRAME_COUNT,
            diagnostic_sessions::CHANNEL_COUNT,
            diagnostic_sessions::DURATION_MS,
            diagnostic_sessions::RAW_BLOB_ID,
            diagnostic_sessions::NORMALIZED_BLOB_ID,
            diagnostic_sessions::ANALYSIS_BLOB_ID,
        ])
        .filter(col(diagnostic_sessions::PUBLIC_ID).eq(id))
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
    id: String,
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
    let rows = db::table(diagnostic_sessions::TABLE)
        .select([
            diagnostic_sessions::PUBLIC_ID,
            diagnostic_sessions::TITLE,
            diagnostic_sessions::ORIGINAL_FILENAME,
            diagnostic_sessions::SOURCE_FORMAT,
            diagnostic_sessions::FRAME_COUNT,
            diagnostic_sessions::CHANNEL_COUNT,
            diagnostic_sessions::DURATION_MS,
        ])
        .order_by(col(diagnostic_sessions::ID).desc())
        .get::<SessionListRow>()
        .await?;

    let sessions: Vec<SessionListView> = rows
        .into_iter()
        .map(|r| SessionListView {
            id: r.public_id,
            title: r.title,
            original_filename: r.original_filename,
            source_format: r.source_format.to_ascii_uppercase(),
            frame_count: r.frame_count,
            channel_count: r.channel_count,
            duration_label: format_duration_ms(r.duration_ms),
        })
        .collect();

    Ok(view(views::HOME, data! { sessions => sessions }))
}

/// Renders the vehicle garage list and create form.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying vehicles fails.
pub async fn vehicles_index() -> laravel::Result<View> {
    let vehicles = load_vehicle_views().await?;
    Ok(view(
        views::VEHICLES_INDEX,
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
            views::VEHICLES_INDEX,
            data! {
                vehicles => vehicles,
                error => Some("Vehicle name is required (1 to 120 characters).".to_owned()),
            },
        );
        return Ok((StatusCode::UNPROCESSABLE_ENTITY, rendered).into_response());
    }

    let protocol = form
        .protocol
        .as_deref()
        .map_or(VehicleProtocolCode::Obd2, VehicleProtocolCode::parse);
    let year: Option<i64> = form
        .year
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|&y| (1950..=2035).contains(&y));

    let now = current_timestamp_string();
    let values = Values::new()
        .set(vehicles::PUBLIC_ID, public_id::new_vehicle_id())
        .set(vehicles::NAME, name)
        .set(vehicles::MAKE, trim_opt(form.make))
        .set(vehicles::MODEL, trim_opt(form.model))
        .set(vehicles::YEAR, year)
        .set(vehicles::PROTOCOL, protocol.as_str())
        .set(vehicles::NOTES, trim_opt(form.notes))
        .set(vehicles::CREATED_AT, now.clone())
        .set(vehicles::UPDATED_AT, now);

    let _id = db::table(vehicles::TABLE)
        .insert_get_id(values, vehicles::ID)
        .await?;
    Ok(Redirect::to(web::VEHICLES).into_response())
}

/// Renders the `.TC` / `.CSV` recording upload form.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying vehicles fails.
pub async fn sessions_new() -> laravel::Result<View> {
    let vehicles = load_vehicle_views().await?;
    Ok(view(
        views::SESSIONS_NEW,
        data! { vehicles => vehicles, error => Option::<String>::None },
    ))
}

/// Imports an uploaded `.TC` or `.CSV` recording and redirects to its session page.
///
/// Stores raw, normalized, and analysis payloads in content-addressed blob storage.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if database writes or I/O fail.
pub async fn sessions_store(Valid(form): Valid<UploadSessionInput>) -> laravel::Result<Response> {
    match ingest_session_upload(form).await? {
        Ok(created) => Ok(Redirect::to(web::session_url(&created.id)).into_response()),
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

    let title = form
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| filename.clone(), ToOwned::to_owned);
    let explicit_vehicle_id = resolve_vehicle_pk(form.vehicle_id.as_deref()).await?;

    ingest_parsed_session(
        filename,
        title,
        explicit_vehicle_id,
        &raw_bytes,
        source_format,
        &session,
    )
    .await
    .map(Ok)
}

async fn resolve_vehicle_pk(raw: Option<&str>) -> laravel::Result<Option<i64>> {
    let Some(token) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if let Some(found) = db::table(vehicles::TABLE)
        .select([vehicles::ID])
        .filter(col(vehicles::PUBLIC_ID).eq(token))
        .first::<VehicleIdRow>()
        .await?
    {
        return Ok(Some(found.id));
    }
    Ok(None)
}

/// Ingests an in-memory `.TC` recording and returns its prefixed `NanoID`.
///
/// Used for synthesized fault drafts from `/inspector` stored in content-addressed
/// blob storage and `diagnostic_sessions`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if database writes or blob storage fail.
pub(crate) async fn ingest_raw_tc_session(
    filename: &str,
    title: &str,
    raw_bytes: &[u8],
) -> laravel::Result<Result<String, String>> {
    let clean_name = sanitize_filename(filename);
    let session = match parse_tc(raw_bytes) {
        Ok(s) => s,
        Err(err) => return Ok(Err(format!("Could not parse .TC recording: {err}"))),
    };
    let created = ingest_parsed_session(
        clean_name,
        title.to_owned(),
        None,
        raw_bytes,
        SourceFormat::Tc,
        &session,
    )
    .await?;
    Ok(Ok(created.id))
}

/// Ingests an in-memory OBD-II `.CSV` recording (such as a completed live capture)
/// and returns its prefixed `NanoID`.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if database writes or blob storage fail.
pub(crate) async fn ingest_raw_csv_session(
    filename: &str,
    title: &str,
    explicit_vehicle_id: Option<i64>,
    raw_bytes: &[u8],
) -> laravel::Result<Result<String, String>> {
    let clean_name = sanitize_filename(filename);
    let session = match parse_csv(raw_bytes) {
        Ok(s) => s,
        Err(err) => return Ok(Err(format!("Could not parse .CSV recording: {err}"))),
    };
    let created = ingest_parsed_session(
        clean_name,
        title.to_owned(),
        explicit_vehicle_id,
        raw_bytes,
        SourceFormat::Csv,
        &session,
    )
    .await?;
    Ok(Ok(created.id))
}

/// Returns the application HMAC key used for keyed VIN fingerprinting.
pub(crate) fn vin_hmac_key() -> String {
    std::env::var(env_keys::APP_KEY)
        .ok()
        .filter(|k| !k.trim().is_empty())
        .unwrap_or_else(|| "veda-local-dev-vin-hmac-key".to_owned())
}

/// Matched vehicle or NHTSA vPIC prefill suggestion resolved from an OBD-II Mode 09 VIN.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct VinMatchSuggestion {
    /// Masked VIN prefix (`1FA6P8CF*H5******`), safe for UI display.
    pub masked_vin: String,
    /// Existing matched vehicle public ID, if already in VEDA.
    pub matched_vehicle_id: Option<String>,
    /// Existing matched vehicle name, if already in VEDA.
    pub matched_vehicle_name: Option<String>,
    /// Suggested display name for inline `+ Add Vehicle` (from NHTSA vPIC or WMI).
    pub suggested_name: String,
    /// Suggested make (e.g. `"Ford"`).
    pub suggested_make: Option<String>,
    /// Suggested model (e.g. `"Escape"`).
    pub suggested_model: Option<String>,
    /// Suggested model year (e.g. `2013`).
    pub suggested_year: Option<u16>,
}

#[derive(Debug, FromRow)]
struct MatchedVehicleRow {
    public_id: String,
    name: String,
}

/// Matches a Mode 09 VIN fingerprint against `vehicles::TABLE`, or resolves NHTSA vPIC / WMI
/// suggestions so `/live` can pre-fill its inline `+ Add Vehicle` form in the Save modal.
pub(crate) async fn resolve_live_vin_suggestion(
    fingerprint: &str,
    decoded: &veda_core::vin::DecodedVin,
) -> laravel::Result<VinMatchSuggestion> {
    if let Some(existing) = db::table(vehicles::TABLE)
        .select([vehicles::PUBLIC_ID, vehicles::NAME])
        .filter(col(vehicles::VIN_FINGERPRINT).eq(fingerprint))
        .first::<MatchedVehicleRow>()
        .await?
    {
        return Ok(VinMatchSuggestion {
            masked_vin: decoded.masked_prefix.clone(),
            matched_vehicle_id: Some(existing.public_id),
            matched_vehicle_name: Some(existing.name.clone()),
            suggested_name: existing.name,
            suggested_make: decoded.make.clone(),
            suggested_model: None,
            suggested_year: decoded.model_year,
        });
    }

    let app_settings = crate::settings::load_settings().await?;
    let enrichment = crate::settings::run_enabled_vin_enrichers(&app_settings, decoded).await;
    let model = enrichment.as_ref().and_then(|e| e.model.clone());
    let suggested_name = match (&model, decoded.model_year, decoded.make.as_deref()) {
        (Some(m), Some(yr), Some(mk)) => format!("{yr} {mk} {m}"),
        (Some(m), None, Some(mk)) => format!("{mk} {m}"),
        _ => decoded.default_display_name(),
    };

    Ok(VinMatchSuggestion {
        masked_vin: decoded.masked_prefix.clone(),
        matched_vehicle_id: None,
        matched_vehicle_name: None,
        suggested_name,
        suggested_make: decoded.make.clone(),
        suggested_model: model,
        suggested_year: decoded.model_year,
    })
}

async fn ingest_parsed_session(
    filename: String,
    title: String,
    explicit_vehicle_id: Option<i64>,
    raw_bytes: &[u8],
    source_format: SourceFormat,
    session: &Session,
) -> laravel::Result<IngestedSession> {
    let analysis = analyze_session(session);
    let analysis_json = serde_json::to_string(&analysis)?;
    let normalized_json = export_json_string(session)?;

    let store = BlobStore::from_env();
    let raw_blob = store.put(raw_bytes)?;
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

    let vehicle_id = if explicit_vehicle_id.is_some() {
        explicit_vehicle_id
    } else {
        auto_match_or_create_vehicle_from_vin(raw_bytes, &source_format).await?
    };
    let build_profile_id = if let Some(vid) = vehicle_id {
        crate::profiles::load_active_build_profile(vid)
            .await?
            .map(|(pid, _)| pid)
    } else {
        None
    };

    let frame_count = i64::try_from(session.frame_count()).unwrap_or(0);
    let channel_count = i64::try_from(session.channels().len()).unwrap_or(0);
    let duration_ms = session
        .frame_count()
        .checked_sub(1)
        .and_then(|last| session.timestamp_ms(FrameIndex::new(last)))
        .map_or(0_i64, i64::from);

    let session_public_id = public_id::new_session_id();
    let now = current_timestamp_string();
    let values = Values::new()
        .set(diagnostic_sessions::PUBLIC_ID, session_public_id.clone())
        .set(diagnostic_sessions::VEHICLE_ID, vehicle_id)
        .set(diagnostic_sessions::BUILD_PROFILE_ID, build_profile_id)
        .set(diagnostic_sessions::TITLE, title.clone())
        .set(diagnostic_sessions::ORIGINAL_FILENAME, filename)
        .set(diagnostic_sessions::SOURCE_FORMAT, source_format.as_str())
        .set(
            diagnostic_sessions::PROTOCOL,
            VehicleProtocolCode::Obd2.as_str(),
        )
        .set(diagnostic_sessions::FRAME_COUNT, frame_count)
        .set(diagnostic_sessions::CHANNEL_COUNT, channel_count)
        .set(diagnostic_sessions::DURATION_MS, duration_ms)
        .set(diagnostic_sessions::RAW_BLOB_ID, raw_blob_id)
        .set(diagnostic_sessions::NORMALIZED_BLOB_ID, normalized_blob_id)
        .set(diagnostic_sessions::ANALYSIS_BLOB_ID, analysis_blob_id)
        .set(diagnostic_sessions::CREATED_AT, now.clone())
        .set(diagnostic_sessions::UPDATED_AT, now);

    let _session_pk = db::table(diagnostic_sessions::TABLE)
        .insert_get_id(values, diagnostic_sessions::ID)
        .await?;

    Ok(IngestedSession {
        id: session_public_id,
        title,
        source_format: source_format.as_str().to_owned(),
        frame_count,
        channel_count,
        raw_sha256: raw_blob.sha256,
        normalized_sha256: norm_blob.sha256,
        analysis_sha256: analysis_blob.sha256,
    })
}

#[derive(Debug, FromRow)]
struct VehicleIdRow {
    id: i64,
}

async fn auto_match_or_create_vehicle_from_vin(
    raw_bytes: &[u8],
    source_format: &SourceFormat,
) -> laravel::Result<Option<i64>> {
    let app_settings = crate::settings::load_settings().await?;
    if !app_settings.auto_vehicle_from_vin {
        return Ok(None);
    }

    let extracted = if *source_format == SourceFormat::Csv {
        veda_core::vin::extract_vin_from_csv(raw_bytes)
    } else {
        veda_core::vin::extract_vin_from_tc(raw_bytes)
    };
    let Some((canonical_vin, decoded)) = extracted else {
        return Ok(None);
    };

    let hmac_key = std::env::var(env_keys::APP_KEY)
        .ok()
        .filter(|k| !k.trim().is_empty())
        .unwrap_or_else(|| "veda-local-dev-vin-hmac-key".to_owned());
    let fingerprint = veda_core::vin::vin_fingerprint(hmac_key.as_bytes(), &canonical_vin);

    if let Some(existing) = db::table(vehicles::TABLE)
        .select([vehicles::ID])
        .filter(col(vehicles::VIN_FINGERPRINT).eq(fingerprint.as_str()))
        .first::<VehicleIdRow>()
        .await?
    {
        return Ok(Some(existing.id));
    }

    let enrichment = crate::settings::run_enabled_vin_enrichers(&app_settings, &decoded).await;
    let model = enrichment.as_ref().and_then(|e| e.model.clone());
    let trim = enrichment.as_ref().and_then(|e| e.trim.clone());
    let aspiration = enrichment.as_ref().and_then(|e| e.aspiration.clone());
    let fuel_type = enrichment.as_ref().and_then(|e| e.fuel_type.clone());
    let decode_source = enrichment
        .as_ref()
        .map_or(VinDecodeSource::OfflineWmi, |e| e.source);

    let display_name = match (&model, decoded.model_year, decoded.make.as_deref()) {
        (Some(m), Some(yr), Some(mk)) => format!("{yr} {mk} {m}"),
        (Some(m), None, Some(mk)) => format!("{mk} {m}"),
        _ => decoded.default_display_name(),
    };

    let now = current_timestamp_string();
    let insert_res = db::table(vehicles::TABLE)
        .insert_get_id(
            Values::new()
                .set(vehicles::PUBLIC_ID, public_id::new_vehicle_id())
                .set(vehicles::NAME, display_name)
                .set(vehicles::MAKE, decoded.make)
                .set(vehicles::MODEL, model)
                .set(vehicles::YEAR, decoded.model_year.map(i64::from))
                .set(vehicles::PROTOCOL, VehicleProtocolCode::Obd2.as_str())
                .set(vehicles::VIN_FINGERPRINT, fingerprint.clone())
                .set(vehicles::VIN_PREFIX, decoded.masked_prefix)
                .set(vehicles::VIN_WMI, decoded.wmi)
                .set(vehicles::TRIM, trim)
                .set(vehicles::ASPIRATION, aspiration)
                .set(vehicles::FUEL_TYPE, fuel_type)
                .set(vehicles::VIN_DECODE_SOURCE, decode_source.as_str())
                .set(vehicles::CREATED_AT, now.clone())
                .set(vehicles::UPDATED_AT, now),
            vehicles::ID,
        )
        .await;

    match insert_res {
        Ok(new_id) => Ok(Some(new_id)),
        Err(err) => {
            if let Some(existing) = db::table(vehicles::TABLE)
                .select([vehicles::ID])
                .filter(col(vehicles::VIN_FINGERPRINT).eq(fingerprint.as_str()))
                .first::<VehicleIdRow>()
                .await?
            {
                return Ok(Some(existing.id));
            }
            Err(err)
        }
    }
}

#[derive(Debug, FromRow)]
struct ReportRow {
    session_id: i64,
    report_blob_id: i64,
    share_token: String,
    urgency: String,
    default_register: String,
}

#[derive(Debug, Serialize)]
struct PublishedReportResponse {
    id: String,
    session_id: String,
    share_token: String,
    share_url: String,
    urgency: String,
    finding_count: i64,
    report_sha256: String,
}

#[derive(Debug, Serialize)]
struct ReportMetaView {
    share_token: String,
    share_url: String,
    urgency_code: String,
    urgency_label: String,
    finding_count: usize,
    guardrails_passed: bool,
}

/// Validates and publishes a [`DiagnosticReport`] via `POST /api/v1/sessions/{id}/reports`.
///
/// Validates against the session's raw telemetry via `veda_core::validate_report_json`,
/// persists an immutable SHA-256 blob, generates a read-only share token, and broadcasts
/// a live WebSocket refresh. Unvalidated reports are strictly rejected with
/// `422 Unprocessable Entity` and are never persisted.
///
/// # Errors
///
/// Returns `404` if the session does not exist or a [`laravel::Error`] on I/O failure.
pub async fn api_v1_reports_store(
    RoutePath(id): RoutePath<String>,
    body: String,
) -> laravel::Result<Response> {
    let (row, session, _analysis) = load_session_and_analysis(&id).await?;
    let outcome = validate_report_json(&session, &body, ValidationOptions::default());

    if !outcome.valid {
        return Ok(json_response(
            StatusCode::UNPROCESSABLE_ENTITY,
            &serde_json::json!({
                "valid": false,
                "violations": outcome.violations,
            }),
        ));
    }

    let report: DiagnosticReport = serde_json::from_str(&body)?;
    let canonical_json = report_to_json(&report)?;
    let blob = BlobStore::from_env().put(canonical_json.as_bytes())?;
    let report_blob_id =
        upsert_blob_record(&blob.sha256, blob.byte_size, &blob.relative_path).await?;

    let report_public_id = public_id::new_report_id();
    let share_token = generate_share_token(row.id, &blob.sha256);
    let urgency_code = report.urgency.as_str().to_owned();
    let urgency_label = report.urgency.label().to_owned();
    let finding_count = i64::try_from(report.findings.len()).unwrap_or(0);
    let now = current_timestamp_string();

    let values = Values::new()
        .set(diagnostic_reports::PUBLIC_ID, report_public_id.clone())
        .set(diagnostic_reports::SESSION_ID, row.id)
        .set(diagnostic_reports::REPORT_BLOB_ID, report_blob_id)
        .set(diagnostic_reports::SHARE_TOKEN, share_token.clone())
        .set(
            diagnostic_reports::SCHEMA_VERSION,
            report.schema_version.to_string(),
        )
        .set(diagnostic_reports::URGENCY, urgency_code.clone())
        .set(diagnostic_reports::FINDING_COUNT, finding_count)
        .set(
            diagnostic_reports::DEFAULT_REGISTER,
            ReadingRegister::Technical.as_str(),
        )
        .set(diagnostic_reports::CREATED_AT, now.clone())
        .set(diagnostic_reports::UPDATED_AT, now);

    let _report_pk = db::table(diagnostic_reports::TABLE)
        .insert_get_id(values, diagnostic_reports::ID)
        .await?;

    let share_url = web::report_url(&share_token);
    publish_report_update(ReportPublishedEvent {
        session_id: row.public_id.clone(),
        share_token: share_token.clone(),
        urgency_label,
        urgency_code: urgency_code.clone(),
    });

    Ok(json_response(
        StatusCode::CREATED,
        &PublishedReportResponse {
            id: report_public_id,
            session_id: row.public_id,
            share_token,
            share_url,
            urgency: urgency_code,
            finding_count,
            report_sha256: blob.sha256,
        },
    ))
}

/// Renders a read-only shareable shop report workbench at `/reports/{token}`.
///
/// Defaults to the **Shop Tech** `technical` register while keeping the
/// one-click **Plain English** / **Shop Tech** HTMX toggle available. Zero
/// login or installation is required for technicians.
///
/// # Errors
///
/// Returns `404` if the share token does not exist or a [`laravel::Error`] on query failure.
pub async fn reports_show(
    RoutePath(token): RoutePath<String>,
    Query(query): Query<SidebarQuery>,
) -> laravel::Result<View> {
    let report_row = db::table(diagnostic_reports::TABLE)
        .select([
            diagnostic_reports::SESSION_ID,
            diagnostic_reports::REPORT_BLOB_ID,
            diagnostic_reports::SHARE_TOKEN,
            diagnostic_reports::URGENCY,
            diagnostic_reports::DEFAULT_REGISTER,
        ])
        .filter(col(diagnostic_reports::SHARE_TOKEN).eq(token))
        .first::<ReportRow>()
        .await?
        .or_abort(404)?;

    let register = normalize_register(query.register.as_deref(), &report_row.default_register);
    let (row, session, analysis) = load_session_and_analysis_by_pk(report_row.session_id).await?;
    render_workbench_view(row, session, analysis, Some(report_row), register, true).await
}

/// Returns an HTMX sidebar fragment for `GET /reports/{token}/sidebar`.
///
/// # Errors
///
/// Returns `404` if the share token does not exist or a [`laravel::Error`] on query failure.
pub async fn reports_sidebar(
    RoutePath(token): RoutePath<String>,
    Query(query): Query<SidebarQuery>,
) -> laravel::Result<View> {
    let report_row = db::table(diagnostic_reports::TABLE)
        .select([
            diagnostic_reports::SESSION_ID,
            diagnostic_reports::REPORT_BLOB_ID,
            diagnostic_reports::SHARE_TOKEN,
            diagnostic_reports::URGENCY,
            diagnostic_reports::DEFAULT_REGISTER,
        ])
        .filter(col(diagnostic_reports::SHARE_TOKEN).eq(token))
        .first::<ReportRow>()
        .await?
        .or_abort(404)?;

    let register = normalize_register(query.register.as_deref(), &report_row.default_register);
    let (row, session, analysis) = load_session_and_analysis_by_pk(report_row.session_id).await?;
    render_sidebar_fragment(
        &row,
        &session,
        &analysis,
        Some(report_row),
        query.tab.as_deref(),
        register,
    )
    .await
}

/// Streams live report refresh events over `GET /ws/sessions/{id}/reports`.
pub async fn ws_session_reports(
    RoutePath(id): RoutePath<String>,
    ws: WebSocketUpgrade,
) -> axum::response::Response {
    ws.on_upgrade(move |socket| handle_report_ws(socket, id))
}

async fn handle_report_ws(mut socket: WebSocket, session_id: String) {
    let mut rx = subscribe_report_updates();
    while let Ok(event) = rx.recv().await {
        if event.session_id != session_id {
            continue;
        }
        let payload = serde_json::json!({
            "event": "report_published",
            "session_id": event.session_id,
            "share_token": event.share_token,
            "share_url": web::report_url(&event.share_token),
            "urgency_code": event.urgency_code,
            "urgency_label": event.urgency_label,
        });
        if socket
            .send(Message::Text(payload.to_string().into()))
            .await
            .is_err()
        {
            break;
        }
    }
}

/// Renders a diagnostic session workbench with synchronized `uPlot` charts.
///
/// Includes deterministic findings and HTMX diagnostic bin views.
///
/// # Errors
///
/// Returns `404` if the session does not exist or a [`laravel::Error`] on query failure.
pub async fn sessions_show(
    RoutePath(id): RoutePath<String>,
    Query(query): Query<SidebarQuery>,
) -> laravel::Result<View> {
    let (row, session, analysis) = load_session_and_analysis(&id).await?;
    let latest_report = load_latest_report_row(row.id).await?;
    let default_reg = latest_report
        .as_ref()
        .map_or(ReadingRegister::Technical.as_str(), |r| {
            r.default_register.as_str()
        });
    let register = normalize_register(query.register.as_deref(), default_reg);
    render_workbench_view(row, session, analysis, latest_report, register, false).await
}

async fn render_workbench_view(
    row: SessionDetailRow,
    session: Session,
    analysis: SessionAnalysis,
    report_row: Option<ReportRow>,
    register: ReadingRegister,
    is_shared_link: bool,
) -> laravel::Result<View> {
    let public_id = row.public_id.clone();
    let raw_sha256 = lookup_blob_sha256(row.raw_blob_id).await?;
    let normalized_sha256 = lookup_blob_sha256(row.normalized_blob_id).await?;
    let has_vehicle = row.vehicle_id.is_some();
    let build_profile = resolve_session_profile(&row).await?;
    let (active_baseline, baseline_readiness, is_current_baseline) =
        load_baseline_sidebar_state(&row, &session, &analysis, build_profile.as_ref()).await?;

    let session_view = SessionDetailView {
        id: row.public_id,
        title: row.title,
        original_filename: row.original_filename,
        source_format: row.source_format.to_ascii_uppercase(),
        frame_count: row.frame_count,
        channel_count: row.channel_count,
        duration_label: format_duration_ms(row.duration_ms),
        raw_sha256,
        normalized_sha256,
    };

    let (summary_text, highlights, report_meta) =
        project_report_or_deterministic(&session, &analysis, report_row.as_ref(), register).await?;
    let channels = list_channel_summaries(&session);
    let default_axis = BinAxis::Airflow;
    let (bins_title, bins_unit, raw_bins) = select_trim_bins(&analysis, default_axis);
    let airflow_bins = map_trim_bins(raw_bins);
    let baro_label = analysis
        .koeo_map_baro
        .as_ref()
        .map(|p| format!("Baro {:.0} kPa", p.reference_mean));

    let sidebar_base_url = if let Some(ref r) = report_row {
        if is_shared_link {
            web::report_sidebar_url(&r.share_token)
        } else {
            web::session_sidebar_url(&public_id)
        }
    } else {
        web::session_sidebar_url(&public_id)
    };
    let dtc_base_url = if let Some(ref r) = report_row {
        if is_shared_link {
            web::report_dtc_url(&r.share_token)
        } else {
            web::session_dtc_url(&public_id)
        }
    } else {
        web::session_dtc_url(&public_id)
    };
    let session_fault_codes: Vec<String> = session
        .faults()
        .iter()
        .map(|f| f.code().to_owned())
        .collect();
    let health_checks = veda_core::health::evaluate_first_look_health_with_profile(
        &session,
        &analysis,
        build_profile.as_ref(),
    );

    Ok(view(
        views::SESSIONS_SHOW,
        data! {
            session => session_view,
            analysis => analysis,
            summary_text => summary_text,
            baro_label => baro_label,
            highlights => highlights,
            health_checks => health_checks,
            build_profile => build_profile,
            active_baseline => active_baseline,
            baseline_readiness => baseline_readiness,
            is_current_baseline => is_current_baseline,
            has_vehicle => has_vehicle,
            channels => channels,
            bins_mode => default_axis.as_str(),
            bins_title => bins_title,
            bins_unit => bins_unit,
            airflow_bins => airflow_bins,
            register => register.as_str(),
            is_shared_link => is_shared_link,
            report_meta => report_meta,
            sidebar_base_url => sidebar_base_url,
            dtc_base_url => dtc_base_url,
            session_fault_codes => session_fault_codes,
        },
    ))
}

/// Renders the searchable in-app diagnostic sensor and pattern glossary for `GET /guide`.
pub async fn guide_index() -> Response {
    let sensors = veda_core::glossary::all_sensors();
    let patterns = veda_core::glossary::all_patterns();
    view(
        views::GUIDE_INDEX,
        data! {
            sensors => sensors,
            patterns => patterns,
        },
    )
    .into_response()
}

/// Returns structured glossary details for `GET /guide/sensor`.
pub async fn guide_sensor(Query(query): Query<GuideSensorQuery>) -> Response {
    let raw = query.channel.as_deref().unwrap_or_default().trim();
    match veda_core::glossary::lookup_sensor(raw) {
        Some(entry) => json_response(StatusCode::OK, &serde_json::json!({ "entry": entry })),
        None => json_response(
            StatusCode::NOT_FOUND,
            &serde_json::json!({
                "entry": null,
                "message": "No built-in glossary entry matched this channel yet."
            }),
        ),
    }
}

/// Returns matching OBD-II and OEM Data Pack suggestions for `GET /dtc/suggest`.
pub async fn dtc_suggest(Query(query): Query<DtcSuggestQuery>) -> Response {
    let q = query.q.as_deref().unwrap_or_default();
    let mut items: Vec<serde_json::Value> = veda_core::dtc::search_dtc_catalog(q, 8)
        .into_iter()
        .filter_map(|item| serde_json::to_value(item).ok())
        .collect();
    if let Ok(extra) = crate::plugins::search_enabled_data_pack_dtcs(q, 8).await {
        for dtc in extra {
            if items.len() >= 12 {
                break;
            }
            items.push(serde_json::json!({
                "code": dtc.code,
                "title_plain": dtc.title_plain,
                "title_technical": dtc.title_technical,
                "summary_plain": dtc.summary_plain,
                "summary_technical": dtc.summary_technical,
                "make": dtc.make,
                "source": "data_pack",
            }));
        }
    }
    json_response(StatusCode::OK, &serde_json::json!({ "items": items }))
}

/// View model for a single row inside the Right Tool Rail DTC Lookup panel.
#[derive(Debug, Clone, Serialize)]
struct DtcLookupItemView {
    code: String,
    title_plain: String,
    summary_plain: String,
    source_label: String,
}

/// Renders the Right Tool Rail native DTC Lookup panel fragment.
pub async fn tools_dtc_lookup(Query(query): Query<DtcSuggestQuery>) -> View {
    let q = query.q.as_deref().unwrap_or_default().trim().to_owned();
    let mut items: Vec<DtcLookupItemView> = veda_core::dtc::search_dtc_catalog(&q, 10)
        .into_iter()
        .map(|entry| DtcLookupItemView {
            code: entry.code.to_owned(),
            title_plain: entry.title_plain.to_owned(),
            summary_plain: format!("{} | {}", entry.subsystem_label, entry.title_technical),
            source_label: "OBD-II".to_owned(),
        })
        .collect();

    if let Ok(extra) = crate::plugins::search_enabled_data_pack_dtcs(&q, 8).await {
        for dtc in extra {
            if items.len() >= 16 {
                break;
            }
            let source_label = if dtc.make.is_empty() {
                "Data Pack".to_owned()
            } else {
                format!("{} Pack", dtc.make)
            };
            items.push(DtcLookupItemView {
                code: dtc.code,
                title_plain: dtc.title_plain,
                summary_plain: dtc.summary_plain,
                source_label,
            });
        }
    }

    view(
        views::TOOLS_DTC_LOOKUP,
        data! { query => q, items => items },
    )
}

/// Renders the Right Tool Rail native automotive unit calculators panel fragment.
pub async fn tools_calculators() -> View {
    view(views::TOOLS_CALCULATORS, data! {})
}

/// View model for a single result inside the Quick Jump command palette.
#[derive(Debug, Clone, Serialize)]
struct QuickJumpItemView {
    label: String,
    subtitle: String,
    href: String,
    kind: String,
}

/// Renders the Command Palette Quick Jump search results fragment.
///
/// # Errors
///
/// Returns a [`laravel::Error`] if querying recent sessions or vehicles fails.
pub async fn tools_quick_jump(Query(query): Query<DtcSuggestQuery>) -> laravel::Result<View> {
    let q = query.q.as_deref().unwrap_or_default().trim().to_owned();
    let q_lower = q.to_ascii_lowercase();

    let nav_pages = [
        ("Sessions", "Recording library and workspace", web::HOME),
        (
            "Upload Recording",
            "Import a new telemetry file",
            web::SESSIONS_NEW,
        ),
        (
            "Vehicles",
            "Garage, Build Profiles, and Known-Good Baselines",
            web::VEHICLES,
        ),
        (
            "Binary Inspector",
            "Inspect raw telemetry frames and synthetic faults",
            web::INSPECTOR,
        ),
        (
            "Guides",
            "Sensor glossary and diagnostic patterns",
            web::GUIDES,
        ),
        (
            "Settings",
            "Preferences, Data Packs, and WASM plugins",
            web::SETTINGS,
        ),
    ];

    let mut items: Vec<QuickJumpItemView> = nav_pages
        .into_iter()
        .filter(|(label, sub, _)| {
            q_lower.is_empty()
                || label.to_ascii_lowercase().contains(&q_lower)
                || sub.to_ascii_lowercase().contains(&q_lower)
        })
        .map(|(label, subtitle, href)| QuickJumpItemView {
            label: label.to_owned(),
            subtitle: subtitle.to_owned(),
            href: href.to_owned(),
            kind: "Page".to_owned(),
        })
        .collect();

    let session_rows = db::table(diagnostic_sessions::TABLE)
        .select([
            diagnostic_sessions::PUBLIC_ID,
            diagnostic_sessions::TITLE,
            diagnostic_sessions::ORIGINAL_FILENAME,
            diagnostic_sessions::SOURCE_FORMAT,
            diagnostic_sessions::FRAME_COUNT,
            diagnostic_sessions::CHANNEL_COUNT,
            diagnostic_sessions::DURATION_MS,
        ])
        .order_by(col(diagnostic_sessions::ID).desc())
        .limit(20)
        .get::<SessionListRow>()
        .await?;

    for row in session_rows {
        if q_lower.is_empty()
            || row.title.to_ascii_lowercase().contains(&q_lower)
            || row
                .original_filename
                .to_ascii_lowercase()
                .contains(&q_lower)
        {
            items.push(QuickJumpItemView {
                label: row.title,
                subtitle: format!("{} | {} frames", row.original_filename, row.frame_count),
                href: web::session_url(&row.public_id),
                kind: "Session".to_owned(),
            });
            if items.len() >= 18 {
                break;
            }
        }
    }

    let vehicles = load_vehicle_views().await?;
    for v in vehicles {
        if q_lower.is_empty() || v.name.to_ascii_lowercase().contains(&q_lower) {
            items.push(QuickJumpItemView {
                label: v.name,
                subtitle: "Vehicle Build Profile and Baseline".to_owned(),
                href: format!("/vehicles/{}", v.id),
                kind: "Vehicle".to_owned(),
            });
            if items.len() >= 24 {
                break;
            }
        }
    }

    Ok(view(
        views::TOOLS_QUICK_JUMP,
        data! { query => q, items => items },
    ))
}

/// Evaluates OBD-II or UDS trouble codes for `GET /sessions/{id}/dtc`.
///
/// Returns matched diagnostic channels, causal frame windows, and cross-code correlations.
///
/// # Errors
///
/// Returns `404` if the session does not exist or a [`laravel::Error`] on failure.
pub async fn sessions_dtc(
    RoutePath(id): RoutePath<String>,
    Query(query): Query<DtcQuery>,
) -> laravel::Result<Response> {
    let (_row, session, analysis) = load_session_and_analysis(&id).await?;
    Ok(evaluate_dtc_response(&session, &analysis, &query))
}

/// Evaluates trouble codes against a shared report's session for `GET /reports/{token}/dtc`.
///
/// # Errors
///
/// Returns `404` if the share token does not exist or a [`laravel::Error`] on failure.
pub async fn reports_dtc(
    RoutePath(token): RoutePath<String>,
    Query(query): Query<DtcQuery>,
) -> laravel::Result<Response> {
    let report_row = db::table(diagnostic_reports::TABLE)
        .select([
            diagnostic_reports::SESSION_ID,
            diagnostic_reports::REPORT_BLOB_ID,
            diagnostic_reports::SHARE_TOKEN,
            diagnostic_reports::URGENCY,
            diagnostic_reports::DEFAULT_REGISTER,
        ])
        .filter(col(diagnostic_reports::SHARE_TOKEN).eq(token))
        .first::<ReportRow>()
        .await?
        .or_abort(404)?;

    let (_row, session, analysis) = load_session_and_analysis_by_pk(report_row.session_id).await?;
    Ok(evaluate_dtc_response(&session, &analysis, &query))
}

fn evaluate_dtc_response(
    session: &Session,
    analysis: &SessionAnalysis,
    query: &DtcQuery,
) -> Response {
    if let Some(raw_codes) = query.codes.as_deref() {
        let (valid, invalid) = veda_core::dtc::parse_dtc_list(raw_codes);
        if valid.is_empty() {
            return json_response(
                StatusCode::BAD_REQUEST,
                &serde_json::json!({
                    "error": "Enter one or more valid 5-character OBD-II or 7-character UDS trouble codes (e.g. P0171, P0300).",
                    "invalid": invalid,
                }),
            );
        }
        return match veda_core::dtc::evaluate_dtcs(session, analysis, &valid) {
            Some(multi) => json_response(StatusCode::OK, &multi),
            None => json_response(
                StatusCode::BAD_REQUEST,
                &serde_json::json!({
                    "error": "Could not evaluate the requested trouble codes."
                }),
            ),
        };
    }

    let code = query.code.as_deref().unwrap_or_default().trim();
    match veda_core::dtc::evaluate_dtc(session, analysis, code) {
        Some(eval) => json_response(StatusCode::OK, &eval),
        None => json_response(
            StatusCode::BAD_REQUEST,
            &serde_json::json!({
                "error": "Enter a valid 5-character OBD-II or 7-character UDS trouble code (e.g. P0171 or P0299-13)."
            }),
        ),
    }
}

/// Returns viewport-aware LTTB series JSON for `GET /sessions/{id}/series`.
///
/// # Errors
///
/// Returns `404` if the session does not exist or a [`laravel::Error`] on I/O failure.
pub async fn sessions_series(
    RoutePath(id): RoutePath<String>,
    Query(query): Query<SeriesQuery>,
) -> laravel::Result<Response> {
    let (row, session, analysis) = load_session_and_analysis(&id).await?;
    let profile = resolve_session_profile(&row).await?;
    let payload = build_chart_series_with_profile(&session, &analysis, &query, profile.as_ref());
    Ok(json_response(StatusCode::OK, &payload))
}

/// Returns an HTMX fuel-trim bins fragment for `GET /sessions/{id}/bins`.
///
/// # Errors
///
/// Returns `404` if the session does not exist or a [`laravel::Error`] on I/O failure.
pub async fn sessions_bins(
    RoutePath(id): RoutePath<String>,
    Query(query): Query<BinsQuery>,
) -> laravel::Result<View> {
    let (_row, _session, analysis) = load_session_and_analysis(&id).await?;
    let axis = query
        .by
        .as_deref()
        .and_then(BinAxis::parse)
        .unwrap_or_default();
    let (bins_title, bins_unit, raw_bins) = select_trim_bins(&analysis, axis);
    let airflow_bins = map_trim_bins(raw_bins);

    Ok(view(
        views::SESSIONS_BINS,
        data! {
            session_id => id,
            bins_mode => axis.as_str(),
            bins_title => bins_title,
            bins_unit => bins_unit,
            airflow_bins => airflow_bins,
        },
    ))
}

/// Returns an HTMX left-sidebar tab fragment for `GET /sessions/{id}/sidebar`.
///
/// # Errors
///
/// Returns `404` if the session does not exist or a [`laravel::Error`] on I/O failure.
pub async fn sessions_sidebar(
    RoutePath(id): RoutePath<String>,
    Query(query): Query<SidebarQuery>,
) -> laravel::Result<View> {
    let (row, session, analysis) = load_session_and_analysis(&id).await?;
    let latest_report = load_latest_report_row(row.id).await?;
    let default_reg = latest_report
        .as_ref()
        .map_or(ReadingRegister::Technical.as_str(), |r| {
            r.default_register.as_str()
        });
    let register = normalize_register(query.register.as_deref(), default_reg);
    render_sidebar_fragment(
        &row,
        &session,
        &analysis,
        latest_report,
        query.tab.as_deref(),
        register,
    )
    .await
}

async fn render_sidebar_fragment(
    row: &SessionDetailRow,
    session: &Session,
    analysis: &SessionAnalysis,
    report_row: Option<ReportRow>,
    tab: Option<&str>,
    register: ReadingRegister,
) -> laravel::Result<View> {
    let public_id = &row.public_id;
    let active_tab = tab.map_or(SidebarTab::Report, SidebarTab::parse);

    let (summary_text, highlights, report_meta) =
        project_report_or_deterministic(session, analysis, report_row.as_ref(), register).await?;
    let channels = list_channel_summaries(session);
    let default_axis = BinAxis::Airflow;
    let (bins_title, bins_unit, raw_bins) = select_trim_bins(analysis, default_axis);
    let airflow_bins = map_trim_bins(raw_bins);
    let baro_label = analysis
        .koeo_map_baro
        .as_ref()
        .map(|p| format!("Baro {:.0} kPa", p.reference_mean));
    let build_profile = resolve_session_profile(row).await?;
    let health_checks = veda_core::health::evaluate_first_look_health_with_profile(
        session,
        analysis,
        build_profile.as_ref(),
    );
    let (active_baseline, baseline_readiness, is_current_baseline) =
        load_baseline_sidebar_state(row, session, analysis, build_profile.as_ref()).await?;

    Ok(view(
        views::SESSIONS_SIDEBAR,
        data! {
            session_id => public_id,
            active_tab => active_tab.as_str(),
            analysis => analysis,
            summary_text => summary_text,
            baro_label => baro_label,
            highlights => highlights,
            health_checks => health_checks,
            build_profile => build_profile,
            active_baseline => active_baseline,
            baseline_readiness => baseline_readiness,
            is_current_baseline => is_current_baseline,
            has_vehicle => row.vehicle_id.is_some(),
            channels => channels,
            bins_mode => default_axis.as_str(),
            bins_title => bins_title,
            bins_unit => bins_unit,
            airflow_bins => airflow_bins,
            register => register.as_str(),
            report_meta => report_meta,
        },
    ))
}

async fn resolve_session_profile(
    row: &SessionDetailRow,
) -> laravel::Result<Option<veda_core::build_profile::VehicleBuildProfile>> {
    if let Some(pid) = row.build_profile_id
        && let Some(p) = crate::profiles::load_build_profile_by_id(pid).await?
    {
        return Ok(Some(p));
    }
    if let Some(vid) = row.vehicle_id {
        return Ok(crate::profiles::load_active_build_profile(vid)
            .await?
            .map(|(_, p)| p));
    }
    Ok(None)
}

async fn load_baseline_sidebar_state(
    row: &SessionDetailRow,
    session: &Session,
    analysis: &SessionAnalysis,
    profile: Option<&veda_core::build_profile::VehicleBuildProfile>,
) -> laravel::Result<(
    Option<crate::profiles::ActiveBaselineSummary>,
    Option<veda_core::build_profile::BaselineReadiness>,
    bool,
)> {
    let Some(vid) = row.vehicle_id else {
        return Ok((None, None, false));
    };
    let active = crate::profiles::load_active_baseline(vid).await?;
    let is_current = active.as_ref().is_some_and(|b| b.session_id == row.id);
    let readiness = if is_current {
        None
    } else {
        Some(veda_core::build_profile::evaluate_baseline_readiness(
            session, analysis, profile,
        ))
    };
    Ok((active, readiness, is_current))
}

async fn load_latest_report_row(session_id: i64) -> laravel::Result<Option<ReportRow>> {
    db::table(diagnostic_reports::TABLE)
        .select([
            diagnostic_reports::SESSION_ID,
            diagnostic_reports::REPORT_BLOB_ID,
            diagnostic_reports::SHARE_TOKEN,
            diagnostic_reports::URGENCY,
            diagnostic_reports::DEFAULT_REGISTER,
        ])
        .filter(col(diagnostic_reports::SESSION_ID).eq(session_id))
        .order_by(col(diagnostic_reports::ID).desc())
        .first::<ReportRow>()
        .await
}

async fn project_report_or_deterministic(
    session: &Session,
    analysis: &SessionAnalysis,
    report_row: Option<&ReportRow>,
    register: ReadingRegister,
) -> laravel::Result<(String, Vec<HighlightView>, Option<ReportMetaView>)> {
    let Some(row) = report_row else {
        return Ok((
            build_deterministic_summary(analysis, register),
            build_highlights(session, analysis, register),
            None,
        ));
    };

    let blob_sha = lookup_blob_sha256(row.report_blob_id).await?;
    let blob_bytes = BlobStore::from_env().get(&blob_sha)?;
    let report: DiagnosticReport = serde_json::from_slice(&blob_bytes)?;
    let is_plain = register == ReadingRegister::Plain;
    let summary_text = if is_plain {
        report.overview.plain_english.to_string()
    } else {
        report.overview.technical.to_string()
    };

    let last_frame = session.frame_count().saturating_sub(1);
    let highlights: Vec<HighlightView> = report
        .findings
        .iter()
        .map(|f| {
            let title = if is_plain {
                f.title.plain_english.to_string()
            } else {
                f.title.technical.to_string()
            };
            let detail = if is_plain {
                f.detail.plain_english.to_string()
            } else {
                f.detail.technical.to_string()
            };
            let (start_frame, end_frame, metric, frame_caption) =
                summarize_finding_evidence(&f.evidence, f.category, last_frame);
            HighlightView {
                title,
                detail,
                metric,
                frame_caption,
                start_frame,
                end_frame,
                anomaly: matches!(f.category, FindingCategory::Observed),
            }
        })
        .collect();

    let meta = ReportMetaView {
        share_token: row.share_token.clone(),
        share_url: web::report_url(&row.share_token),
        urgency_code: row.urgency.clone(),
        urgency_label: Urgency::parse(&row.urgency)
            .unwrap_or(Urgency::Monitor)
            .label()
            .to_owned(),
        finding_count: report.findings.len(),
        guardrails_passed: true,
    };

    Ok((summary_text, highlights, Some(meta)))
}

fn summarize_finding_evidence(
    evidence: &[EvidenceAnchor],
    category: FindingCategory,
    last_frame: usize,
) -> (usize, usize, String, String) {
    if let Some(anchor) = evidence.first() {
        match anchor {
            EvidenceAnchor::FrameRange {
                start_frame,
                end_frame,
                value,
                unit,
                ..
            } => {
                let s = (*start_frame).min(last_frame);
                let e = (*end_frame).min(last_frame);
                let metric = if matches!(category, FindingCategory::RuledOut) {
                    "OK".to_owned()
                } else if unit.as_ref() == "%" {
                    format!("{value:+.1}%")
                } else {
                    format!("{value:.1} {unit}")
                };
                return (s, e, metric, format!("F{s}-{e}  verified"));
            }
            EvidenceAnchor::FilteredAggregate {
                sample_count,
                value,
                unit,
                ..
            } => {
                let metric = if unit.as_ref() == "%" {
                    format!("{value:+.1}%")
                } else {
                    format!("{value:.1} {unit}")
                };
                return (
                    0,
                    last_frame,
                    metric,
                    format!("{sample_count} samples  verified"),
                );
            }
            EvidenceAnchor::PointMeasurement { value, unit, label } => {
                return (
                    0,
                    last_frame,
                    format!("{value:.1} {unit}"),
                    format!("{label}  verified"),
                );
            }
        }
    }
    let badge = match category {
        FindingCategory::RuledOut => "OK",
        FindingCategory::NextCheck => "Check",
        FindingCategory::Limitation => "Note",
        FindingCategory::Observed => "Flag",
    };
    (0, last_frame, badge.to_owned(), "verified".to_owned())
}

fn generate_share_token(session_id: i64, report_sha256: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0_u128, |d| d.as_nanos());
    let mut hasher = Sha256::new();
    hasher.update(session_id.to_le_bytes());
    hasher.update(report_sha256.as_bytes());
    hasher.update(nanos.to_le_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(32);
    for b in &digest[..16] {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn normalize_register(requested: Option<&str>, fallback: &str) -> ReadingRegister {
    requested
        .and_then(ReadingRegister::parse)
        .or_else(|| ReadingRegister::parse(fallback))
        .unwrap_or(ReadingRegister::Technical)
}

pub(crate) async fn load_session_and_analysis(
    public_id: &str,
) -> laravel::Result<(SessionDetailRow, Session, SessionAnalysis)> {
    let row = db::table(diagnostic_sessions::TABLE)
        .select([
            diagnostic_sessions::ID,
            diagnostic_sessions::PUBLIC_ID,
            diagnostic_sessions::VEHICLE_ID,
            diagnostic_sessions::BUILD_PROFILE_ID,
            diagnostic_sessions::TITLE,
            diagnostic_sessions::ORIGINAL_FILENAME,
            diagnostic_sessions::SOURCE_FORMAT,
            diagnostic_sessions::FRAME_COUNT,
            diagnostic_sessions::CHANNEL_COUNT,
            diagnostic_sessions::DURATION_MS,
            diagnostic_sessions::RAW_BLOB_ID,
            diagnostic_sessions::NORMALIZED_BLOB_ID,
            diagnostic_sessions::ANALYSIS_BLOB_ID,
        ])
        .filter(col(diagnostic_sessions::PUBLIC_ID).eq(public_id))
        .first::<SessionDetailRow>()
        .await?
        .or_abort(404)?;

    hydrate_session_and_analysis(row).await
}

async fn load_session_and_analysis_by_pk(
    pk: i64,
) -> laravel::Result<(SessionDetailRow, Session, SessionAnalysis)> {
    let row = db::table(diagnostic_sessions::TABLE)
        .select([
            diagnostic_sessions::ID,
            diagnostic_sessions::PUBLIC_ID,
            diagnostic_sessions::VEHICLE_ID,
            diagnostic_sessions::BUILD_PROFILE_ID,
            diagnostic_sessions::TITLE,
            diagnostic_sessions::ORIGINAL_FILENAME,
            diagnostic_sessions::SOURCE_FORMAT,
            diagnostic_sessions::FRAME_COUNT,
            diagnostic_sessions::CHANNEL_COUNT,
            diagnostic_sessions::DURATION_MS,
            diagnostic_sessions::RAW_BLOB_ID,
            diagnostic_sessions::NORMALIZED_BLOB_ID,
            diagnostic_sessions::ANALYSIS_BLOB_ID,
        ])
        .filter(col(diagnostic_sessions::ID).eq(pk))
        .first::<SessionDetailRow>()
        .await?
        .or_abort(404)?;

    hydrate_session_and_analysis(row).await
}

async fn hydrate_session_and_analysis(
    row: SessionDetailRow,
) -> laravel::Result<(SessionDetailRow, Session, SessionAnalysis)> {
    let raw_sha256 = lookup_blob_sha256(row.raw_blob_id).await?;
    let analysis_sha256 = lookup_blob_sha256(row.analysis_blob_id).await?;
    let store = BlobStore::from_env();
    let raw_bytes = store.get(&raw_sha256)?;
    let session = if SourceFormat::parse(&row.source_format) == Some(SourceFormat::Csv) {
        parse_csv(Cursor::new(&raw_bytes))?
    } else {
        parse_tc(&raw_bytes)?
    };
    let analysis_bytes = store.get(&analysis_sha256)?;
    let analysis: SessionAnalysis = serde_json::from_slice(&analysis_bytes)?;

    Ok((row, session, analysis))
}

fn map_trim_bins(bins: &[veda_core::TrimBin]) -> Vec<TrimBinView> {
    bins.iter()
        .map(|b| TrimBinView {
            label: b.label.to_string(),
            sample_count: b.sample_count,
            mean_stft: format!("{:+.1}", b.mean_stft),
            mean_ltft: format!("{:+.1}", b.mean_ltft),
            mean_total: format!("{:+.1}%", b.mean_total),
            anomaly: b.mean_total.abs() >= 10.0,
        })
        .collect()
}

fn build_deterministic_summary(analysis: &SessionAnalysis, register: ReadingRegister) -> String {
    if register == ReadingRegister::Plain {
        let mut parts = Vec::new();
        if let Some(first) = analysis.trim_by_airflow.first() {
            let direction = if first.mean_total >= 10.0 {
                format!(
                    "adding {:+.1}% extra fuel at low airflow, which suggests unmetered air entering the intake or weak fuel delivery",
                    first.mean_total
                )
            } else if first.mean_total <= -10.0 {
                format!(
                    "removing {:+.1}% fuel at low airflow because the mixture is running rich",
                    first.mean_total
                )
            } else {
                format!(
                    "keeping fuel correction near normal ({:+.1}%) at low airflow",
                    first.mean_total
                )
            };
            parts.push(format!(
                "The engine computer is {direction} across {} closed-loop samples",
                first.sample_count
            ));
        }
        if let Some(last) = analysis.trim_by_airflow.last()
            && analysis.trim_by_airflow.len() > 1
        {
            parts.push(format!(
                "At higher airflow, fuel correction moves to {:+.1}%",
                last.mean_total
            ));
        }
        if let Some(koeo) = &analysis.koeo_map_baro {
            if koeo.abs_delta > 4.0 {
                parts.push(format!(
                    "Before cranking, the intake pressure sensor ({:.1} kilopascals) disagrees with outside air pressure ({:.1} kilopascals) by {:.1} kilopascals",
                    koeo.primary_mean, koeo.reference_mean, koeo.abs_delta
                ));
            } else {
                parts.push(format!(
                    "Before cranking, the intake pressure sensor ({:.1} kilopascals) matches outside air pressure ({:.1} kilopascals)",
                    koeo.primary_mean, koeo.reference_mean
                ));
            }
        }
        if let Some(frp) = &analysis.frp_peak {
            parts.push(format!(
                "Highest measured fuel rail pressure was {:.0} kilopascals",
                frp.value
            ));
        }
        return if parts.is_empty() {
            format!(
                "Loaded {} recorded frames ({} in closed-loop fuel control). Pick any channel to inspect the drive.",
                analysis.frame_count, analysis.closed_loop_frames
            )
        } else {
            format!("{}.", parts.join(". "))
        };
    }

    let mut parts = Vec::new();
    if let Some(first) = analysis.trim_by_airflow.first() {
        parts.push(format!(
            "Total fuel trim averages {:+.1}% in {} ({} closed-loop frames)",
            first.mean_total, first.label, first.sample_count
        ));
    }
    if let Some(last) = analysis.trim_by_airflow.last()
        && analysis.trim_by_airflow.len() > 1
    {
        parts.push(format!(
            "and shifts to {:+.1}% in {}",
            last.mean_total, last.label
        ));
    }
    if let Some(koeo) = &analysis.koeo_map_baro {
        parts.push(format!(
            "KOEO MAP ({:.1} kPa) tracks Baro ({:.1} kPa, delta {:.1} kPa)",
            koeo.primary_mean, koeo.reference_mean, koeo.abs_delta
        ));
    }
    if let Some(frp) = &analysis.frp_peak {
        parts.push(format!("Peak FRP {:.0} kPa", frp.value));
    }
    if parts.is_empty() {
        format!(
            "Parsed {} frames ({} closed-loop). Select any channel lane to inspect waveforms and scrub timestamps.",
            analysis.frame_count, analysis.closed_loop_frames
        )
    } else {
        format!("{}.", parts.join(". "))
    }
}

/// Exports a stored diagnostic session as `csv`, `json`, or `mf4`.
///
/// # Errors
///
/// Returns `404` if the session or format is unknown, or a [`laravel::Error`] on failure.
pub async fn sessions_export(
    RoutePath((id, format)): RoutePath<(String, String)>,
) -> laravel::Result<Response> {
    let row = db::table(diagnostic_sessions::TABLE)
        .select([
            diagnostic_sessions::ID,
            diagnostic_sessions::PUBLIC_ID,
            diagnostic_sessions::VEHICLE_ID,
            diagnostic_sessions::BUILD_PROFILE_ID,
            diagnostic_sessions::TITLE,
            diagnostic_sessions::ORIGINAL_FILENAME,
            diagnostic_sessions::SOURCE_FORMAT,
            diagnostic_sessions::FRAME_COUNT,
            diagnostic_sessions::CHANNEL_COUNT,
            diagnostic_sessions::DURATION_MS,
            diagnostic_sessions::RAW_BLOB_ID,
            diagnostic_sessions::NORMALIZED_BLOB_ID,
            diagnostic_sessions::ANALYSIS_BLOB_ID,
        ])
        .filter(col(diagnostic_sessions::PUBLIC_ID).eq(&id))
        .first::<SessionDetailRow>()
        .await?
        .or_abort(404)?;

    let raw_sha256 = lookup_blob_sha256(row.raw_blob_id).await?;
    let raw_bytes = BlobStore::from_env().get(&raw_sha256)?;
    let session: Session = if SourceFormat::parse(&row.source_format) == Some(SourceFormat::Csv) {
        parse_csv(Cursor::new(&raw_bytes))?
    } else {
        parse_tc(&raw_bytes)?
    };

    let export_fmt = ExportFormat::parse(&format).ok_or_else(|| laravel::abort(404))?;
    let payload: Vec<u8> = match export_fmt {
        ExportFormat::Csv => export_csv_string(&session)?.into_bytes(),
        ExportFormat::Json => export_json_string(&session)?.into_bytes(),
        ExportFormat::Mf4 => export_mdf4(&session)?,
    };

    let disposition = format!(
        "attachment; filename=\"veda-session-{id}.{}\"",
        export_fmt.as_str()
    );
    let mut response = Response::new(laravel::axum::body::Body::from(payload));
    let _ = response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(export_fmt.content_type()),
    );
    if let Ok(cd) = HeaderValue::from_str(&disposition) {
        let _ = response
            .headers_mut()
            .insert(header::CONTENT_DISPOSITION, cd);
    }
    Ok(response)
}

async fn load_vehicle_views() -> laravel::Result<Vec<VehicleView>> {
    let rows = db::table(vehicles::TABLE)
        .select([
            vehicles::PUBLIC_ID,
            vehicles::NAME,
            vehicles::MAKE,
            vehicles::MODEL,
            vehicles::YEAR,
            vehicles::PROTOCOL,
        ])
        .order_by(col(vehicles::ID).desc())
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
                id: r.public_id,
                name: r.name,
                summary,
                protocol: r.protocol.to_ascii_uppercase(),
            }
        })
        .collect())
}

pub(crate) async fn upsert_blob_record(
    sha256: &str,
    byte_size: u64,
    storage_path: &str,
) -> laravel::Result<i64> {
    if let Some(existing) = db::table(telemetry_blobs::TABLE)
        .select([telemetry_blobs::ID, telemetry_blobs::SHA256])
        .filter(col(telemetry_blobs::SHA256).eq(sha256))
        .first::<BlobRow>()
        .await?
    {
        return Ok(existing.id);
    }

    let now = current_timestamp_string();
    let values = Values::new()
        .set(telemetry_blobs::SHA256, sha256)
        .set(
            telemetry_blobs::BYTE_SIZE,
            i64::try_from(byte_size).unwrap_or(i64::MAX),
        )
        .set(telemetry_blobs::STORAGE_PATH, storage_path)
        .set(telemetry_blobs::CREATED_AT, now.clone())
        .set(telemetry_blobs::UPDATED_AT, now);

    match db::table(telemetry_blobs::TABLE)
        .insert_get_id(values, telemetry_blobs::ID)
        .await
    {
        Ok(id) => Ok(id),
        Err(err) => {
            if let Some(existing) = db::table(telemetry_blobs::TABLE)
                .select([telemetry_blobs::ID, telemetry_blobs::SHA256])
                .filter(col(telemetry_blobs::SHA256).eq(sha256))
                .first::<BlobRow>()
                .await?
            {
                return Ok(existing.id);
            }
            Err(err)
        }
    }
}

pub(crate) async fn lookup_blob_sha256(blob_id: i64) -> laravel::Result<String> {
    let row = db::table(telemetry_blobs::TABLE)
        .select([telemetry_blobs::ID, telemetry_blobs::SHA256])
        .filter(col(telemetry_blobs::ID).eq(blob_id))
        .first::<BlobRow>()
        .await?
        .or_abort(404)?;
    Ok(row.sha256)
}

async fn render_upload_error(message: &str) -> laravel::Result<Response> {
    let vehicles = load_vehicle_views().await?;
    let rendered = view(
        views::SESSIONS_NEW,
        data! { vehicles => vehicles, error => Some(message.to_owned()) },
    );
    Ok((StatusCode::UNPROCESSABLE_ENTITY, rendered).into_response())
}

fn parse_uploaded_session(
    filename: &str,
    raw_bytes: &[u8],
) -> Result<(SourceFormat, Session), String> {
    if SourceFormat::from_filename(filename) == Some(SourceFormat::Csv) {
        parse_csv(Cursor::new(raw_bytes))
            .map(|s| (SourceFormat::Csv, s))
            .map_err(|err| format!("Could not parse CSV recording: {err}"))
    } else {
        parse_tc(raw_bytes)
            .map(|s| (SourceFormat::Tc, s))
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

pub(crate) fn current_timestamp_string() -> String {
    laravel::now().to_string()
}
