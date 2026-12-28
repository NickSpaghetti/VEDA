//! Sans-I/O raw CAN/OBD-II/UDS frame inspector, decoder, and secret redactor.
//!
//! Wraps any [`ObdTransport`] via [`TapObdTransport`] so live TX/RX traffic can be
//! inspected in `veda-web` without ever leaking adapter unlock blobs, adapter serial
//! numbers, or raw VIN bytes.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::error::ObdError;
use crate::obd::Mode01Pid;
use crate::transport::{CanBus, ObdTransport};

/// Direction of an observed OBD-II / UDS frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RawFrameDirection {
    /// Host-to-ECU request frame.
    Tx,
    /// ECU-to-host response frame.
    Rx,
}

/// Redacted and decoded raw frame emitted by [`TapObdTransport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawFrameRecord {
    /// Monotonic timestamp in milliseconds since capture start.
    pub timestamp_ms: u64,
    /// Active bus slug (e.g. `"hs-can"`, `"ms-can"`).
    pub bus: String,
    /// Formatted CAN arbitration identifier (e.g. `"0x7E0"`).
    pub can_id: String,
    /// Frame direction (`"tx"` or `"rx"`).
    pub direction: RawFrameDirection,
    /// Redacted space-separated uppercase hexadecimal bytes.
    pub hex: String,
    /// Inline plain-English OBD-II / UDS / NRC summary.
    pub decoded: String,
    /// `true` when sensitive bytes were masked before emission.
    pub redacted: bool,
}

/// Masks sensitive payload bytes (Layer 1 unlock blobs, VINs, ECU/adapter serials)
/// before any frame reaches logs, SSE streams, or UI exports.
///
/// Returns `(redacted_hex, was_redacted)`.
#[must_use]
pub fn redact_payload_hex(payload: &[u8]) -> (String, bool) {
    if is_layer1_unlock_or_adapter_secret(payload) {
        let prefix_len = payload.len().min(3);
        let mut out = format_hex_bytes(&payload[..prefix_len]);
        if payload.len() > prefix_len {
            let _ = write!(out, " [REDACTED {}B]", payload.len() - prefix_len);
        } else {
            out.push_str(" [REDACTED]");
        }
        return (out, true);
    }

    // Mode 09 PID 02 (VIN), PID 04 (CALID), PID 0A (ECU name/serial) responses.
    if payload.len() >= 2 && payload[0] == 0x49 && matches!(payload[1], 0x02 | 0x04 | 0x0A) {
        let prefix = format_hex_bytes(&payload[..2]);
        let label = if payload[1] == 0x02 {
            "REDACTED_VIN"
        } else {
            "REDACTED_ID"
        };
        return (format!("{prefix} [{label}]"), true);
    }

    // UDS ReadDataByIdentifier (0x62) for VIN (0xF190) or ECU Serial Number (0xF18C).
    if payload.len() >= 3
        && payload[0] == 0x62
        && payload[1] == 0xF1
        && matches!(payload[2], 0x90 | 0x8C)
    {
        let prefix = format_hex_bytes(&payload[..3]);
        let label = if payload[2] == 0x90 {
            "REDACTED_VIN"
        } else {
            "REDACTED_SERIAL"
        };
        return (format!("{prefix} [{label}]"), true);
    }

    (format_hex_bytes(payload), false)
}

const fn is_layer1_unlock_or_adapter_secret(payload: &[u8]) -> bool {
    // Launch/KingPro Layer 1 framed sync header (0x55 0xAA).
    if payload.len() >= 2 && payload[0] == 0x55 && payload[1] == 0xAA {
        return true;
    }
    // KingPro Layer 1 unlock / software-load commands: 21 18 02, 21 17 00, 61 18 02, 61 17 00.
    if payload.len() >= 3 && matches!(payload[0], 0x21 | 0x61) {
        if payload[1] == 0x18 && payload[2] == 0x02 {
            return true;
        }
        if payload[1] == 0x17 && payload[2] == 0x00 {
            return true;
        }
        // Adapter device info / serial queries: 21 03 / 61 03.
        if payload[1] == 0x03 {
            return true;
        }
    }
    false
}

/// Formats bytes as space-separated uppercase two-digit hex without regex.
#[must_use]
pub fn format_hex_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().saturating_mul(3));
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let _ = write!(out, "{b:02X}");
    }
    out
}

