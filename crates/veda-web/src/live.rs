//! Live OBD-II, UDS, and Replay telemetry streaming endpoints for `veda-web`.
//!
//! Streams `LiveSampleFrame`s over Server-Sent Events (`GET /live/events`) to an embedded
//! rolling `uPlot` dashboard (`GET /live`), records every frame through [`CrashSafeCsvRecorder`],
//! saves completed captures directly into the VEDA Session Library, and emits throttled
//! 3D Engine Locator focus directives on live anomalies.

use std::convert::Infallible;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use async_stream::stream;
use axum::Json;
use axum::http::{StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use laravel::db::{self, FromRow, Values, col};
use laravel::view::{View, view};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use veda_core::data_pack::{DataPack, SignalDefPackEntry};
use veda_core::locator::LocatorDirective;
use veda_core::vin::DecodedVin;
use veda_obd::kingpro::{KingProSession, UnlockBlobs};
use veda_obd::{
    CanBus, CanFilter, CanTransport, CrashSafeCsvRecorder, Elm327Transport, ElmChipKind,
    GuidedCapturePhase, IsoTpChannel, LiveAdapterKind, LiveChannelSpec, LivePreset,
    LiveSampleFrame, LiveSource, Mode01Pid, Obd2DtcMode, ObdPollingSource, ObdTransport,
    PCM_PHYSICAL_RX_ID, PCM_PHYSICAL_TX_ID, PresetRecommendation, RawFrameRecord, ReplaySource,
    SkippedSignalNote, TapObdTransport, TransportProfile, UdsDtcRecord, build_capture_plan,
    evaluate_guided_phase, open_elm327_stream, query_mode09_vin_fingerprint, query_obd2_dtcs,
    query_supported_mode01_pids, query_uds_dtcs_by_status_mask, recommend_presets_for_dtcs,
};

use crate::handlers::{
    ingest_raw_csv_session, load_session_and_analysis, resolve_live_vin_suggestion, vin_hmac_key,
};
use crate::kingpro::{
    CONFIG_KEY_BT_ADDRESS, KINGPRO_PLUGIN_ID, SECRET_KEY_AUTH_TOKEN, SECRET_KEY_SW_LOAD,
};
use crate::plugins::{
    load_decrypted_plugin_secret, load_enabled_data_packs, load_plugin_plain_config,
};
use crate::public_id;
use crate::realtime::{LocatorDirectiveEvent, publish_locator_directives};
use crate::routes::{views, web};
use crate::schema::{diagnostic_sessions, vehicles};

/// Bounded SSE broadcast capacity so memory remains flat inside the 64 MiB container budget.
const LIVE_BROADCAST_CAPACITY: usize = 128;

/// Minimum interval between live 3D Engine Locator anomaly focus broadcasts.
const LOCATOR_BROADCAST_COOLDOWN: Duration = Duration::from_secs(3);

/// 3D Engine Locator node ID for upstream Bank 1 Sensor 1 oxygen sensor / fuel-trim anomalies.
const LOCATOR_NODE_O2_UPSTREAM: &str = "b1s1-o2";
/// 3D Engine Locator node ID for turbocharger / high-boost anomalies.
const LOCATOR_NODE_TURBOCHARGER: &str = "turbocharger";
/// Event origin label for live telemetry anomaly directives.
const LOCATOR_SOURCE_LIVE: &str = "live";

/// ISO 14229-1 UDS `0x19 0x02` status mask requesting only real faults (excluding `0x10`/`0x40`
/// `testNotCompleted*` non-fault monitor-not-run records).
const UDS_ACTIVE_FAULT_STATUS_MASK: u8 = 0x8F;

/// Request body for `POST /live/scan`.
#[derive(Debug, Deserialize)]
pub struct LiveScanInput {
    /// Adapter backend: `"replay"`, `"elm327"`, or `"kingpro"`.
    pub adapter: String,
    /// BT MAC, TCP `host:port`, serial device path, or empty for `replay`.
    #[serde(default)]
    pub target: String,
    /// Target CAN bus profile: `"hs-can"` or `"ms-can"`.
    #[serde(default = "default_bus")]
    pub bus: String,
}

/// Request body for `POST /live/probe`.
#[derive(Debug, Deserialize)]
pub struct LiveProbeInput {
    /// Adapter backend: `"replay"`, `"elm327"`, or `"kingpro"`.
    pub adapter: String,
    /// BT MAC, TCP `host:port`, serial device path, or empty for `replay`.
    #[serde(default)]
    pub target: String,
    /// Target CAN bus profile: `"hs-can"` or `"ms-can"`.
    #[serde(default = "default_bus")]
    pub bus: String,
    /// Service mode: `"01"` (OBD-II Mode 01 PID) or `"22"` (UDS Mode 22 DID).
    pub mode: String,
    /// Hex PID (2 chars, e.g. `"0C"`) or DID (4 chars, e.g. `"F40C"`).
    pub code: String,
}

/// Request body for `POST /live/start`.
#[derive(Debug, Deserialize)]
pub struct LiveStartInput {
    /// Adapter backend: `"replay"`, `"elm327"`, or `"kingpro"`.
    pub adapter: String,
    /// Existing session ID (`ses_...`) for `replay`, or BT MAC / TCP `host:port` / serial path.
    #[serde(default)]
    pub target: String,
    /// Target CAN bus profile: `"hs-can"` or `"ms-can"`.
    #[serde(default = "default_bus")]
    pub bus: String,
    /// Generic Mode 01 preset: `"baseline"`, `"fuel-trim"`, `"misfire"`, `"boost-fuel"`,
    /// `"evap"`, `"cooling"`, `"charging"`, `"basic"`, `"powertrain"`, or `"full"`.
    #[serde(default = "default_preset")]
    pub preset: String,
    /// Optional enabled Tier-1 Data Pack slug supplying extra `[[signal_defs]]`.
    #[serde(default)]
    pub data_pack_id: Option<String>,
    /// Optional diagnostic domain filter for `[[signal_defs]]`.
    #[serde(default)]
    pub domain: Option<String>,
    /// Target polling frequency in Hz (`0.2..=20.0`).
    #[serde(default = "default_hz")]
    pub hz: f64,
    /// Replay speed multiplier (`1.0` real-time, `0.0` instant).
    #[serde(default = "default_speed")]
    pub speed: f64,
    /// Optional frame cap before auto-stopping.
    #[serde(default)]
    pub max_frames: Option<usize>,
    /// Enable guided 5-second KOEO parity start and preset drive cues (default `true`).
    #[serde(default = "default_guided")]
    pub guided: bool,
    /// Optional subset of Mode 01 PID bytes selected in the Advanced channel drawer.
    #[serde(default)]
    pub custom_pids: Option<Vec<u8>>,
}

fn default_bus() -> String {
    CanBus::HsCan500k.as_slug().to_owned()
}

fn default_preset() -> String {
    LivePreset::Baseline.as_slug().to_owned()
}

const fn default_hz() -> f64 {
    1.5
}

const fn default_speed() -> f64 {
    1.0
}

const fn default_guided() -> bool {
    true
}

/// Event pushed over `GET /live/events`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LiveStreamEvent {
    /// Channel list announced when a capture starts or when a client connects mid-stream.
    Channels {
        /// Active adapter slug.
        adapter: String,
        /// Ordered channel metadata.
        channels: Vec<LiveChannelSpec>,
    },
    /// Resolved capture plan (active bus, skipped unsupported PIDs, OEM notes, drive cues).
    Plan {
        /// Active preset slug.
        preset: String,
        /// Active single CAN bus slug (`hs-can` or `ms-can`).
        active_bus: String,
        /// Mode 01 PIDs skipped because the ECU reported them unsupported.
        skipped_mode01_pids: Vec<String>,
        /// OEM signals skipped due to bus or poll-rate budget limits.
        skipped_oem_signals: Vec<SkippedSignalNote>,
        /// Plain-English notes (fallbacks, `veda plugin import-obdb` tip).
        notes: Vec<String>,
        /// Preset-specific plain-English driving cues shown after the 5s KOEO window.
        drive_cues: Vec<String>,
    },
    /// One decoded telemetry sample frame.
    Frame {
        /// Elapsed milliseconds since capture start.
        timestamp_ms: u64,
        /// Map of channel display name to decoded physical value.
        values: std::collections::BTreeMap<String, f64>,
        /// Total frames recorded so far.
        frames_written: usize,
        /// Guided KOEO parity or drive-cue state when `guided` mode is active.
        guided_phase: Option<GuidedCapturePhase>,
        /// Smoothed live sample rate in Hz measured across recent frames.
        #[serde(skip_serializing_if = "Option::is_none")]
        actual_hz: Option<f64>,
    },
    /// One redacted and decoded raw TX/RX frame for the collapsible Raw Inspector drawer.
    RawFrame(RawFrameRecord),
    /// Capture stopped cleanly (and optionally persisted to the Session Library).
    Stopped {
        /// Total frames recorded.
        frames_written: usize,
        /// Saved session public ID, if ingested.
        session_id: Option<String>,
        /// Link to the saved session workbench, if ingested.
        session_url: Option<String>,
    },
    /// Capture halted due to a transport or protocol error.
    Error {
        /// Human-readable error detail.
        message: String,
    },
}

