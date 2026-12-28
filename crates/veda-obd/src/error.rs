//! Typed error definitions for `veda-obd`.

use std::fmt;
use std::io;

/// Error returned by OBD-II, ISO-TP, or VCI transport operations.
#[derive(Debug)]
pub enum ObdError {
    /// Underlying I/O or socket failure.
    Io(io::Error),
    /// Outer VCI frame checksum did not match.
    ChecksumMismatch {
        /// Expected checksum byte.
        expected: u8,
        /// Actual checksum byte received on the wire.
        actual: u8,
    },
    /// Dongle returned a negative acknowledgement frame (for example `01 23 21`).
    Nack {
        /// Sequence number from the NACK payload.
        seq: u8,
        /// Two-byte NACK reason code.
        code: [u8; 2],
    },
    /// VCI is locked and requires Layer 1 unlock before CAN operations (`67 04`).
    Locked,
    /// VCI requires pin-mux / transceiver initialization (`27 01 60 01`) before opening CAN (`67 01 ff 01`).
    PinMuxRequired,
    /// Timed out waiting for a response from the dongle or vehicle ECU.
    Timeout {
        /// Short label describing the operation that timed out.
        operation: &'static str,
    },
    /// Unexpected or malformed protocol response.
    Protocol(String),
    /// Uploaded or pulled `DiagnoseLog` was malformed or missing required frames.
    InvalidLog(String),
    /// ISO 15765-2 framing or reassembly error.
    IsoTp(String),
    /// Requested hardware or platform transport is unsupported.
    UnsupportedHardware(String),
}

impl From<io::Error> for ObdError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

impl fmt::Display for ObdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "transport I/O error: {err}"),
            Self::ChecksumMismatch { expected, actual } => {
                write!(
                    f,
                    "frame checksum mismatch: expected 0x{expected:02X}, got 0x{actual:02X}"
                )
            }
            Self::Nack { seq, code } => {
                write!(
                    f,
                    "adapter NACK for seq 0x{seq:02X}: {:02X} {:02X}",
                    code[0], code[1]
                )
            }
            Self::Locked => write!(
                f,
                "adapter is locked (67 04): run Layer 1 unlock before CAN commands"
            ),
            Self::PinMuxRequired => write!(
                f,
                "adapter requires pin-mux initialization (27 01 60 01) before opening CAN"
            ),
            Self::Timeout { operation } => write!(f, "timed out waiting for {operation}"),
            Self::Protocol(msg) => write!(f, "protocol error: {msg}"),
            Self::InvalidLog(msg) => write!(f, "invalid DiagnoseLog: {msg}"),
            Self::IsoTp(msg) => write!(f, "ISO-TP error: {msg}"),
            Self::UnsupportedHardware(msg) => write!(f, "unsupported hardware: {msg}"),
        }
    }
}

impl std::error::Error for ObdError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}
