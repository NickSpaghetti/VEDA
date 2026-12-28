//! Pure-Rust ISO 15765-2 (ISO-TP) single-frame and multi-frame reassembly over [`CanTransport`].

use std::time::{Duration, Instant};

use crate::error::ObdError;
use crate::transport::{CanFrame, CanTransport, ObdTransport};

/// Default Flow Control frame (`CTS`, block size `0`, separation time `0 ms`).
const FLOW_CONTROL_CTS: [u8; 8] = [0x30, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];

/// Maximum ISO-TP payload accepted in a single diagnostic response (4095 bytes per ISO 15765-2).
const MAX_ISOTP_PAYLOAD_LEN: usize = 4095;

/// Software ISO 15765-2 channel layered on top of any [`CanTransport`].
#[derive(Debug)]
pub struct IsoTpChannel<T: CanTransport> {
    transport: T,
    poll_interval: Duration,
}

impl<T: CanTransport> IsoTpChannel<T> {
    /// Wraps a [`CanTransport`] in an ISO-TP channel with a 15 ms default poll interval.
    #[must_use]
    pub const fn new(transport: T) -> Self {
        Self {
            transport,
            poll_interval: Duration::from_millis(15),
        }
    }

    /// Sets the interval between consecutive CAN RX polls while waiting for frames.
    #[must_use]
    pub const fn with_poll_interval(mut self, poll_interval: Duration) -> Self {
        self.poll_interval = poll_interval;
        self
    }

    /// Borrows the underlying CAN transport.
    #[must_use]
    pub const fn transport(&self) -> &T {
        &self.transport
    }

    /// Mutably borrows the underlying CAN transport.
    pub const fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    /// Consumes the channel and returns the underlying CAN transport.
    #[must_use]
    pub fn into_inner(self) -> T {
        self.transport
    }

    /// Encodes a single-frame ISO-TP request (`<= 7` bytes, zero-padded to 8 bytes).
    ///
    /// # Errors
    /// Returns [`ObdError::IsoTp`] if `payload` is empty or exceeds 7 bytes.
    pub fn encode_single_frame(tx_id: u32, payload: &[u8]) -> Result<CanFrame, ObdError> {
        if payload.is_empty() || payload.len() > 7 {
            return Err(ObdError::IsoTp(format!(
                "single-frame ISO-TP TX requires 1..=7 bytes, got {}",
                payload.len()
            )));
        }
        let mut data = [0_u8; 8];
        #[allow(clippy::cast_possible_truncation)]
        {
            data[0] = payload.len() as u8;
        }
        data[1..=payload.len()].copy_from_slice(payload);
        Ok(CanFrame {
            id: tx_id,
            data,
            dlc: 8,
            timestamp_ms: 0,
        })
    }

    fn poll_matching_frames(
        &mut self,
        rx_id: u32,
        deadline: Instant,
    ) -> Result<Vec<CanFrame>, ObdError> {
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err(ObdError::Timeout {
                    operation: "ISO-TP CAN response",
                });
            }
            let remaining = deadline.saturating_duration_since(now);
            let batch = self.transport.poll_frames(remaining)?;
            let matching: Vec<CanFrame> = batch.into_iter().filter(|f| f.id == rx_id).collect();
            if !matching.is_empty() {
                return Ok(matching);
            }
            let after_poll = Instant::now();
            if after_poll >= deadline {
                return Err(ObdError::Timeout {
                    operation: "ISO-TP CAN response",
                });
            }
            let sleep_for = self
                .poll_interval
                .min(deadline.saturating_duration_since(after_poll));
            if !sleep_for.is_zero() {
                std::thread::sleep(sleep_for);
            }
        }
    }
}