impl LiveStreamEvent {
    /// Canonical SSE `event:` name for this variant.
    #[must_use]
    pub const fn event_name(&self) -> &'static str {
        match self {
            Self::Channels { .. } => "channels",
            Self::Plan { .. } => "plan",
            Self::Frame { .. } => "frame",
            Self::RawFrame(_) => "raw_frame",
            Self::Stopped { .. } => "stopped",
            Self::Error { .. } => "error",
        }
    }
}

/// JSON status snapshot returned by `GET /live/status`.
#[derive(Debug, Clone, Serialize)]
pub struct LiveStatusSnapshot {
    /// Whether a live capture worker is currently running.
    pub running: bool,
    /// Active or most recent adapter slug.
    pub adapter: Option<String>,
    /// Active channel specifications.
    pub channels: Vec<LiveChannelSpec>,
    /// Frames written in the current or most recent capture.
    pub frames_written: usize,
    /// Most recent error message, if any.
    pub last_error: Option<String>,
    /// Saved session ID from the most recent completed capture, if any.
    pub last_session_id: Option<String>,
    /// Saved session workbench URL from the most recent completed capture, if any.
    pub last_session_url: Option<String>,
}

/// Optional request body for `POST /live/stop`.
#[derive(Debug, Default, Deserialize)]
pub struct LiveStopInput {
    /// When `true`, holds the completed CSV for the `/live` Save modal instead of auto-ingesting.
    #[serde(default)]
    pub defer_save: bool,
}

/// Inline `+ Add Vehicle` payload submitted from the `/live` Save modal.
#[derive(Debug, Deserialize)]
pub struct LiveNewVehicleInput {
    /// Vehicle display name (e.g. `"2013 Ford Escape 1.6L"`).
    pub name: String,
    /// Optional make.
    #[serde(default)]
    pub make: Option<String>,
    /// Optional model.
    #[serde(default)]
    pub model: Option<String>,
    /// Optional model year.
    #[serde(default)]
    pub year: Option<i64>,
    /// Optional notes.
    #[serde(default)]
    pub notes: Option<String>,
}

/// Request body for `POST /live/save`.
#[derive(Debug, Deserialize)]
pub struct LiveSaveInput {
    /// Session title entered in the Save modal.
    pub title: String,
    /// Optional existing vehicle `public_id` selected in the picker.
    #[serde(default)]
    pub vehicle_public_id: Option<String>,
    /// Optional inline new vehicle to create and link to this session.
    #[serde(default)]
    pub new_vehicle: Option<LiveNewVehicleInput>,
}

type CapturedVinInfo = (String, DecodedVin);

struct ActiveWorker {
    adapter: String,
    csv_path: PathBuf,
    stop_flag: Arc<AtomicBool>,
    frames_written: Arc<AtomicUsize>,
    channels: Arc<Mutex<Vec<LiveChannelSpec>>>,
    error_slot: Arc<Mutex<Option<String>>>,
    vin_slot: Arc<Mutex<Option<CapturedVinInfo>>>,
    handle: Option<JoinHandle<()>>,
}

struct PendingLiveCapture {
    adapter: String,
    csv_bytes: Vec<u8>,
    frames_written: usize,
    vin_info: Option<CapturedVinInfo>,
}

#[derive(Default)]
struct LiveRuntime {
    active: Option<ActiveWorker>,
    pending_save: Option<PendingLiveCapture>,
    last_adapter: Option<String>,
    last_channels: Vec<LiveChannelSpec>,
    last_frames_written: usize,
    last_error: Option<String>,
    last_session_id: Option<String>,
    last_session_url: Option<String>,
    capture_seq: u64,
}

static LIVE_HUB: OnceLock<broadcast::Sender<LiveStreamEvent>> = OnceLock::new();
static LIVE_RUNTIME: OnceLock<Mutex<LiveRuntime>> = OnceLock::new();

fn live_hub() -> &'static broadcast::Sender<LiveStreamEvent> {
    LIVE_HUB.get_or_init(|| {
        let (tx, _rx) = broadcast::channel(LIVE_BROADCAST_CAPACITY);
        tx
    })
}

fn live_runtime() -> &'static Mutex<LiveRuntime> {
    LIVE_RUNTIME.get_or_init(|| Mutex::new(LiveRuntime::default()))
}

#[derive(Debug, Clone, FromRow, Serialize)]
struct SessionChoiceRow {
    public_id: String,
    title: String,
    frame_count: i64,
}

#[derive(Debug, Clone, FromRow, Serialize)]
struct VehicleChoiceRow {
    public_id: String,
    name: String,
}

#[derive(Debug, FromRow)]
struct VehiclePkRow {
    id: i64,
}

#[derive(Debug, Clone, Serialize)]
struct SignalPackChoice {
    id: String,
    name: String,
    signal_count: usize,
}

#[derive(Debug, Clone, Serialize)]
struct PresetPidChoice {
    byte: u8,
    name: String,
    unit: String,
}

#[derive(Debug, Clone, Serialize)]
struct GuidedPresetChoice {
    slug: &'static str,
    display_name: &'static str,
    domains: &'static [&'static str],
    drive_cues: &'static [&'static str],
    pids: Vec<PresetPidChoice>,
}

