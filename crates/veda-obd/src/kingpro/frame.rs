//! Sans-I/O outer frame codec for `KingPro` / Launch `EasyDiag` 4 VCI (`55 AA ... CS`).

use crate::error::ObdError;

/// Maximum permitted outer frame payload length (16 KiB safety bound).
pub const MAX_FRAME_PAYLOAD_LEN: usize = 16_384;

/// Outer frame direction marker (`F0 F8` host-to-dongle, `F8 F0` dongle-to-host).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameDirection {
    /// Host to dongle (`F0 F8`).
    HostToDongle,
    /// Dongle to host (`F8 F0`).
    DongleToHost,
}

impl FrameDirection {
    /// Returns the 2-byte wire representation of this direction.
    #[must_use]
    pub const fn wire_bytes(self) -> [u8; 2] {
        match self {
            Self::HostToDongle => [0xF0, 0xF8],
            Self::DongleToHost => [0xF8, 0xF0],
        }
    }

    /// Decodes a 2-byte wire direction marker.
    #[must_use]
    pub const fn from_wire_bytes(hi: u8, lo: u8) -> Option<Self> {
        match (hi, lo) {
            (0xF0, 0xF8) => Some(Self::HostToDongle),
            (0xF8, 0xF0) => Some(Self::DongleToHost),
            _ => None,
        }
    }
}

/// A decoded or outbound `KingPro` VCI outer frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KingProFrame {
    /// Wire direction (`F0 F8` TX or `F8 F0` RX).
    pub direction: FrameDirection,
    /// Payload bytes (`SEQ | SVC | ...`).
    pub payload: Vec<u8>,
}

impl KingProFrame {
    /// Constructs a new outbound host-to-dongle frame.
    #[must_use]
    pub fn tx(payload: Vec<u8>) -> Self {
        Self {
            direction: FrameDirection::HostToDongle,
            payload,
        }
    }

    /// Constructs a new dongle-to-host frame (primarily for tests and decoders).
    #[must_use]
    pub fn rx(payload: Vec<u8>) -> Self {
        Self {
            direction: FrameDirection::DongleToHost,
            payload,
        }
    }

    /// Returns the leading sequence number byte if the payload is non-empty.
    #[must_use]
    pub fn seq(&self) -> Option<u8> {
        self.payload.first().copied()
    }

    /// Returns `true` if this frame is a dongle checksum/format NACK (`[seq] 23 21`).
    #[must_use]
    pub fn is_nack(&self) -> bool {
        self.payload.len() == 3 && self.payload[1] == 0x23 && self.payload[2] == 0x21
    }

    /// Computes the outer frame checksum:
    /// `0xFF ^ XOR(55, AA, DIR_hi, DIR_lo, LEN_hi, LEN_lo, PAYLOAD...)`.
    #[must_use]
    pub fn compute_checksum(direction: FrameDirection, payload: &[u8]) -> u8 {
        let dir = direction.wire_bytes();
        #[allow(clippy::cast_possible_truncation)]
        let len_u16 = payload.len() as u16;
        let [len_hi, len_lo] = len_u16.to_be_bytes();
        let mut xor = 0x55_u8 ^ 0xAA_u8 ^ dir[0] ^ dir[1] ^ len_hi ^ len_lo;
        for &b in payload {
            xor ^= b;
        }
        0xFF ^ xor
    }

    /// Encodes this frame to wire bytes (`55 AA | DIR | LEN | PAYLOAD | CS`).
    ///
    /// # Errors
    /// Returns [`ObdError::Protocol`] if the payload exceeds `MAX_FRAME_PAYLOAD_LEN`.
    pub fn encode(&self) -> Result<Vec<u8>, ObdError> {
        if self.payload.len() > MAX_FRAME_PAYLOAD_LEN {
            return Err(ObdError::Protocol(format!(
                "frame payload too large: {} bytes",
                self.payload.len()
            )));
        }
        let Ok(len_u16) = u16::try_from(self.payload.len()) else {
            return Err(ObdError::Protocol(
                "frame payload exceeds u16 length".to_owned(),
            ));
        };
        let dir = self.direction.wire_bytes();
        let [len_hi, len_lo] = len_u16.to_be_bytes();
        let cs = Self::compute_checksum(self.direction, &self.payload);

        let mut out = Vec::with_capacity(7 + self.payload.len());
        out.push(0x55);
        out.push(0xAA);
        out.push(dir[0]);
        out.push(dir[1]);
        out.push(len_hi);
        out.push(len_lo);
        out.extend_from_slice(&self.payload);
        out.push(cs);
        Ok(out)
    }

