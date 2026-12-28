//! SAE J2012 OBD-II DTC (Modes `03`, `07`, `0A`) and ISO 14229-1 UDS `0x19` (`ReadDTCInformation`) queries.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::ObdError;
use crate::transport::ObdTransport;

/// OBD-II DTC storage category (SAE J1979 Modes `03`, `07`, `0A`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Obd2DtcMode {
    /// Mode `0x03`: Confirmed / stored emission-related DTCs.
    Stored,
    /// Mode `0x07`: Pending DTCs detected during the current or last driving cycle.
    Pending,
    /// Mode `0x0A`: Permanent DTCs that persist until cleared by ECU monitor completion.
    Permanent,
}

impl Obd2DtcMode {
    /// Request service byte (`0x03`, `0x07`, or `0x0A`).
    #[must_use]
    pub const fn request_byte(self) -> u8 {
        match self {
            Self::Stored => 0x03,
            Self::Pending => 0x07,
            Self::Permanent => 0x0A,
        }
    }

    /// Positive response service byte (`0x43`, `0x47`, or `0x4A`).
    #[must_use]
    pub const fn response_byte(self) -> u8 {
        self.request_byte() | 0x40
    }
}

/// Decoded ISO 14229-1 UDS `0x19 0x02` DTC record with its 8-bit status mask.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)]
pub struct UdsDtcRecord {
    /// Canonical SAE J2012 code (`P0234`) plus optional Failure Type Byte (`P0234:00`).
    pub code: String,
    /// ISO 14229-1 Failure Type Byte (third byte of the 3-byte UDS DTC).
    pub ftb: u8,
    /// ISO 14229-1 status byte (bits 0..7).
    pub status_byte: u8,
    /// Bit 0 (`0x01`): `testFailed` — fault active at the time of request.
    pub test_failed: bool,
    /// Bit 2 (`0x04`): `pendingDTC`.
    pub pending: bool,
    /// Bit 3 (`0x08`): `confirmedDTC`.
    pub confirmed: bool,
    /// Bit 7 (`0x80`): `warningIndicatorRequested` (MIL / check-engine lamp).
    pub warning_indicator: bool,
}

/// Decodes a 2-byte SAE J2012 wire DTC into canonical `P/C/B/Uxxxx` form (returns `None` for `00 00`).
#[must_use]
pub fn decode_j2012_dtc(hi: u8, lo: u8) -> Option<String> {
    if hi == 0 && lo == 0 {
        return None;
    }
    let prefix = match (hi >> 6) & 0x03 {
        0 => 'P',
        1 => 'C',
        2 => 'B',
        _ => 'U',
    };
    let d1 = (hi >> 4) & 0x03;
    let d2 = hi & 0x0F;
    let d3 = (lo >> 4) & 0x0F;
    let d4 = lo & 0x0F;
    Some(format!("{prefix}{d1}{d2:X}{d3:X}{d4:X}"))
}

/// Queries OBD-II Mode `03` (stored), `07` (pending), or `0A` (permanent) DTCs.
///
/// # Errors
/// Returns [`ObdError`] on timeout, negative response, or malformed header.
pub fn query_obd2_dtcs<T: ObdTransport>(
    transport: &mut T,
    tx_id: u32,
    rx_id: u32,
    mode: Obd2DtcMode,
    timeout: Duration,
) -> Result<Vec<String>, ObdError> {
    let req = mode.request_byte();
    let expected = mode.response_byte();
    let resp = transport.request_payload(tx_id, rx_id, &[req], timeout)?;
    if resp.is_empty() || resp[0] != expected {
        return Err(ObdError::Protocol(format!(
            "unexpected Mode 0x{req:02X} DTC response header"
        )));
    }

    // Standard CAN Mode 03/07/0A includes a 1-byte DTC count after 0x43/0x47/0x4A.
    let body = if resp.len() >= 2 && (resp.len() - 2).is_multiple_of(2) {
        &resp[2..]
    } else {
        &resp[1..]
    };

    let mut codes = Vec::new();
    for pair in body.as_chunks::<2>().0 {
        if let Some(code) = decode_j2012_dtc(pair[0], pair[1]) {
            codes.push(code);
        }
    }
    Ok(codes)
}

