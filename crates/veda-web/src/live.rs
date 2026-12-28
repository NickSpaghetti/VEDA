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
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use laravel::db::{self, FromRow, col};
use laravel::view::{View, view};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use veda_core::data_pack::SignalDefPackEntry;
use veda_core::locator::LocatorDirective;
use veda_obd::kingpro::{KingProSession, UnlockBlobs};
use veda_obd::{
    CanBus, CanFilter, CanTransport, CrashSafeCsvRecorder, Elm327Transport, IsoTpChannel,
    LiveAdapterKind, LiveChannelSpec, LivePreset, LiveSampleFrame, LiveSource, ObdPollingSource,
    ReplaySource,
};

use crate::handlers::{ingest_raw_csv_session, load_session_and_analysis};
use crate::kingpro::{
    CONFIG_KEY_BT_ADDRESS, KINGPRO_PLUGIN_ID, SECRET_KEY_AUTH_TOKEN, SECRET_KEY_SW_LOAD,
};
use crate::plugins::{
    load_decrypted_plugin_secret, load_enabled_data_packs, load_plugin_plain_config,
};
use crate::realtime::{LocatorDirectiveEvent, publish_locator_directives};
use crate::routes::{views, web};
use crate::schema::diagnostic_sessions;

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
    /// Generic Mode 01 preset: `"basic"`, `"fuel-trim"`, `"powertrain"`, or `"full"`.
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
}

fn default_bus() -> String {
    CanBus::HsCan500k.as_slug().to_owned()
}

fn default_preset() -> String {
    LivePreset::Basic.as_slug().to_owned()
}

const fn default_hz() -> f64 {
    2.0
}

const fn default_speed() -> f64 {
    1.0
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
    /// One decoded telemetry sample frame.
    Frame {
        /// Elapsed milliseconds since capture start.
        timestamp_ms: u64,
        /// Map of channel display name to decoded physical value.
        values: std::collections::BTreeMap<String, f64>,
        /// Total frames recorded so far.
        frames_written: usize,
    },
    /// Capture stopped cleanly (and optionally persisted to the Session Library).
    Stopped {
        /// Total frames recorded.
        frames_written: usize,
        /// Saved session public ID (`ses_...`), if ingested.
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
            Self::Frame { .. } => "frame",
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

struct ActiveWorker {
    adapter: String,
    csv_path: PathBuf,
    stop_flag: Arc<AtomicBool>,
    frames_written: Arc<AtomicUsize>,
    channels: Arc<Mutex<Vec<LiveChannelSpec>>>,
    error_slot: Arc<Mutex<Option<String>>>,
    handle: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct LiveRuntime {
    active: Option<ActiveWorker>,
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

#[derive(Debug, Clone, Serialize)]
struct SignalPackChoice {
    id: String,
    name: String,
    signal_count: usize,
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
            "signal_packs": signal_packs,
            "saved_kingpro_bt": saved_bt,
            "status": status,
            "routes": {
                "events": web::LIVE_EVENTS,
                "start": web::LIVE_START,
                "stop": web::LIVE_STOP,
                "status": web::LIVE_STATUS,
            },
        }),
    ))
}

/// Returns the current live capture status (`GET /live/status`).
pub async fn live_status() -> Response {
    reap_and_persist_finished_worker().await;
    Json(snapshot_status()).into_response()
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
        return json_error(
            StatusCode::BAD_REQUEST,
            "preset must be 'basic', 'fuel-trim', 'powertrain', or 'full'",
        );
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

    let signal_defs = match resolve_signal_defs(
        input.data_pack_id.as_deref(),
        &input.bus,
        input.domain.as_deref(),
    )
    .await
    {
        Ok(defs) => defs,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, &msg),
    };

    match launch_live_worker(adapter, &input, bus, preset, signal_defs).await {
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

async fn launch_live_worker(
    adapter: LiveAdapterKind,
    input: &LiveStartInput,
    bus: CanBus,
    preset: LivePreset,
    signal_defs: Vec<SignalDefPackEntry>,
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

    let handle = match adapter {
        LiveAdapterKind::Replay => {
            let target = input.target.trim();
            if target.is_empty() {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "select a session to replay in target".to_owned(),
                ));
            }
            let (_row, session, _analysis) =
                load_session_and_analysis(target).await.map_err(|e| {
                    (
                        StatusCode::NOT_FOUND,
                        format!("failed to load session '{target}': {e}"),
                    )
                })?;
            spawn_replay_worker(
                session,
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
                signal_defs,
                input.hz,
                input.max_frames,
                csv_path.clone(),
                Arc::clone(&stop_flag),
                Arc::clone(&frames_written),
                Arc::clone(&channels_slot),
                Arc::clone(&error_slot),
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
                signal_defs,
                input.hz,
                input.max_frames,
                csv_path.clone(),
                Arc::clone(&stop_flag),
                Arc::clone(&frames_written),
                Arc::clone(&channels_slot),
                Arc::clone(&error_slot),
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
        handle: Some(handle),
    })
}