    /// Scans `buf`, resyncing past any leading garbage bytes, and decodes the next complete frame.
    ///
    /// Returns `Ok(None)` when `buf` contains only a partial frame (preserving the partial bytes).
    ///
    /// # Errors
    /// Returns [`ObdError::ChecksumMismatch`] if a complete frame has a bad checksum (consuming
    /// the bad frame so subsequent frames can still decode).
    pub fn decode_next(buf: &mut Vec<u8>) -> Result<Option<Self>, ObdError> {
        loop {
            let Some(sync_pos) = find_sync(buf) else {
                // Keep at most a trailing 0x55 byte in case 0xAA arrives in the next chunk.
                if buf.last() == Some(&0x55) {
                    buf.drain(..buf.len().saturating_sub(1));
                } else {
                    buf.clear();
                }
                return Ok(None);
            };

            if sync_pos > 0 {
                buf.drain(..sync_pos);
            }

            // Need at least 6 bytes for header: 55 AA DIR_hi DIR_lo LEN_hi LEN_lo.
            if buf.len() < 6 {
                return Ok(None);
            }

            let Some(direction) = FrameDirection::from_wire_bytes(buf[2], buf[3]) else {
                // False 55 AA inside garbage: advance past 0x55 and keep resyncing.
                buf.drain(..1);
                continue;
            };

            let payload_len = usize::from(u16::from_be_bytes([buf[4], buf[5]]));
            if payload_len > MAX_FRAME_PAYLOAD_LEN {
                buf.drain(..2);
                continue;
            }

            let total_len = 6 + payload_len + 1;
            if buf.len() < total_len {
                return Ok(None);
            }

            let payload = buf[6..6 + payload_len].to_vec();
            let actual_cs = buf[6 + payload_len];
            let expected_cs = Self::compute_checksum(direction, &payload);
            buf.drain(..total_len);

            if actual_cs != expected_cs {
                return Err(ObdError::ChecksumMismatch {
                    expected: expected_cs,
                    actual: actual_cs,
                });
            }

            return Ok(Some(Self { direction, payload }));
        }
    }
}

fn find_sync(buf: &[u8]) -> Option<usize> {
    buf.windows(2).position(|w| w == [0x55, 0xAA])
}

#[cfg(test)]
mod tests {
    use super::{FrameDirection, KingProFrame};
    use crate::error::ObdError;

    #[test]
    fn checksum_matches_verified_formula() {
        // Equivalent shortcut: 0x08 ^ LEN_hi ^ LEN_lo ^ XOR(PAYLOAD)
        let payload = [0x01_u8, 0x21, 0x05];
        let cs = KingProFrame::compute_checksum(FrameDirection::HostToDongle, &payload);
        let len_hi = 0x00_u8;
        let shortcut = 0x08 ^ len_hi ^ 0x03 ^ 0x01 ^ 0x21 ^ 0x05;
        assert_eq!(cs, shortcut);

        let rx_cs = KingProFrame::compute_checksum(FrameDirection::DongleToHost, &payload);
        assert_eq!(rx_cs, shortcut);
    }

    #[test]
    fn roundtrips_tx_and_rx_frames() {
        let tx = KingProFrame::tx(vec![0x10, 0x27, 0x01, 0x63, 0x03]);
        let mut wire = tx.encode().unwrap_or_default();
        let decoded = KingProFrame::decode_next(&mut wire).ok().flatten();
        assert_eq!(decoded, Some(tx));
        assert_eq!(wire, [] as [u8; 0]);

        let rx = KingProFrame::rx(vec![0x10, 0x67, 0x01, 0xFF, 0x00]);
        let mut rx_wire = rx.encode().unwrap_or_default();
        let decoded_rx = KingProFrame::decode_next(&mut rx_wire).ok().flatten();
        assert_eq!(decoded_rx, Some(rx));
    }

    #[test]
    fn resyncs_past_leading_garbage_and_false_sync() {
        let frame = KingProFrame::rx(vec![0x02, 0x61, 0x05]);
        let wire = frame.encode().unwrap_or_default();

        let mut buf = vec![0xDE, 0xAD, 0x55, 0xAA, 0x11, 0x22, 0x00];
        buf.extend_from_slice(&wire);

        let decoded = KingProFrame::decode_next(&mut buf).ok().flatten();
        assert_eq!(decoded, Some(frame));
        assert_eq!(buf, [] as [u8; 0]);
    }

    #[test]
    fn preserves_truncated_frames_until_complete() {
        let frame = KingProFrame::rx(vec![0x11, 0x67, 0x01, 0xFF, 0x00]);
        let wire = frame.encode().unwrap_or_default();

        let mut buf = wire[..5].to_vec();
        assert_eq!(KingProFrame::decode_next(&mut buf).ok(), Some(None));
        assert_eq!(buf.len(), 5);

        buf.extend_from_slice(&wire[5..]);
        assert_eq!(KingProFrame::decode_next(&mut buf).ok(), Some(Some(frame)));
        assert_eq!(buf, [] as [u8; 0]);
    }

    #[test]
    fn detects_checksum_mismatch_and_nack_frame() {
        let frame = KingProFrame::rx(vec![0x01, 0x23, 0x21]);
        assert!(frame.is_nack());

        let mut bad = frame.encode().unwrap_or_default();
        if let Some(last) = bad.last_mut() {
            *last ^= 0x01;
        }
        let err = KingProFrame::decode_next(&mut bad);
        assert!(matches!(err, Err(ObdError::ChecksumMismatch { .. })));
        assert_eq!(bad, [] as [u8; 0]);
    }
}