impl<T: CanTransport> ObdTransport for IsoTpChannel<T> {
    fn request_payload(
        &mut self,
        tx_id: u32,
        rx_id: u32,
        payload: &[u8],
        timeout: Duration,
    ) -> Result<Vec<u8>, ObdError> {
        let request_frame = Self::encode_single_frame(tx_id, payload)?;
        self.transport.send_frame(&request_frame)?;

        let deadline = Instant::now() + timeout;
        let mut pending: Vec<CanFrame> = Vec::new();
        let mut assembled: Option<(usize, Vec<u8>, u8)> = None;

        loop {
            if pending.is_empty() {
                pending = self.poll_matching_frames(rx_id, deadline)?;
            }

            let frame = pending.remove(0);
            let data = frame.data_slice();
            if data.is_empty() {
                continue;
            }
            let pci_type = data[0] >> 4;

            if let Some((expected_len, ref mut buf, ref mut expected_sn)) = assembled {
                if pci_type != 0x02 {
                    return Err(ObdError::IsoTp(format!(
                        "expected Consecutive Frame (0x2N), got PCI 0x{:02X}",
                        data[0]
                    )));
                }
                let sn = data[0] & 0x0F;
                if sn != *expected_sn {
                    return Err(ObdError::IsoTp(format!(
                        "ISO-TP sequence mismatch: expected 0x{:X}, got 0x{sn:X}",
                        *expected_sn
                    )));
                }
                let available = data.len().saturating_sub(1);
                let needed = expected_len.saturating_sub(buf.len());
                let take = available.min(needed);
                buf.extend_from_slice(&data[1..=take]);
                *expected_sn = (*expected_sn + 1) & 0x0F;
                if buf.len() >= expected_len {
                    return Ok(std::mem::take(buf));
                }
            } else {
                match pci_type {
                    0x00 => {
                        let sf_len = usize::from(data[0] & 0x0F);
                        if sf_len == 0 || sf_len > 7 || data.len() < 1 + sf_len {
                            return Err(ObdError::IsoTp(format!(
                                "invalid Single Frame length {sf_len} (dlc {})",
                                data.len()
                            )));
                        }
                        let response = &data[1..=sf_len];
                        // UDS 0x78 ResponsePending: keep waiting until the real response arrives.
                        if response.len() >= 3 && response[0] == 0x7F && response[2] == 0x78 {
                            continue;
                        }
                        return Ok(response.to_vec());
                    }
                    0x01 => {
                        if data.len() < 2 {
                            return Err(ObdError::IsoTp("truncated First Frame".to_owned()));
                        }
                        let total_len = (usize::from(data[0] & 0x0F) << 8) | usize::from(data[1]);
                        if !(8..=MAX_ISOTP_PAYLOAD_LEN).contains(&total_len) {
                            return Err(ObdError::IsoTp(format!(
                                "invalid First Frame total length {total_len}"
                            )));
                        }
                        let mut buf = Vec::with_capacity(total_len);
                        let initial = &data[2..];
                        let take = initial.len().min(total_len);
                        buf.extend_from_slice(&initial[..take]);

                        let fc = CanFrame {
                            id: tx_id,
                            data: FLOW_CONTROL_CTS,
                            dlc: 8,
                            timestamp_ms: 0,
                        };
                        self.transport.send_frame(&fc)?;
                        assembled = Some((total_len, buf, 1));
                    }
                    _ => {
                        // Ignore unexpected non-initial frames while waiting for SF/FF.
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::IsoTpChannel;
    use crate::error::ObdError;
    use crate::transport::{CanFrame, MockCanTransport, ObdTransport};

    #[test]
    fn decodes_single_frame_obd_response() {
        let mut mock = MockCanTransport::new();
        mock.push_rx_batch(vec![CanFrame::new(
            0x7E8,
            &[0x04, 0x41, 0x0C, 0x0B, 0xB8, 0x00, 0x00, 0x00],
        )]);
        let mut channel = IsoTpChannel::new(mock).with_poll_interval(Duration::from_millis(1));
        let resp = channel
            .request_payload(0x7E0, 0x7E8, &[0x01, 0x0C], Duration::from_millis(50))
            .ok();
        assert_eq!(resp, Some(vec![0x41, 0x0C, 0x0B, 0xB8]));
        assert_eq!(channel.transport().tx_frames().len(), 1);
        assert_eq!(
            channel.transport().tx_frames()[0].data,
            [0x02, 0x01, 0x0C, 0x00, 0x00, 0x00, 0x00, 0x00]
        );
    }

    #[test]
    fn reassembles_three_frame_vin_response() {
        let mut mock = MockCanTransport::new();
        // 20-byte Mode 09 PID 02 payload: 49 02 01 + 17-char synthetic VIN "1FA6P8CF0H5000001"
        mock.push_rx_batch(vec![CanFrame::new(
            0x7E8,
            &[0x10, 0x14, 0x49, 0x02, 0x01, b'1', b'F', b'A'],
        )]);
        mock.push_rx_batch(vec![
            CanFrame::new(0x7E8, &[0x21, b'6', b'P', b'8', b'C', b'F', b'0', b'H']),
            CanFrame::new(0x7E8, &[0x22, b'5', b'0', b'0', b'0', b'0', b'0', b'1']),
        ]);

        let mut channel = IsoTpChannel::new(mock).with_poll_interval(Duration::from_millis(1));
        let resp = channel
            .request_payload(0x7E0, 0x7E8, &[0x09, 0x02], Duration::from_millis(50))
            .ok();
        assert_eq!(resp, Some(b"\x49\x02\x011FA6P8CF0H5000001".to_vec()));
        // Verify Flow Control frame was sent after First Frame.
        assert_eq!(channel.transport().tx_frames().len(), 2);
        assert_eq!(
            channel.transport().tx_frames()[1].data,
            [0x30, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]
        );
    }

    #[test]
    fn handles_sequence_number_wrap_across_sixteen_frames() {
        let mut mock = MockCanTransport::new();
        // Total length 112 bytes: 6 bytes in FF + 16 CFs (15 * 7 + 1 = 106 -> total 112).
        // CF sequence numbers: 1..=15, then wraps to 0!
        let mut expected = Vec::with_capacity(112);
        for i in 0_u8..112 {
            expected.push(i);
        }
        let mut ff = [0_u8; 8];
        ff[0] = 0x10;
        ff[1] = 112;
        ff[2..8].copy_from_slice(&expected[0..6]);
        mock.push_rx_batch(vec![CanFrame::new(0x7E8, &ff)]);

        let mut cfs = Vec::new();
        let mut offset = 6;
        let mut sn: u8 = 1;
        while offset < expected.len() {
            let mut data = [0_u8; 8];
            data[0] = 0x20 | (sn & 0x0F);
            let take = (expected.len() - offset).min(7);
            data[1..=take].copy_from_slice(&expected[offset..offset + take]);
            cfs.push(CanFrame::new(0x7E8, &data));
            offset += take;
            sn = (sn + 1) & 0x0F;
        }
        mock.push_rx_batch(cfs);

        let mut channel = IsoTpChannel::new(mock).with_poll_interval(Duration::from_millis(1));
        let resp = channel
            .request_payload(
                0x7E0,
                0x7E8,
                &[0x22, 0xF1, 0x90],
                Duration::from_millis(100),
            )
            .ok();
        assert_eq!(resp, Some(expected));
    }

    #[test]
    fn rejects_timeout_when_no_frames_arrive() {
        let mock = MockCanTransport::new();
        let mut channel = IsoTpChannel::new(mock).with_poll_interval(Duration::from_millis(1));
        let err = channel.request_payload(0x7E0, 0x7E8, &[0x01, 0x0C], Duration::from_millis(5));
        assert!(matches!(err, Err(ObdError::Timeout { .. })));
    }
}