/// Queries ISO 14229-1 UDS `0x19 0x02` (`reportDTCByStatusMask`) from a target ECU.
///
/// Use `status_mask = 0xFF` (or `0x0F`) to retrieve all active, pending, and confirmed DTCs.
///
/// # Errors
/// Returns [`ObdError`] on timeout, UDS negative response (`0x7F`), or unexpected header.
pub fn query_uds_dtcs_by_status_mask<T: ObdTransport>(
    transport: &mut T,
    tx_id: u32,
    rx_id: u32,
    status_mask: u8,
    timeout: Duration,
) -> Result<Vec<UdsDtcRecord>, ObdError> {
    let resp = transport.request_payload(tx_id, rx_id, &[0x19, 0x02, status_mask], timeout)?;
    if resp.len() >= 3 && resp[0] == 0x7F && resp[1] == 0x19 {
        return Err(ObdError::Protocol(format!(
            "UDS 0x19 negative response NRC 0x{:02X}",
            resp[2]
        )));
    }
    if resp.len() < 3 || resp[0] != 0x59 || resp[1] != 0x02 {
        return Err(ObdError::Protocol(
            "unexpected UDS 0x19 0x02 response header".to_owned(),
        ));
    }

    let mut out = Vec::new();
    for chunk in resp[3..].as_chunks::<4>().0 {
        let Some(base) = decode_j2012_dtc(chunk[0], chunk[1]) else {
            continue;
        };
        let ftb = chunk[2];
        let status = chunk[3];
        let code = format!("{base}:{ftb:02X}-{status:02X}");
        out.push(UdsDtcRecord {
            code,
            ftb,
            status_byte: status,
            test_failed: (status & 0x01) != 0,
            pending: (status & 0x04) != 0,
            confirmed: (status & 0x08) != 0,
            warning_indicator: (status & 0x80) != 0,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{Obd2DtcMode, decode_j2012_dtc, query_obd2_dtcs, query_uds_dtcs_by_status_mask};
    use crate::isotp::IsoTpChannel;
    use crate::transport::{CanFrame, MockCanTransport};

    #[test]
    fn decodes_j2012_prefixes_and_skips_zero_padding() {
        assert_eq!(decode_j2012_dtc(0x02, 0x34).as_deref(), Some("P0234"));
        assert_eq!(decode_j2012_dtc(0x41, 0x23).as_deref(), Some("C0123"));
        assert_eq!(decode_j2012_dtc(0x90, 0x01).as_deref(), Some("B1001"));
        assert_eq!(decode_j2012_dtc(0xC1, 0x00).as_deref(), Some("U0100"));
        assert_eq!(decode_j2012_dtc(0x00, 0x00), None);
    }

    #[test]
    fn queries_obd2_mode03_and_uds_mode19_over_isotp() {
        let mut mock = MockCanTransport::new();
        // Mode 03: 43 02 01 71 03 00 -> P0171, P0300
        mock.push_rx_batch(vec![CanFrame::new(
            0x7E8,
            &[0x06, 0x43, 0x02, 0x01, 0x71, 0x03, 0x00, 0x00],
        )]);
        // UDS 19 02 FF -> 59 02 FF 02 34 00 EC (multi-frame or single-frame 7 bytes)
        mock.push_rx_batch(vec![CanFrame::new(
            0x7E8,
            &[0x07, 0x59, 0x02, 0xFF, 0x02, 0x34, 0x00, 0xEC],
        )]);

        let mut ch = IsoTpChannel::new(mock).with_poll_interval(Duration::from_millis(1));
        let dtcs = query_obd2_dtcs(
            &mut ch,
            0x7E0,
            0x7E8,
            Obd2DtcMode::Stored,
            Duration::from_millis(50),
        )
        .ok();
        assert_eq!(dtcs, Some(vec!["P0171".to_owned(), "P0300".to_owned()]));

        let uds =
            query_uds_dtcs_by_status_mask(&mut ch, 0x7E0, 0x7E8, 0xFF, Duration::from_millis(50))
                .unwrap_or_default();
        assert_eq!(uds.len(), 1);
        assert_eq!(uds[0].code, "P0234:00-EC");
        assert!(uds[0].confirmed);
        assert!(uds[0].pending);
        assert!(uds[0].warning_indicator);
        assert!(!uds[0].test_failed);
    }
}