/// Renders the live OBD-II and UDS telemetry streaming dashboard (`GET /live`).
///
/// # Errors
/// Returns [`laravel::Error`] if database queries or template rendering fail.
pub async fn live_index() -> laravel::Result<View> {
    let sessions: Vec<SessionChoiceRow> = db::table(diagnostic_sessions::TABLE)
        .select([
            diagnostic_sessions::PUBLIC_ID,
            diagnostic_sessions::TITLE,
            diagnostic_sessions::FRAME_COUNT,
        ])
        .order_by(col(diagnostic_sessions::ID).desc())
        .limit(25)
        .get::<SessionChoiceRow>()
        .await
        .unwrap_or_default();

    let vehicles_list: Vec<VehicleChoiceRow> = db::table(vehicles::TABLE)
        .select([vehicles::PUBLIC_ID, vehicles::NAME])
        .order_by(col(vehicles::ID).desc())
        .limit(100)
        .get::<VehicleChoiceRow>()
        .await
        .unwrap_or_default();

    let packs = load_enabled_data_packs().await.unwrap_or_default();
    let signal_packs: Vec<SignalPackChoice> = packs
        .into_iter()
        .filter(|p| !p.signal_defs.is_empty())
        .map(|p| SignalPackChoice {
            id: p.manifest.id,
            name: p.manifest.name,
            signal_count: p.signal_defs.len(),
        })
        .collect();

    let guided_presets: Vec<GuidedPresetChoice> = LivePreset::guided_presets()
        .iter()
        .map(|&p| GuidedPresetChoice {
            slug: p.as_slug(),
            display_name: p.display_name(),
            domains: p.domains(),
            drive_cues: p.drive_cues(),
            pids: p
                .pids()
                .iter()
                .map(|&pid| PresetPidChoice {
                    byte: pid.pid_byte(),
                    name: pid.canonical_name().to_owned(),
                    unit: pid.unit().to_owned(),
                })
                .collect(),
        })
        .collect();

    let saved_bt = load_plugin_plain_config(KINGPRO_PLUGIN_ID, CONFIG_KEY_BT_ADDRESS)
        .await
        .ok()
        .flatten()
        .unwrap_or_default();

    reap_and_persist_finished_worker().await;
    let status = snapshot_status();

    Ok(view(
        views::LIVE_INDEX,
        serde_json::json!({
            "page_title": "Live Telemetry",
            "sessions": sessions,
            "vehicles": vehicles_list,
            "signal_packs": signal_packs,
            "guided_presets": guided_presets,
            "saved_kingpro_bt": saved_bt,
            "status": status,
            "routes": {
                "events": web::LIVE_EVENTS,
                "start": web::LIVE_START,
                "stop": web::LIVE_STOP,
                "status": web::LIVE_STATUS,
                "scan": web::LIVE_SCAN,
                "probe": web::LIVE_PROBE,
                "save": web::LIVE_SAVE,
                "download": web::LIVE_DOWNLOAD,
            },
        }),
    ))
}

/// Returns the current live capture status (`GET /live/status`).
pub async fn live_status() -> Response {
    reap_and_persist_finished_worker().await;
    Json(snapshot_status()).into_response()
}

#[derive(Debug, Serialize)]
struct LiveScanResponse {
    stored_dtcs: Vec<String>,
    pending_dtcs: Vec<String>,
    permanent_dtcs: Vec<String>,
    uds_dtcs: Vec<UdsDtcRecord>,
    recommended_presets: Vec<PresetRecommendation>,
}

/// Scans active, pending, permanent OBD-II and UDS `0x19` (`0x8F`) DTCs and recommends
/// matching generic capture presets (`POST /live/scan`).
pub async fn live_scan(Json(input): Json<LiveScanInput>) -> Response {
    let Some(adapter) = LiveAdapterKind::from_slug(&input.adapter) else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "adapter must be 'replay', 'elm327', or 'kingpro'",
        );
    };
    let Some(bus) = CanBus::from_slug(&input.bus) else {
        return json_error(StatusCode::BAD_REQUEST, "bus must be 'hs-can' or 'ms-can'");
    };

    if adapter == LiveAdapterKind::Replay {
        return (
            StatusCode::OK,
            Json(LiveScanResponse {
                stored_dtcs: Vec::new(),
                pending_dtcs: Vec::new(),
                permanent_dtcs: Vec::new(),
                uds_dtcs: Vec::new(),
                recommended_presets: recommend_presets_for_dtcs(&[]),
            }),
        )
            .into_response();
    }

    let result = match adapter {
        LiveAdapterKind::Elm327 => {
            let target = input.target.trim().to_owned();
            if target.is_empty() {
                return json_error(
                    StatusCode::BAD_REQUEST,
                    "enter an ELM327 target before scanning DTCs",
                );
            }
            tokio::task::spawn_blocking(move || {
                let mut elm = Elm327Transport::connect_and_init(
                    &target,
                    bus,
                    Duration::from_secs(5),
                    Duration::from_secs(3),
                )
                .map_err(|e| e.to_string())?;
                scan_transport_dtcs(&mut elm, Duration::from_secs(2))
            })
            .await
            .unwrap_or_else(|e| Err(format!("scan task failed: {e}")))
        }
        LiveAdapterKind::Kingpro => {
            let target = match resolve_kingpro_target(&input.target).await {
                Ok(t) => t,
                Err((st, msg)) => return json_error(st, &msg),
            };
            let blobs = match load_kingpro_unlock_blobs().await {
                Ok(b) => b,
                Err(msg) => return json_error(StatusCode::BAD_REQUEST, &msg),
            };
            tokio::task::spawn_blocking(move || {
                let session = KingProSession::connect_and_open_can(
                    &target,
                    &blobs,
                    bus,
                    CanFilter::obd2_responses(),
                    Duration::from_secs(5),
                    Duration::from_secs(3),
                )
                .map_err(|e| e.to_string())?;
                let mut isotp = IsoTpChannel::new(session);
                let res = scan_transport_dtcs(&mut isotp, Duration::from_secs(2));
                let mut session = isotp.into_inner();
                let _ = session.close_can();
                res
            })
            .await
            .unwrap_or_else(|e| Err(format!("scan task failed: {e}")))
        }
        LiveAdapterKind::Replay => unreachable!(),
    };

    match result {
        Ok(doc) => (StatusCode::OK, Json(doc)).into_response(),
        Err(msg) => json_error(StatusCode::BAD_GATEWAY, &msg),
    }
}

fn scan_transport_dtcs<T: ObdTransport>(
    transport: &mut T,
    timeout: Duration,
) -> Result<LiveScanResponse, String> {
    let mut any_ok = false;
    let mut last_err: Option<String> = None;

    let mut run_mode = |mode: Obd2DtcMode| -> Vec<String> {
        match query_obd2_dtcs(
            transport,
            PCM_PHYSICAL_TX_ID,
            PCM_PHYSICAL_RX_ID,
            mode,
            timeout,
        ) {
            Ok(v) => {
                any_ok = true;
                v
            }
            Err(e) => {
                last_err = Some(e.to_string());
                Vec::new()
            }
        }
    };
    let stored = run_mode(Obd2DtcMode::Stored);
    let pending = run_mode(Obd2DtcMode::Pending);
    let permanent = run_mode(Obd2DtcMode::Permanent);
    let uds = match query_uds_dtcs_by_status_mask(
        transport,
        PCM_PHYSICAL_TX_ID,
        PCM_PHYSICAL_RX_ID,
        UDS_ACTIVE_FAULT_STATUS_MASK,
        timeout,
    ) {
        Ok(v) => {
            any_ok = true;
            v
        }
        Err(e) => {
            last_err = Some(e.to_string());
            Vec::new()
        }
    };

    if !any_ok {
        return Err(last_err
            .unwrap_or_else(|| "ECU did not respond to any OBD-II or UDS DTC query".to_owned()));
    }

    let mut all_codes: Vec<String> = stored
        .iter()
        .chain(pending.iter())
        .chain(permanent.iter())
        .cloned()
        .collect();
    for rec in &uds {
        if rec.test_failed || rec.pending || rec.confirmed || rec.warning_indicator {
            all_codes.push(rec.code.clone());
        }
    }
    let refs: Vec<&str> = all_codes.iter().map(String::as_str).collect();
    let recommended_presets = recommend_presets_for_dtcs(&refs);

    Ok(LiveScanResponse {
        stored_dtcs: stored,
        pending_dtcs: pending,
        permanent_dtcs: permanent,
        uds_dtcs: uds,
        recommended_presets,
    })
}