/// Decodes an ISO 14229-1 UDS Negative Response Code (`0x7F <sid> <nrc>`).
#[must_use]
pub const fn uds_nrc_label(nrc: u8) -> &'static str {
    match nrc {
        0x10 => "GeneralReject",
        0x11 => "ServiceNotSupported",
        0x12 => "SubFunctionNotSupported",
        0x13 => "IncorrectMessageLength",
        0x14 => "ResponseTooLong",
        0x21 => "BusyRepeatRequest",
        0x22 => "ConditionsNotCorrect",
        0x24 => "RequestSequenceError",
        0x31 => "RequestOutOfRange",
        0x33 => "SecurityAccessDenied",
        0x35 => "InvalidKey",
        0x36 => "ExceedNumberOfAttempts",
        0x37 => "RequiredTimeDelayNotExpired",
        0x70 => "UploadDownloadNotAccepted",
        0x72 => "GeneralProgrammingFailure",
        0x78 => "ResponsePending",
        0x7E => "SubFunctionNotSupportedInActiveSession",
        0x7F => "ServiceNotSupportedInActiveSession",
        _ => "UnknownNRC",
    }
}

/// Produces a concise inline OBD-II / UDS / NRC description for a frame payload.
#[must_use]
pub fn decode_obd_uds_summary(direction: RawFrameDirection, payload: &[u8]) -> String {
    if is_layer1_unlock_or_adapter_secret(payload) {
        return "Adapter Layer-1 frame (redacted)".to_owned();
    }
    let Some(&service) = payload.first() else {
        return "Empty payload".to_owned();
    };

    match (direction, service) {
        (RawFrameDirection::Tx, 0x01) if payload.len() >= 2 => {
            let pid = payload[1];
            Mode01Pid::from_byte(pid).map_or_else(
                || format!("Mode 01 request PID 0x{pid:02X}"),
                |p| format!("Mode 01 request: {} (0x{pid:02X})", p.canonical_name()),
            )
        }
        (RawFrameDirection::Rx, 0x41) if payload.len() >= 2 => {
            let pid = payload[1];
            let data = &payload[2..];
            Mode01Pid::from_byte(pid).map_or_else(
                || format!("Mode 01 response PID 0x{pid:02X}"),
                |p| {
                    p.decode(data).ok().map_or_else(
                        || format!("Mode 01 response: {} (0x{pid:02X})", p.canonical_name()),
                        |val| {
                            if p.unit().is_empty() {
                                format!("{}: {val:.2}", p.canonical_name())
                            } else {
                                format!("{}: {val:.2} {}", p.canonical_name(), p.unit())
                            }
                        },
                    )
                },
            )
        }
        (RawFrameDirection::Tx, 0x03) => "Mode 03 request: Stored DTCs".to_owned(),
        (RawFrameDirection::Rx, 0x43) => "Mode 03 response: Stored DTCs".to_owned(),
        (RawFrameDirection::Tx, 0x07) => "Mode 07 request: Pending DTCs".to_owned(),
        (RawFrameDirection::Rx, 0x47) => "Mode 07 response: Pending DTCs".to_owned(),
        (RawFrameDirection::Tx, 0x0A) => "Mode 0A request: Permanent DTCs".to_owned(),
        (RawFrameDirection::Rx, 0x4A) => "Mode 0A response: Permanent DTCs".to_owned(),
        (RawFrameDirection::Tx, 0x09) if payload.len() >= 2 => {
            format!("Mode 09 request PID 0x{:02X}", payload[1])
        }
        (RawFrameDirection::Rx, 0x49) if payload.len() >= 2 => {
            if payload[1] == 0x02 {
                "Mode 09 VIN response (redacted)".to_owned()
            } else {
                format!("Mode 09 response PID 0x{:02X}", payload[1])
            }
        }
        (RawFrameDirection::Tx, 0x19) if payload.len() >= 2 => {
            format!("UDS 0x19 ReadDTCInformation sub 0x{:02X}", payload[1])
        }
        (RawFrameDirection::Rx, 0x59) if payload.len() >= 2 => {
            format!("UDS 0x59 DTC response sub 0x{:02X}", payload[1])
        }
        (RawFrameDirection::Tx, 0x22) if payload.len() >= 3 => {
            let did = u16::from_be_bytes([payload[1], payload[2]]);
            format!("UDS Read DID 0x{did:04X}")
        }
        (RawFrameDirection::Rx, 0x62) if payload.len() >= 3 => {
            let did = u16::from_be_bytes([payload[1], payload[2]]);
            if did == 0xF190 {
                "UDS DID 0xF190 VIN response (redacted)".to_owned()
            } else if did == 0xF18C {
                "UDS DID 0xF18C ECU Serial (redacted)".to_owned()
            } else {
                format!("UDS DID 0x{did:04X} response ({} bytes)", payload.len() - 3)
            }
        }
        (RawFrameDirection::Rx, 0x7F) if payload.len() >= 3 => {
            let req_sid = payload[1];
            let nrc = payload[2];
            format!(
                "UDS Negative Response to 0x{req_sid:02X}: {} (0x{nrc:02X})",
                uds_nrc_label(nrc)
            )
        }
        _ => format!("Service 0x{service:02X} ({} bytes)", payload.len()),
    }
}

