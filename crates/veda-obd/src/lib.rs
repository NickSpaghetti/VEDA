#![forbid(unsafe_code)]

//! Sans-I/O live OBD-II, ISO 15765-2 (ISO-TP), and raw-CAN VCI transport library for VEDA.
//!
//! Designed so raw-CAN adapters (`KingPro` / Launch `EasyDiag` 4 VCI, future `SocketCAN`) and
//! command-level adapters (future ELM327 / STN including pre-2008 K-Line / J1850) share
//! one clean [`ObdTransport`] boundary.

pub mod error;
pub mod isotp;
pub mod kingpro;
pub mod obd;
pub mod transport;

pub use error::ObdError;
pub use isotp::IsoTpChannel;
pub use obd::{
    LiveSanityCheckResult, Mode01Pid, OBD2_FUNCTIONAL_TX_ID, PCM_PHYSICAL_RX_ID,
    PCM_PHYSICAL_TX_ID, RedactedVin, query_mode01_pid, query_mode09_vin, read_uds_did,
    run_live_sanity_check,
};
pub use transport::{
    ByteStream, CanBus, CanFilter, CanFrame, CanTransport, MockByteStream, MockCanTransport,
    ObdTransport,
};