/// Parses a Mode 01 PID (`"0C"` / `"0x0C"`) or UDS Mode 22 DID (`"F40C"` / `"0xF40C"`)
/// into the request payload bytes without regular expressions.
fn build_probe_payload(mode: &str, code: &str) -> Result<Vec<u8>, String> {
    let service_str = mode
        .trim()
        .trim_start_matches("0x")
        .trim_start_matches("0X");
    let hex_str = code
        .trim()
        .trim_start_matches("0x")
        .trim_start_matches("0X");
    if hex_str.is_empty() || !hex_str.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(
            "Probe code must be hexadecimal (e.g. 0C for Mode 01 or F40C for Mode 22)".to_owned(),
        );
    }
    match service_str {
        "01" | "1" => {
            if hex_str.len() > 2 {
                return Err("Mode 01 PID must be 1 byte (e.g. 0C)".to_owned());
            }
            let pid = u8::from_str_radix(hex_str, 16)
                .map_err(|_| "Invalid Mode 01 PID hex".to_owned())?;
            Ok(vec![0x01, pid])
        }
        "22" => {
            if hex_str.len() > 4 {
                return Err("UDS Mode 22 DID must be 2 bytes (e.g. F40C)".to_owned());
            }
            let did = u16::from_str_radix(hex_str, 16)
                .map_err(|_| "Invalid UDS Mode 22 DID hex".to_owned())?;
            let [hi, lo] = did.to_be_bytes();
            Ok(vec![0x22, hi, lo])
        }
        _ => Err("mode must be '01' (OBD-II Mode 01) or '22' (UDS Mode 22)".to_owned()),
    }
}

fn run_blocking_probe(
    adapter: LiveAdapterKind,
    target: &str,
    blobs: Option<UnlockBlobs>,
    bus: CanBus,
    payload: &[u8],
) -> Result<Vec<RawFrameRecord>, String> {
    let mut captured = Vec::new();
    match adapter {
        LiveAdapterKind::Elm327 => {
            let stream =
                open_elm327_stream(target, Duration::from_secs(5)).map_err(|e| e.to_string())?;
            let mut elm = Elm327Transport::new(stream).with_timeout(Duration::from_secs(3));
            elm.initialize().map_err(|e| e.to_string())?;
            elm.switch_bus(bus).map_err(|e| e.to_string())?;
            let mut tapped = TapObdTransport::new(elm, bus, |rec| {
                let _ = live_hub().send(LiveStreamEvent::RawFrame(rec.clone()));
                captured.push(rec);
            });
            tapped
                .request_payload(
                    PCM_PHYSICAL_TX_ID,
                    PCM_PHYSICAL_RX_ID,
                    payload,
                    Duration::from_secs(3),
                )
                .map_err(|e| e.to_string())?;
            Ok(captured)
        }
        LiveAdapterKind::Kingpro => {
            let Some(blobs) = blobs else {
                return Err("Missing KingPro unlock blobs".to_owned());
            };
            let session = KingProSession::connect_and_open_can(
                target,
                &blobs,
                bus,
                CanFilter::obd2_responses(),
                Duration::from_secs(5),
                Duration::from_secs(3),
            )
            .map_err(|e| e.to_string())?;
            let isotp = IsoTpChannel::new(session);
            let mut tapped = TapObdTransport::new(isotp, bus, |rec| {
                let _ = live_hub().send(LiveStreamEvent::RawFrame(rec.clone()));
                captured.push(rec);
            });
            let res = tapped.request_payload(
                PCM_PHYSICAL_TX_ID,
                PCM_PHYSICAL_RX_ID,
                payload,
                Duration::from_secs(3),
            );
            let mut session = tapped.into_inner().into_inner();
            let _ = session.close_can();
            res.map_err(|e| e.to_string())?;
            Ok(captured)
        }
        LiveAdapterKind::Replay => Err("Ad-hoc probe requires hardware".to_owned()),
    }
}

/// Sends a single ad-hoc Mode 01 PID or UDS Mode 22 DID probe (`POST /live/probe`)
/// and broadcasts the redacted TX/RX frames to the Raw Inspector stream.
pub async fn live_probe(Json(input): Json<LiveProbeInput>) -> Response {
    let Some(adapter) = LiveAdapterKind::from_slug(&input.adapter) else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "adapter must be 'replay', 'elm327', or 'kingpro'",
        );
    };
    let Some(bus) = CanBus::from_slug(&input.bus) else {
        return json_error(StatusCode::BAD_REQUEST, "bus must be 'hs-can' or 'ms-can'");
    };
    let payload = match build_probe_payload(&input.mode, &input.code) {
        Ok(p) => p,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, &msg),
    };

    if adapter == LiveAdapterKind::Replay {
        return json_error(
            StatusCode::BAD_REQUEST,
            "Ad-hoc PID/DID probe requires a live hardware adapter (KingPro or ELM327)",
        );
    }

    if live_runtime().lock().is_ok_and(|g| g.active.is_some()) {
        return json_error(
            StatusCode::CONFLICT,
            "Stop the active capture before running an ad-hoc probe",
        );
    }

    let (target, blobs) = match adapter {
        LiveAdapterKind::Kingpro => {
            let resolved = match resolve_kingpro_target(&input.target).await {
                Ok(t) => t,
                Err((status, msg)) => return json_error(status, &msg),
            };
            let blobs = match load_kingpro_unlock_blobs().await {
                Ok(b) => b,
                Err(msg) => return json_error(StatusCode::BAD_REQUEST, &msg),
            };
            (resolved, Some(blobs))
        }
        LiveAdapterKind::Elm327 => {
            let target = input.target.trim().to_owned();
            if target.is_empty() {
                return json_error(
                    StatusCode::BAD_REQUEST,
                    "target is required for elm327 (e.g. 192.168.0.10:35000 or /dev/rfcomm0)",
                );
            }
            (target, None)
        }
        LiveAdapterKind::Replay => unreachable!(),
    };

    let result = tokio::task::spawn_blocking(move || {
        run_blocking_probe(adapter, &target, blobs, bus, &payload)
    })
    .await;

    match result {
        Ok(Ok(frames)) => (
            StatusCode::OK,
            Json(serde_json::json!({ "frames": frames })),
        )
            .into_response(),
        Ok(Err(msg)) => json_error(StatusCode::BAD_GATEWAY, &msg),
        Err(e) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

/// Streams live telemetry frames over Server-Sent Events (`GET /live/events`).
pub async fn live_events() -> Response {
    let mut rx = live_hub().subscribe();
    let initial = snapshot_status();

    let stream = stream! {
        if initial.running && !initial.channels.is_empty() {
            let init_ev = LiveStreamEvent::Channels {
                adapter: initial.adapter.unwrap_or_else(|| LOCATOR_SOURCE_LIVE.to_owned()),
                channels: initial.channels,
            };
            if let Ok(payload) = serde_json::to_string(&init_ev) {
                yield Ok::<Event, Infallible>(
                    Event::default().event(init_ev.event_name()).data(payload),
                );
            }
        }
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    if let Ok(payload) = serde_json::to_string(&ev) {
                        yield Ok::<Event, Infallible>(
                            Event::default().event(ev.event_name()).data(payload),
                        );
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    };

    Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(15))
                .text("keepalive"),
        )
        .into_response()
}

/// Starts a live telemetry capture (`POST /live/start`).
pub async fn live_start(Json(input): Json<LiveStartInput>) -> Response {
    let Some(adapter) = LiveAdapterKind::from_slug(&input.adapter) else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "adapter must be 'replay', 'elm327', or 'kingpro'",
        );
    };
    let Some(bus) = CanBus::from_slug(&input.bus) else {
        return json_error(StatusCode::BAD_REQUEST, "bus must be 'hs-can' or 'ms-can'");
    };
    let Some(preset) = LivePreset::from_slug(&input.preset) else {
        return json_error(StatusCode::BAD_REQUEST, "unsupported preset slug");
    };

    // Reap and persist any already-finished worker before checking if one is still running.
    reap_and_persist_finished_worker().await;
    if live_runtime()
        .lock()
        .is_ok_and(|guard| guard.active.is_some())
    {
        return json_error(
            StatusCode::CONFLICT,
            "a live capture is already running; stop it before starting another",
        );
    }

    let data_pack = match resolve_data_pack(input.data_pack_id.as_deref()).await {
        Ok(pack) => pack,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, &msg),
    };

    match launch_live_worker(adapter, &input, bus, preset, data_pack).await {
        Ok(worker) => {
            if let Ok(mut guard) = live_runtime().lock() {
                guard.last_error = None;
                guard.last_session_id = None;
                guard.last_session_url = None;
                guard.active = Some(worker);
            }
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "status": "started",
                    "adapter": adapter.as_str(),
                })),
            )
                .into_response()
        }
        Err((status, msg)) => json_error(status, &msg),
    }
}