/// Formats a CAN arbitration ID as `0x7E0` (11-bit) or `0x18DAF110` (29-bit).
#[must_use]
pub fn format_can_id(id: u32) -> String {
    if id <= 0x7FF {
        format!("0x{id:03X}")
    } else {
        format!("0x{id:08X}")
    }
}

/// Adapter-agnostic [`ObdTransport`] wrapper that taps every TX/RX exchange,
/// applies strict secret/VIN redaction, and forwards [`RawFrameRecord`]s to a callback.
pub struct TapObdTransport<T, F> {
    inner: T,
    bus: CanBus,
    started_at: Instant,
    on_frame: F,
}

impl<T, F> std::fmt::Debug for TapObdTransport<T, F> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TapObdTransport")
            .field("bus", &self.bus)
            .finish_non_exhaustive()
    }
}

impl<T, F> TapObdTransport<T, F>
where
    F: FnMut(RawFrameRecord),
{
    /// Wraps `inner` on `bus`, invoking `on_frame` for every TX and RX payload.
    #[must_use]
    pub fn new(inner: T, bus: CanBus, on_frame: F) -> Self {
        Self {
            inner,
            bus,
            started_at: Instant::now(),
            on_frame,
        }
    }

    /// Releases the wrapped transport.
    #[must_use]
    pub fn into_inner(self) -> T {
        self.inner
    }

    fn emit(&mut self, direction: RawFrameDirection, can_id: u32, payload: &[u8]) {
        let (hex, redacted) = redact_payload_hex(payload);
        let decoded = decode_obd_uds_summary(direction, payload);
        #[allow(clippy::cast_possible_truncation)]
        let timestamp_ms = self.started_at.elapsed().as_millis() as u64;
        (self.on_frame)(RawFrameRecord {
            timestamp_ms,
            bus: self.bus.as_slug().to_owned(),
            can_id: format_can_id(can_id),
            direction,
            hex,
            decoded,
            redacted,
        });
    }
}

impl<T, F> ObdTransport for TapObdTransport<T, F>
where
    T: ObdTransport,
    F: FnMut(RawFrameRecord),
{
    fn request_payload(
        &mut self,
        tx_id: u32,
        rx_id: u32,
        payload: &[u8],
        timeout: Duration,
    ) -> Result<Vec<u8>, ObdError> {
        self.emit(RawFrameDirection::Tx, tx_id, payload);
        let resp = self.inner.request_payload(tx_id, rx_id, payload, timeout)?;
        self.emit(RawFrameDirection::Rx, rx_id, &resp);
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_layer1_unlock_blobs_and_raw_vin_and_serial_frames() {
        let (unlock_hex, unlock_redacted) =
            redact_payload_hex(&[0x21, 0x18, 0x02, 0xDE, 0xAD, 0xBE, 0xEF]);
        assert!(unlock_redacted);
        assert!(unlock_hex.contains("REDACTED"));
        assert!(!unlock_hex.contains("DE AD"));

        let (sw_hex, sw_redacted) = redact_payload_hex(&[0x21, 0x17, 0x00, 0xAA, 0xBB, 0xCC]);
        assert!(sw_redacted);
        assert!(!sw_hex.contains("AA BB"));

        let (vin_hex, vin_redacted) = redact_payload_hex(b"\x49\x02\x011FA6P8CF5H5100001");
        assert!(vin_redacted);
        assert_eq!(vin_hex, "49 02 [REDACTED_VIN]");
        assert!(!vin_hex.contains("1FA6P8"));

        let (uds_vin_hex, uds_vin_redacted) = redact_payload_hex(b"\x62\xF1\x901FA6P8CF5H5100001");
        assert!(uds_vin_redacted);
        assert_eq!(uds_vin_hex, "62 F1 90 [REDACTED_VIN]");

        let (serial_hex, serial_redacted) = redact_payload_hex(b"\x62\xF1\x8CSN99887766");
        assert!(serial_redacted);
        assert_eq!(serial_hex, "62 F1 8C [REDACTED_SERIAL]");
    }

    #[test]
    fn decodes_mode01_mode22_and_uds_nrc_summaries() {
        assert!(
            decode_obd_uds_summary(RawFrameDirection::Rx, &[0x41, 0x0C, 0x0B, 0xB8])
                .contains("750.00 rpm")
        );
        assert_eq!(
            decode_obd_uds_summary(RawFrameDirection::Tx, &[0x22, 0xF4, 0x0C]),
            "UDS Read DID 0xF40C"
        );
        assert_eq!(
            decode_obd_uds_summary(RawFrameDirection::Rx, &[0x7F, 0x22, 0x31]),
            "UDS Negative Response to 0x22: RequestOutOfRange (0x31)"
        );
    }
}