/// Stops the active live capture, flushes the crash-safe CSV, and saves it into the Session Library (`POST /live/stop`).
pub async fn live_stop() -> Response {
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
                match ingest_raw_csv_session(&filename, &title, &bytes).await {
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

async fn resolve_signal_defs(
    data_pack_id: Option<&str>,
    bus: &str,
    domain: Option<&str>,
) -> Result<Vec<SignalDefPackEntry>, String> {
    let Some(pack_id) = data_pack_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(Vec::new());
    };
    let packs = load_enabled_data_packs()
        .await
        .map_err(|e| format!("failed to load enabled data packs: {e}"))?;
    let Some(pack) = packs.into_iter().find(|p| p.manifest.id == pack_id) else {
        return Err(format!("enabled data pack '{pack_id}' was not found"));
    };
    let active_bus = bus.trim().to_ascii_lowercase();
    let norm_domain = domain
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    Ok(pack
        .signal_defs
        .into_iter()
        .filter(|sig| sig.effective_bus().eq_ignore_ascii_case(&active_bus))
        .filter(|sig| {
            norm_domain.as_ref().is_none_or(|want| {
                sig.domain
                    .as_deref()
                    .is_some_and(|have| have.eq_ignore_ascii_case(want))
            })
        })
        .collect())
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
    speed: f64,
    max_frames: Option<usize>,
    csv_path: PathBuf,
    stop_flag: Arc<AtomicBool>,
    frames_written: Arc<AtomicUsize>,
    channels_slot: Arc<Mutex<Vec<LiveChannelSpec>>>,
    error_slot: Arc<Mutex<Option<String>>>,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let mut source = ReplaySource::from_session(&session, speed);
        run_source_loop(
            LiveAdapterKind::Replay.as_str(),
            &mut source,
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
    signal_defs: Vec<SignalDefPackEntry>,
    hz: f64,
    max_frames: Option<usize>,
    csv_path: PathBuf,
    stop_flag: Arc<AtomicBool>,
    frames_written: Arc<AtomicUsize>,
    channels_slot: Arc<Mutex<Vec<LiveChannelSpec>>>,
    error_slot: Arc<Mutex<Option<String>>>,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let elm = match Elm327Transport::connect_and_init(
            &target,
            bus,
            Duration::from_secs(5),
            Duration::from_secs(3),
        ) {
            Ok(e) => e,
            Err(e) => {
                record_worker_error(&error_slot, e.to_string());
                return;
            }
        };
        let mut source =
            ObdPollingSource::new(elm, preset.pids().to_vec(), hz).with_signal_defs(signal_defs);
        run_source_loop(
            LiveAdapterKind::Elm327.as_str(),
            &mut source,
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
    signal_defs: Vec<SignalDefPackEntry>,
    hz: f64,
    max_frames: Option<usize>,
    csv_path: PathBuf,
    stop_flag: Arc<AtomicBool>,
    frames_written: Arc<AtomicUsize>,
    channels_slot: Arc<Mutex<Vec<LiveChannelSpec>>>,
    error_slot: Arc<Mutex<Option<String>>>,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let filter = CanFilter::for_signal_defs(&signal_defs);
        let session = match KingProSession::connect_and_open_can(
            &target,
            &blobs,
            bus,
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
        let isotp = IsoTpChannel::new(session);
        let mut source =
            ObdPollingSource::new(isotp, preset.pids().to_vec(), hz).with_signal_defs(signal_defs);
        run_source_loop(
            LiveAdapterKind::Kingpro.as_str(),
            &mut source,
            max_frames,
            &csv_path,
            &stop_flag,
            &frames_written,
            &channels_slot,
            &error_slot,
        );
        let mut session = source.into_inner().into_inner();
        let _ = session.close_can();
    })
}

#[allow(clippy::too_many_arguments)]
fn run_source_loop<S: LiveSource>(
    adapter: &str,
    source: &mut S,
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

    while !stop_flag.load(Ordering::Relaxed)
        && max_frames.is_none_or(|limit| recorder.frames_written() < limit)
    {
        match source.next_frame() {
            Ok(Some(frame)) => {
                if let Err(e) = recorder.write_frame(&frame) {
                    record_worker_error(error_slot, e.to_string());
                    break;
                }
                let count = recorder.frames_written();
                frames_written.store(count, Ordering::Relaxed);
                maybe_emit_locator_anomaly(&frame, &mut last_locator_push);
                let _ = live_hub().send(LiveStreamEvent::Frame {
                    timestamp_ms: frame.timestamp_ms,
                    values: frame.values,
                    frames_written: count,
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