async fn resolve_kingpro_target(input_target: &str) -> Result<String, (StatusCode, String)> {
    let target = if input_target.trim().is_empty() {
        load_plugin_plain_config(KINGPRO_PLUGIN_ID, CONFIG_KEY_BT_ADDRESS)
            .await
            .ok()
            .flatten()
            .unwrap_or_default()
    } else {
        input_target.trim().to_owned()
    };
    if target.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "configure a KingPro Bluetooth address in the setup wizard or enter target".to_owned(),
        ));
    }
    Ok(target)
}

async fn resolve_replay_session(target: &str) -> Result<veda_core::Session, (StatusCode, String)> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "select a session to replay in target".to_owned(),
        ));
    }
    let (_row, session, _analysis) = load_session_and_analysis(trimmed).await.map_err(|e| {
        (
            StatusCode::NOT_FOUND,
            format!("failed to load session '{trimmed}': {e}"),
        )
    })?;
    Ok(session)
}

async fn launch_live_worker(
    adapter: LiveAdapterKind,
    input: &LiveStartInput,
    bus: CanBus,
    preset: LivePreset,
    data_pack: Option<DataPack>,
) -> Result<ActiveWorker, (StatusCode, String)> {
    let capture_seq = next_capture_seq();
    let csv_path = std::env::temp_dir().join(format!(
        "veda-live-{}-{capture_seq}.csv",
        std::process::id()
    ));

    let stop_flag = Arc::new(AtomicBool::new(false));
    let frames_written = Arc::new(AtomicUsize::new(0));
    let channels_slot = Arc::new(Mutex::new(Vec::<LiveChannelSpec>::new()));
    let error_slot = Arc::new(Mutex::new(None::<String>));
    let vin_slot = Arc::new(Mutex::new(None::<CapturedVinInfo>));
    let guided_preset = input.guided.then_some(preset);
    let custom_pids = input.custom_pids.clone();
    let domain_filter = input.domain.clone();

    let handle = match adapter {
        LiveAdapterKind::Replay => {
            let session = resolve_replay_session(&input.target).await?;
            spawn_replay_worker(
                session,
                preset,
                guided_preset,
                input.speed,
                input.max_frames,
                csv_path.clone(),
                Arc::clone(&stop_flag),
                Arc::clone(&frames_written),
                Arc::clone(&channels_slot),
                Arc::clone(&error_slot),
            )
        }
        LiveAdapterKind::Elm327 => {
            let target = input.target.trim().to_owned();
            if target.is_empty() {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "enter an ELM327 target (TCP host:port, Bluetooth MAC, or serial path)"
                        .to_owned(),
                ));
            }
            spawn_elm327_worker(
                target,
                bus,
                preset,
                guided_preset,
                data_pack,
                domain_filter,
                custom_pids,
                input.hz,
                input.max_frames,
                csv_path.clone(),
                Arc::clone(&stop_flag),
                Arc::clone(&frames_written),
                Arc::clone(&channels_slot),
                Arc::clone(&error_slot),
                Arc::clone(&vin_slot),
            )
        }
        LiveAdapterKind::Kingpro => {
            let target = resolve_kingpro_target(&input.target).await?;
            let blobs = load_kingpro_unlock_blobs()
                .await
                .map_err(|msg| (StatusCode::BAD_REQUEST, msg))?;
            spawn_kingpro_worker(
                target,
                blobs,
                bus,
                preset,
                guided_preset,
                data_pack,
                domain_filter,
                custom_pids,
                input.hz,
                input.max_frames,
                csv_path.clone(),
                Arc::clone(&stop_flag),
                Arc::clone(&frames_written),
                Arc::clone(&channels_slot),
                Arc::clone(&error_slot),
                Arc::clone(&vin_slot),
            )
        }
    };

    Ok(ActiveWorker {
        adapter: adapter.as_str().to_owned(),
        csv_path,
        stop_flag,
        frames_written,
        channels: channels_slot,
        error_slot,
        vin_slot,
        handle: Some(handle),
    })
}

/// Stops the active live capture, flushes the crash-safe CSV, and either saves it
/// immediately or holds it for the `/live` Save modal when `defer_save` is `true` (`POST /live/stop`).
pub async fn live_stop(input: Option<Json<LiveStopInput>>) -> Response {
    let defer_save = input.is_some_and(|Json(v)| v.defer_save);
    let taken = {
        match live_runtime().lock() {
            Ok(mut guard) => guard.active.take(),
            Err(_) => None,
        }
    };

    let Some(worker) = taken else {
        let status = snapshot_status();
        return (
            StatusCode::OK,
            Json(serde_json::json!({
                "status": "stopped",
                "frames_written": status.frames_written,
                "session_id": status.last_session_id,
                "session_url": status.last_session_url,
            })),
        )
            .into_response();
    };

    if defer_save {
        let (frames, default_title, vin_match) = finalize_worker_deferred(worker).await;
        return (
            StatusCode::OK,
            Json(serde_json::json!({
                "status": if frames > 0 { "pending_save" } else { "stopped" },
                "frames_written": frames,
                "default_title": default_title,
                "vin_match": vin_match,
            })),
        )
            .into_response();
    }

    let (frames, session_id, session_url) = finalize_worker(worker, true).await;

    (
        StatusCode::OK,
        Json(serde_json::json!({
            "status": "stopped",
            "frames_written": frames,
            "session_id": session_id,
            "session_url": session_url,
        })),
    )
        .into_response()
}

async fn finalize_worker_deferred(
    mut worker: ActiveWorker,
) -> (usize, String, Option<crate::handlers::VinMatchSuggestion>) {
    worker.stop_flag.store(true, Ordering::SeqCst);
    if let Some(handle) = worker.handle.take() {
        let _ = tokio::task::spawn_blocking(move || {
            let _ = handle.join();
        })
        .await;
    }

    let frames = worker.frames_written.load(Ordering::Relaxed);
    let err_msg = worker.error_slot.lock().ok().and_then(|g| g.clone());
    let channels = worker
        .channels
        .lock()
        .ok()
        .map(|g| g.clone())
        .unwrap_or_default();
    let vin_info = worker.vin_slot.lock().ok().and_then(|g| g.clone());

    let csv_bytes = if frames > 0 {
        fs::read(&worker.csv_path).unwrap_or_default()
    } else {
        Vec::new()
    };
    let _ = fs::remove_file(&worker.csv_path);

    let vin_match = if let Some((ref fp, ref decoded)) = vin_info {
        resolve_live_vin_suggestion(fp, decoded).await.ok()
    } else {
        None
    };

    let default_title = match vin_match
        .as_ref()
        .and_then(|m| m.matched_vehicle_name.as_deref())
    {
        Some(vname) => format!("{vname} Live Capture"),
        None => format!("Live Capture ({})", worker.adapter),
    };

    if let Ok(mut guard) = live_runtime().lock() {
        guard.last_adapter = Some(worker.adapter.clone());
        guard.last_channels = channels;
        guard.last_frames_written = frames;
        guard.last_error = err_msg;
        guard.pending_save = if frames > 0 && !csv_bytes.is_empty() {
            Some(PendingLiveCapture {
                adapter: worker.adapter,
                csv_bytes,
                frames_written: frames,
                vin_info,
            })
        } else {
            None
        };
    }

    let _ = live_hub().send(LiveStreamEvent::Stopped {
        frames_written: frames,
        session_id: None,
        session_url: None,
    });

    (frames, default_title, vin_match)
}

