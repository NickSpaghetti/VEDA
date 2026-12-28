#![forbid(unsafe_code)]

//! Sans-I/O live OBD-II, ISO 15765-2 (ISO-TP), and raw-CAN VCI transport library for VEDA.
//!
//! Designed so raw-CAN adapters (`KingPro` / Launch `EasyDiag` 4 VCI, future `SocketCAN`) and
//! command-level adapters (ELM327 / `STN21xx` / STN2255 including pre-2008 K-Line / J1850) share
//! one clean [`ObdTransport`] boundary.

pub mod elm327;
pub mod error;
pub mod guided;
pub mod inspector;
pub mod isotp;
pub mod kingpro;
pub mod obd;
pub mod recorder;
pub mod replay;
pub mod tcp;
pub mod transport;
pub mod uds;

pub use elm327::{Elm327Transport, ElmAdapterInfo, ElmChipKind, parse_elm327_response};
pub use error::ObdError;
pub use guided::{
    BENCH_CHANNEL_TIERS, GuidedCapturePhase, KOEO_DURATION_MS, KoeoParityReadout,
    PresetRecommendation, RateBenchReport, RateBenchTier, ResolvedCapturePlan, SkippedSignalNote,
    TransportPollBudget, TransportProfile, build_capture_plan, evaluate_guided_phase,
    recommend_presets_for_dtcs, run_poll_rate_benchmark,
};
pub use inspector::{
    RawFrameDirection, RawFrameRecord, TapObdTransport, decode_obd_uds_summary, format_can_id,
    format_hex_bytes, redact_payload_hex, uds_nrc_label,
};
pub use isotp::IsoTpChannel;
pub use obd::{
    LiveSanityCheckResult, Mode01Pid, OBD2_FUNCTIONAL_TX_ID, PCM_PHYSICAL_RX_ID,
    PCM_PHYSICAL_TX_ID, RedactedVin, SupportedPidSet, query_mode01_pid, query_mode02_pid,
    query_mode09_vin, query_mode09_vin_fingerprint, query_supported_mode01_pids, read_uds_did,
    run_live_sanity_check,
};
pub use recorder::CrashSafeCsvRecorder;
pub use replay::{
    LiveAdapterKind, LiveChannelSpec, LivePreset, LiveSampleFrame, LiveSource, ObdPollingSource,
    ReplaySource,
};
pub use tcp::{TcpByteStream, looks_like_tcp_endpoint, open_elm327_stream};
pub use transport::{
    ByteStream, CanBus, CanFilter, CanFrame, CanTransport, MockByteStream, MockCanTransport,
    ObdTransport,
};
pub use uds::{
    Obd2DtcMode, UdsDtcRecord, decode_j2012_dtc, query_obd2_dtcs, query_uds_dtcs_by_status_mask,
};