/// Saves the pending live capture with a custom title and vehicle assignment (`POST /live/save`).
pub async fn live_save(Json(input): Json<LiveSaveInput>) -> Response {
    let pending = {
        match live_runtime().lock() {
            Ok(mut guard) => guard.pending_save.take(),
            Err(_) => None,
        }
    };
    let Some(pending) = pending else {
        return json_error(StatusCode::NOT_FOUND, "No pending live capture to save.");
    };

    let title = input.title.trim();
    let title = if title.is_empty() {
        format!("Live Capture ({})", pending.adapter)
    } else {
        title.to_owned()
    };

    let vehicle_id = match resolve_or_create_save_vehicle(
        input.vehicle_public_id.as_deref(),
        input.new_vehicle.as_ref(),
        pending.vin_info.as_ref(),
    )
    .await
    {
        Ok(id) => id,
        Err(msg) => {
            if let Ok(mut guard) = live_runtime().lock() {
                guard.pending_save = Some(pending);
            }
            return json_error(StatusCode::BAD_REQUEST, &msg);
        }
    };

    let filename = format!("live_{}.csv", pending.adapter);
    match ingest_raw_csv_session(&filename, &title, vehicle_id, &pending.csv_bytes).await {
        Ok(Ok(id)) => {
            let url = web::session_url(&id);
            if let Ok(mut guard) = live_runtime().lock() {
                guard.last_session_id = Some(id.clone());
                guard.last_session_url = Some(url.clone());
            }
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "status": "saved",
                    "frames_written": pending.frames_written,
                    "session_id": id,
                    "session_url": url,
                })),
            )
                .into_response()
        }
        Ok(Err(msg)) => json_error(StatusCode::BAD_REQUEST, &msg),
        Err(e) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

async fn resolve_or_create_save_vehicle(
    vehicle_public_id: Option<&str>,
    new_vehicle: Option<&LiveNewVehicleInput>,
    vin_info: Option<&CapturedVinInfo>,
) -> Result<Option<i64>, String> {
    if let Some(nv) = new_vehicle {
        let name = nv.name.trim();
        if name.is_empty() {
            return Err("Vehicle name is required.".to_owned());
        }
        let now = crate::handlers::current_timestamp_string();
        let mut vals = Values::new()
            .set(vehicles::PUBLIC_ID, public_id::new_vehicle_id())
            .set(vehicles::NAME, name.to_owned())
            .set(
                vehicles::MAKE,
                nv.make
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            )
            .set(
                vehicles::MODEL,
                nv.model
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            )
            .set(vehicles::YEAR, nv.year)
            .set(vehicles::PROTOCOL, "obd2")
            .set(
                vehicles::NOTES,
                nv.notes
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            )
            .set(vehicles::CREATED_AT, now.clone())
            .set(vehicles::UPDATED_AT, now);
        if let Some((fp, decoded)) = vin_info {
            vals = vals
                .set(vehicles::VIN_FINGERPRINT, fp.clone())
                .set(vehicles::VIN_PREFIX, decoded.masked_prefix.clone())
                .set(vehicles::VIN_WMI, decoded.wmi.clone());
        }
        let pk = db::table(vehicles::TABLE)
            .insert_get_id(vals, vehicles::ID)
            .await
            .map_err(|e| format!("Could not create vehicle: {e}"))?;
        return Ok(Some(pk));
    }

    let Some(pid) = vehicle_public_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let row = db::table(vehicles::TABLE)
        .select([vehicles::ID])
        .filter(col(vehicles::PUBLIC_ID).eq(pid))
        .first::<VehiclePkRow>()
        .await
        .map_err(|e| format!("Could not look up vehicle: {e}"))?;
    Ok(row.map(|r| r.id))
}

/// Downloads the pending live capture CSV (`GET /live/download`).
pub async fn live_download() -> Response {
    let bytes = live_runtime()
        .lock()
        .ok()
        .and_then(|g| g.pending_save.as_ref().map(|p| p.csv_bytes.clone()));
    match bytes {
        Some(csv) if !csv.is_empty() => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"veda_live_capture.csv\"",
                ),
            ],
            csv,
        )
            .into_response(),
        _ => json_error(
            StatusCode::NOT_FOUND,
            "No pending live capture CSV available.",
        ),
    }
}

async fn finalize_worker(
    mut worker: ActiveWorker,
    request_stop: bool,
) -> (usize, Option<String>, Option<String>) {
    if request_stop {
        worker.stop_flag.store(true, Ordering::SeqCst);
    }
    if let Some(handle) = worker.handle.take() {
        let _ = tokio::task::spawn_blocking(move || {
            let _ = handle.join();
        })
        .await;
    }

    let frames = worker.frames_written.load(Ordering::Relaxed);
    let err_msg = worker.error_slot.lock().ok().and_then(|g| g.clone());
    let channels = worker
        .channels
        .lock()
        .ok()
        .map(|g| g.clone())
        .unwrap_or_default();

    let (session_id, session_url) = if frames > 0 {
        match fs::read(&worker.csv_path) {
            Ok(bytes) if !bytes.is_empty() => {
                let title = format!("Live Capture ({})", worker.adapter);
                let filename = format!("live_{}.csv", worker.adapter);
                match ingest_raw_csv_session(&filename, &title, None, &bytes).await {
                    Ok(Ok(id)) => {
                        let url = web::session_url(&id);
                        (Some(id), Some(url))
                    }
                    _ => (None, None),
                }
            }
            _ => (None, None),
        }
    } else {
        (None, None)
    };
    let _ = fs::remove_file(&worker.csv_path);

    if let Ok(mut guard) = live_runtime().lock() {
        guard.last_adapter = Some(worker.adapter);
        guard.last_channels = channels;
        guard.last_frames_written = frames;
        guard.last_error = err_msg;
        guard.last_session_id.clone_from(&session_id);
        guard.last_session_url.clone_from(&session_url);
    }

    let _ = live_hub().send(LiveStreamEvent::Stopped {
        frames_written: frames,
        session_id: session_id.clone(),
        session_url: session_url.clone(),
    });

    (frames, session_id, session_url)
}

async fn reap_and_persist_finished_worker() {
    let finished = {
        match live_runtime().lock() {
            Ok(mut guard) => {
                let is_done = guard
                    .active
                    .as_ref()
                    .and_then(|w| w.handle.as_ref())
                    .is_some_and(JoinHandle::is_finished);
                if is_done { guard.active.take() } else { None }
            }
            Err(_) => None,
        }
    };
    if let Some(worker) = finished {
        let _ = finalize_worker(worker, false).await;
    }
}

fn next_capture_seq() -> u64 {
    if let Ok(mut guard) = live_runtime().lock() {
        guard.capture_seq = guard.capture_seq.saturating_add(1);
        guard.capture_seq
    } else {
        1
    }
}

fn snapshot_status() -> LiveStatusSnapshot {
    if let Ok(guard) = live_runtime().lock() {
        if let Some(ref w) = guard.active {
            let is_running = w.handle.as_ref().is_some_and(|h| !h.is_finished());
            let channels = w
                .channels
                .lock()
                .ok()
                .map(|g| g.clone())
                .unwrap_or_default();
            let err = w.error_slot.lock().ok().and_then(|g| g.clone());
            return LiveStatusSnapshot {
                running: is_running,
                adapter: Some(w.adapter.clone()),
                channels,
                frames_written: w.frames_written.load(Ordering::Relaxed),
                last_error: err,
                last_session_id: guard.last_session_id.clone(),
                last_session_url: guard.last_session_url.clone(),
            };
        }
        return LiveStatusSnapshot {
            running: false,
            adapter: guard.last_adapter.clone(),
            channels: guard.last_channels.clone(),
            frames_written: guard.last_frames_written,
            last_error: guard.last_error.clone(),
            last_session_id: guard.last_session_id.clone(),
            last_session_url: guard.last_session_url.clone(),
        };
    }
    LiveStatusSnapshot {
        running: false,
        adapter: None,
        channels: Vec::new(),
        frames_written: 0,
        last_error: None,
        last_session_id: None,
        last_session_url: None,
    }
}

async fn resolve_data_pack(data_pack_id: Option<&str>) -> Result<Option<DataPack>, String> {
    let packs = load_enabled_data_packs()
        .await
        .map_err(|e| format!("failed to load enabled data packs: {e}"))?;
    let Some(pack_id) = data_pack_id.map(str::trim).filter(|s| !s.is_empty()) else {
        // Automatically enrich with the first enabled Data Pack that defines [[signal_defs]].
        return Ok(packs.into_iter().find(|p| !p.signal_defs.is_empty()));
    };
    if pack_id.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    packs
        .into_iter()
        .find(|p| p.manifest.id == pack_id)
        .map(Some)
        .ok_or_else(|| format!("enabled data pack '{pack_id}' was not found"))
}

fn filter_mode01_by_custom(pids: Vec<Mode01Pid>, custom_pids: Option<&[u8]>) -> Vec<Mode01Pid> {
    let Some(allowed) = custom_pids.filter(|s| !s.is_empty()) else {
        return pids;
    };
    let filtered: Vec<Mode01Pid> = pids
        .into_iter()
        .filter(|p| allowed.contains(&p.pid_byte()))
        .collect();
    if filtered.is_empty() {
        LivePreset::Baseline.pids().to_vec()
    } else {
        filtered
    }
}

fn filter_oem_by_domain(
    signals: Vec<SignalDefPackEntry>,
    domain_filter: Option<&str>,
) -> Vec<SignalDefPackEntry> {
    let Some(want) = domain_filter
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
    else {
        return signals;
    };
    signals
        .into_iter()
        .filter(|sig| {
            sig.domain
                .as_deref()
                .is_some_and(|have| have.eq_ignore_ascii_case(&want))
        })
        .collect()
}

fn broadcast_capture_plan(plan: &veda_obd::ResolvedCapturePlan) {
    let _ = live_hub().send(LiveStreamEvent::Plan {
        preset: plan.preset.as_slug().to_owned(),
        active_bus: plan.active_bus.as_slug().to_owned(),
        skipped_mode01_pids: plan.skipped_mode01_pids.clone(),
        skipped_oem_signals: plan.skipped_oem_signals.clone(),
        notes: plan.notes.clone(),
        drive_cues: plan
            .preset
            .drive_cues()
            .iter()
            .map(|&s| s.to_owned())
            .collect(),
    });
}

async fn load_kingpro_unlock_blobs() -> Result<UnlockBlobs, String> {
    let auth_hex = load_decrypted_plugin_secret(KINGPRO_PLUGIN_ID, SECRET_KEY_AUTH_TOKEN)
        .await
        .map_err(|e| format!("failed to read KingPro auth secret: {e}"))?
        .ok_or_else(|| {
            "KingPro unlock blobs are not configured yet; run the KingPro Setup Wizard first"
                .to_owned()
        })?;
    let sw_hex = load_decrypted_plugin_secret(KINGPRO_PLUGIN_ID, SECRET_KEY_SW_LOAD)
        .await
        .map_err(|e| format!("failed to read KingPro sw_load secret: {e}"))?
        .ok_or_else(|| {
            "KingPro unlock blobs are not configured yet; run the KingPro Setup Wizard first"
                .to_owned()
        })?;
    UnlockBlobs::from_hex_pair(&auth_hex, &sw_hex).map_err(|e| e.to_string())
}

#[allow(clippy::too_many_arguments)]
fn spawn_replay_worker(
    session: veda_core::Session,
    preset: LivePreset,
    guided_preset: Option<LivePreset>,
    speed: f64,
    max_frames: Option<usize>,
    csv_path: PathBuf,
    stop_flag: Arc<AtomicBool>,
    frames_written: Arc<AtomicUsize>,
    channels_slot: Arc<Mutex<Vec<LiveChannelSpec>>>,
    error_slot: Arc<Mutex<Option<String>>>,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let plan = build_capture_plan(preset, TransportProfile::Replay, None, None, None);
        broadcast_capture_plan(&plan);
        let mut source = ReplaySource::from_session(&session, speed);
        run_source_loop(
            LiveAdapterKind::Replay.as_str(),
            &mut source,
            guided_preset,
            max_frames,
            &csv_path,
            &stop_flag,
            &frames_written,
            &channels_slot,
            &error_slot,
        );
    })
}

#[allow(clippy::too_many_arguments)]
fn spawn_elm327_worker(
    target: String,
    bus: CanBus,
    preset: LivePreset,
    guided_preset: Option<LivePreset>,
    data_pack: Option<DataPack>,
    domain_filter: Option<String>,
    custom_pids: Option<Vec<u8>>,
    hz: f64,
    max_frames: Option<usize>,
    csv_path: PathBuf,
    stop_flag: Arc<AtomicBool>,
    frames_written: Arc<AtomicUsize>,
    channels_slot: Arc<Mutex<Vec<LiveChannelSpec>>>,
    error_slot: Arc<Mutex<Option<String>>>,
    vin_slot: Arc<Mutex<Option<CapturedVinInfo>>>,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let stream = match open_elm327_stream(&target, Duration::from_secs(5)) {
            Ok(s) => s,
            Err(e) => {
                record_worker_error(&error_slot, e.to_string());
                return;
            }
        };
        let mut elm = Elm327Transport::new(stream).with_timeout(Duration::from_secs(3));
        if let Err(e) = elm.initialize() {
            record_worker_error(&error_slot, e.to_string());
            return;
        }
        let profile = if elm
            .adapter_info()
            .is_some_and(|i| i.chip == ElmChipKind::Stn)
        {
            TransportProfile::StnAscii
        } else {
            TransportProfile::Elm327Ascii
        };
        let pre_plan = build_capture_plan(preset, profile, Some(bus), None, data_pack.as_ref());
        if let Err(e) = elm.switch_bus(pre_plan.active_bus) {
            record_worker_error(&error_slot, e.to_string());
            return;
        }
        let supported = query_supported_mode01_pids(
            &mut elm,
            PCM_PHYSICAL_TX_ID,
            PCM_PHYSICAL_RX_ID,
            Duration::from_secs(2),
        )
        .ok();
        let hmac_key = vin_hmac_key();
        if let Ok(vin_info) = query_mode09_vin_fingerprint(
            &mut elm,
            PCM_PHYSICAL_TX_ID,
            PCM_PHYSICAL_RX_ID,
            hmac_key.as_bytes(),
            Duration::from_secs(2),
        ) && let Ok(mut guard) = vin_slot.lock()
        {
            *guard = Some(vin_info);
        }
        let plan = build_capture_plan(
            preset,
            profile,
            Some(bus),
            supported.as_ref(),
            data_pack.as_ref(),
        );
        broadcast_capture_plan(&plan);
        let pids = filter_mode01_by_custom(plan.mode01_pids, custom_pids.as_deref());
        let signals = filter_oem_by_domain(plan.oem_signals, domain_filter.as_deref());
        let tapped = TapObdTransport::new(elm, plan.active_bus, |rec| {
            let _ = live_hub().send(LiveStreamEvent::RawFrame(rec));
        });
        let mut source = ObdPollingSource::new(tapped, pids, hz).with_signal_defs(signals);
        run_source_loop(
            LiveAdapterKind::Elm327.as_str(),
            &mut source,
            guided_preset,
            max_frames,
            &csv_path,
            &stop_flag,
            &frames_written,
            &channels_slot,
            &error_slot,
        );
    })
}

#[allow(clippy::too_many_arguments)]
fn spawn_kingpro_worker(
    target: String,
    blobs: UnlockBlobs,
    bus: CanBus,
    preset: LivePreset,
    guided_preset: Option<LivePreset>,
    data_pack: Option<DataPack>,
    domain_filter: Option<String>,
    custom_pids: Option<Vec<u8>>,
    hz: f64,
    max_frames: Option<usize>,
    csv_path: PathBuf,
    stop_flag: Arc<AtomicBool>,
    frames_written: Arc<AtomicUsize>,
    channels_slot: Arc<Mutex<Vec<LiveChannelSpec>>>,
    error_slot: Arc<Mutex<Option<String>>>,
    vin_slot: Arc<Mutex<Option<CapturedVinInfo>>>,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let pre_plan = build_capture_plan(
            preset,
            TransportProfile::KingProRawCan,
            Some(bus),
            None,
            data_pack.as_ref(),
        );
        let candidate_signals: Vec<SignalDefPackEntry> = data_pack
            .as_ref()
            .map(|pack| {
                let domains = preset.domains();
                let active_bus_slug = pre_plan.active_bus.as_slug();
                let matched: Vec<_> = pack
                    .signal_defs
                    .iter()
                    .filter(|sig| sig.effective_bus().eq_ignore_ascii_case(active_bus_slug))
                    .filter(|sig| {
                        sig.domain
                            .as_deref()
                            .is_some_and(|d| domains.iter().any(|w| w.eq_ignore_ascii_case(d)))
                    })
                    .cloned()
                    .collect();
                filter_oem_by_domain(matched, domain_filter.as_deref())
            })
            .unwrap_or_default();
        let filter = CanFilter::for_signal_defs(&candidate_signals);
        let session = match KingProSession::connect_and_open_can(
            &target,
            &blobs,
            pre_plan.active_bus,
            filter,
            Duration::from_secs(5),
            Duration::from_secs(3),
        ) {
            Ok(s) => s,
            Err(e) => {
                record_worker_error(&error_slot, e.to_string());
                return;
            }
        };
        let mut isotp = IsoTpChannel::new(session);
        let supported = query_supported_mode01_pids(
            &mut isotp,
            PCM_PHYSICAL_TX_ID,
            PCM_PHYSICAL_RX_ID,
            Duration::from_secs(2),
        )
        .ok();
        let hmac_key = vin_hmac_key();
        if let Ok(vin_info) = query_mode09_vin_fingerprint(
            &mut isotp,
            PCM_PHYSICAL_TX_ID,
            PCM_PHYSICAL_RX_ID,
            hmac_key.as_bytes(),
            Duration::from_secs(2),
        ) && let Ok(mut guard) = vin_slot.lock()
        {
            *guard = Some(vin_info);
        }
        let plan = build_capture_plan(
            preset,
            TransportProfile::KingProRawCan,
            Some(bus),
            supported.as_ref(),
            data_pack.as_ref(),
        );
        broadcast_capture_plan(&plan);
        let pids = filter_mode01_by_custom(plan.mode01_pids, custom_pids.as_deref());
        let signals = filter_oem_by_domain(plan.oem_signals, domain_filter.as_deref());
        let tapped = TapObdTransport::new(isotp, plan.active_bus, |rec| {
            let _ = live_hub().send(LiveStreamEvent::RawFrame(rec));
        });
        let mut source = ObdPollingSource::new(tapped, pids, hz).with_signal_defs(signals);
        run_source_loop(
            LiveAdapterKind::Kingpro.as_str(),
            &mut source,
            guided_preset,
            max_frames,
            &csv_path,
            &stop_flag,
            &frames_written,
            &channels_slot,
            &error_slot,
        );
        let mut session = source.into_inner().into_inner().into_inner();
        let _ = session.close_can();
    })
}

#[allow(clippy::too_many_arguments)]
fn run_source_loop<S: LiveSource>(
    adapter: &str,
    source: &mut S,
    guided_preset: Option<LivePreset>,
    max_frames: Option<usize>,
    csv_path: &PathBuf,
    stop_flag: &AtomicBool,
    frames_written: &AtomicUsize,
    channels_slot: &Mutex<Vec<LiveChannelSpec>>,
    error_slot: &Mutex<Option<String>>,
) {
    let channels = source.channels().to_vec();
    if let Ok(mut guard) = channels_slot.lock() {
        guard.clone_from(&channels);
    }
    let _ = live_hub().send(LiveStreamEvent::Channels {
        adapter: adapter.to_owned(),
        channels: channels.clone(),
    });

    let mut recorder = match CrashSafeCsvRecorder::create(csv_path, channels) {
        Ok(r) => r,
        Err(e) => {
            record_worker_error(error_slot, e.to_string());
            return;
        }
    };

    let mut last_locator_push: Option<Instant> = None;
    let mut last_frame_at: Option<Instant> = None;
    let mut smoothed_hz: Option<f64> = None;

    while !stop_flag.load(Ordering::Relaxed)
        && max_frames.is_none_or(|limit| recorder.frames_written() < limit)
    {
        match source.next_frame() {
            Ok(Some(frame)) => {
                if let Err(e) = recorder.write_frame(&frame) {
                    record_worker_error(error_slot, e.to_string());
                    break;
                }
                let now = Instant::now();
                if let Some(prev) = last_frame_at {
                    let dt = now.duration_since(prev).as_secs_f64();
                    if dt > 0.001 {
                        let inst_hz = 1.0 / dt;
                        smoothed_hz = Some(match smoothed_hz {
                            Some(prev_hz) => prev_hz * 0.7 + inst_hz * 0.3,
                            None => inst_hz,
                        });
                    }
                }
                last_frame_at = Some(now);

                let count = recorder.frames_written();
                frames_written.store(count, Ordering::Relaxed);
                maybe_emit_locator_anomaly(&frame, &mut last_locator_push);
                let guided_phase =
                    guided_preset.map(|preset| evaluate_guided_phase(preset, &frame));
                let _ = live_hub().send(LiveStreamEvent::Frame {
                    timestamp_ms: frame.timestamp_ms,
                    values: frame.values,
                    frames_written: count,
                    guided_phase,
                    actual_hz: smoothed_hz.map(|hz| (hz * 10.0).round() / 10.0),
                });
            }
            Ok(None) => break,
            Err(e) => {
                record_worker_error(error_slot, e.to_string());
                break;
            }
        }
    }

    let total = recorder
        .finish()
        .unwrap_or_else(|_| frames_written.load(Ordering::Relaxed));
    if !stop_flag.load(Ordering::Relaxed) {
        let _ = live_hub().send(LiveStreamEvent::Stopped {
            frames_written: total,
            session_id: None,
            session_url: None,
        });
    }
}

fn record_worker_error(error_slot: &Mutex<Option<String>>, message: String) {
    if let Ok(mut guard) = error_slot.lock() {
        *guard = Some(message.clone());
    }
    let _ = live_hub().send(LiveStreamEvent::Error { message });
}

fn maybe_emit_locator_anomaly(frame: &LiveSampleFrame, last_push: &mut Option<Instant>) {
    if let Some(prev) = *last_push
        && prev.elapsed() < LOCATOR_BROADCAST_COOLDOWN
    {
        return;
    }

    let mut focus: Option<(&'static str, String)> = None;
    for (name, &val) in &frame.values {
        let lower = name.to_ascii_lowercase();
        if (lower.contains("stft") || lower.contains("ltft") || lower.contains("fuel trim"))
            && val.abs() > 15.0
        {
            focus = Some((
                LOCATOR_NODE_O2_UPSTREAM,
                format!("Live fuel trim anomaly: {name} = {val:.1}%"),
            ));
            break;
        }
        if (lower.contains("boost")
            || lower.contains("intake manifold absolute pressure")
            || lower.contains("intake map"))
            && val > 210.0
        {
            focus = Some((
                LOCATOR_NODE_TURBOCHARGER,
                format!("Live high boost reading: {name} = {val:.1}"),
            ));
            break;
        }
    }

    if let Some((node_id, note)) = focus {
        *last_push = Some(Instant::now());
        let _ = publish_locator_directives(LocatorDirectiveEvent {
            session_id: None,
            directives: vec![LocatorDirective::FocusNode {
                node_id: node_id.to_owned(),
                zoom: Some(1.1),
            }],
            note: Some(note),
            source: LOCATOR_SOURCE_LIVE.to_owned(),
        });
    }
}

fn json_error(status: StatusCode, message: &str) -> Response {
    (
        status,
        Json(serde_json::json!({
            "error": message,
        })),
    )
        .into_response()
}
