//! Sans-I/O `KingPro` / Launch `EasyDiag` 4 VCI session state machine.

use std::fmt;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::error::ObdError;
use crate::kingpro::diagnoselog::UnlockBlobs;
use crate::kingpro::frame::{FrameDirection, KingProFrame};
use crate::kingpro::rfcomm::open_kingpro_stream;
use crate::transport::{ByteStream, CanBus, CanFilter, CanFrame, CanTransport};

/// Known-compatible baseline firmware tuple verified against eDiag v1.4.3.
pub const KNOWN_COMPATIBLE_FIRMWARE: KnownFirmwareBaseline = KnownFirmwareBaseline {
    boot: "V1.33.001",
    download: "V33.02",
    c02: "V02.24",
    c03: "V03.00",
};

/// Rolling `SEQ` start value after Layer 1 unlock so delayed `0x01` duplicate
/// `61 17 00` replies never collide with post-unlock CAN commands.
const POST_UNLOCK_SEQ_START: u8 = 0x10;

/// Baseline firmware version constants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KnownFirmwareBaseline {
    /// Bootloader version (`V1.33.001`).
    pub boot: &'static str,
    /// Download/app firmware version (`V33.02`).
    pub download: &'static str,
    /// Component 02 version (`V02.24`).
    pub c02: &'static str,
    /// Component 03 version (`V03.00`).
    pub c03: &'static str,
}

/// Dongle identity returned by `21 03` (hardware ID and serial are always redacted in `Debug`).
#[derive(Clone, PartialEq, Eq)]
pub struct DongleIdentity {
    hardware_id: String,
    serial: String,
    /// Hardware revision string.
    pub version: String,
    /// Manufacture date string.
    pub date: String,
    /// Adapter type string.
    pub adapter_type: String,
}

impl DongleIdentity {
    /// Returns a redacted serial number safe for UI display and logs (only last 4 chars shown).
    #[must_use]
    pub fn masked_serial(&self) -> String {
        mask_identifier(&self.serial)
    }

    /// Returns a redacted hardware ID safe for UI display and logs.
    #[must_use]
    pub fn masked_hardware_id(&self) -> String {
        mask_identifier(&self.hardware_id)
    }
}

impl fmt::Debug for DongleIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DongleIdentity")
            .field("hardware_id", &self.masked_hardware_id())
            .field("serial", &self.masked_serial())
            .field("version", &self.version)
            .field("date", &self.date)
            .field("adapter_type", &self.adapter_type)
            .finish()
    }
}

/// Firmware version tuple returned by `21 05`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwareInfo {
    /// Bootloader version string (for example `V1.33.001`).
    pub boot: String,
    /// Download/application firmware string (for example `V33.02`).
    pub download: String,
    /// Auxiliary component `c02` version string (for example `V02.24`).
    pub c02: String,
    /// Auxiliary component `c03` version string (for example `V03.00`).
    pub c03: String,
}

impl FirmwareInfo {
    /// Returns `true` when the bootloader and download firmware match the known-compatible baseline.
    #[must_use]
    pub fn is_known_compatible(&self) -> bool {
        self.boot.trim() == KNOWN_COMPATIBLE_FIRMWARE.boot
            && self.download.trim() == KNOWN_COMPATIBLE_FIRMWARE.download
    }

    /// Returns a clear user-facing warning if this firmware differs from the verified baseline.
    #[must_use]
    pub fn compatibility_warning(&self) -> Option<String> {
        if self.is_known_compatible() {
            return None;
        }
        Some(format!(
            "Detected firmware {} / {} differs from verified baseline {} / {}. Do not reconnect to the eDiag app, as firmware updates may block local Layer 1 unlock.",
            self.boot,
            self.download,
            KNOWN_COMPATIBLE_FIRMWARE.boot,
            KNOWN_COMPATIBLE_FIRMWARE.download,
        ))
    }
}

/// Sans-I/O `KingPro` / Launch `EasyDiag` 4 VCI session over any [`ByteStream`].
#[derive(Debug)]
pub struct KingProSession<S: ByteStream> {
    stream: S,
    rx_buf: Vec<u8>,
    next_seq: u8,
    cmd_timeout: Duration,
    unlocked: bool,
    pin_mux_ready: bool,
}

impl KingProSession<Box<dyn ByteStream + Send>> {
    /// Connects to a `KingPro` / `EasyDiag` 4 VCI over Bluetooth RFCOMM or serial, performs
    /// Layer 1 unlock (`21 18 02` + `21 17 00`), and opens `bus` with `filter`.
    ///
    /// # Errors
    /// Returns [`ObdError`] if opening the stream, Layer 1 unlock, or CAN channel open fails.
    pub fn connect_and_open_can(
        target: &str,
        blobs: &UnlockBlobs,
        bus: CanBus,
        filter: CanFilter,
        connect_timeout: Duration,
        cmd_timeout: Duration,
    ) -> Result<Self, ObdError> {
        let stream = open_kingpro_stream(target, connect_timeout)?;
        let mut session = Self::new(stream).with_timeout(cmd_timeout);
        session.unlock_layer1(blobs)?;
        session.open_can(bus, filter)?;
        Ok(session)
    }
}

impl<S: ByteStream> KingProSession<S> {
    /// Creates a new session wrapping `stream` with a 3-second default command timeout.
    #[must_use]
    pub fn new(stream: S) -> Self {
        Self {
            stream,
            rx_buf: Vec::with_capacity(1024),
            next_seq: 0x02,
            cmd_timeout: Duration::from_secs(3),
            unlocked: false,
            pin_mux_ready: false,
        }
    }

    /// Overrides the per-command response timeout.
    #[must_use]
    pub const fn with_timeout(mut self, timeout: Duration) -> Self {
        self.cmd_timeout = timeout;
        self
    }

    /// Borrows the underlying byte stream.
    #[must_use]
    pub const fn stream(&self) -> &S {
        &self.stream
    }

    /// Consumes the session and returns the underlying byte stream.
    #[must_use]
    pub fn into_inner(self) -> S {
        self.stream
    }

    /// Queries dongle identity (`21 03`), which works before Layer 1 unlock.
    ///
    /// # Errors
    /// Returns [`ObdError`] on timeout, NACK, or malformed TLV payload.
    pub fn query_identity(&mut self) -> Result<DongleIdentity, ObdError> {
        let seq = self.alloc_seq();
        let resp = self.send_and_recv_seq(seq, &[seq, 0x21, 0x03], self.cmd_timeout)?;
        if resp.len() < 3 || resp[1] != 0x61 || resp[2] != 0x03 {
            return Err(ObdError::Protocol(
                "unexpected 21 03 identity response".to_owned(),
            ));
        }
        let fields = parse_tlv_strings(&resp[3..])?;
        Ok(DongleIdentity {
            hardware_id: fields.first().cloned().unwrap_or_default(),
            serial: fields.get(1).cloned().unwrap_or_default(),
            version: fields.get(2).cloned().unwrap_or_default(),
            date: fields.get(3).cloned().unwrap_or_default(),
            adapter_type: fields.get(4).cloned().unwrap_or_default(),
        })
    }

    /// Queries dongle firmware versions (`21 05`), which works before Layer 1 unlock.
    ///
    /// # Errors
    /// Returns [`ObdError`] on timeout, NACK, or malformed TLV payload.
    pub fn query_firmware(&mut self) -> Result<FirmwareInfo, ObdError> {
        let seq = self.alloc_seq();
        let resp = self.send_and_recv_seq(seq, &[seq, 0x21, 0x05], self.cmd_timeout)?;
        if resp.len() < 3 || resp[1] != 0x61 || resp[2] != 0x05 {
            return Err(ObdError::Protocol(
                "unexpected 21 05 firmware response".to_owned(),
            ));
        }
        let fields = parse_tlv_strings(&resp[3..])?;
        Ok(FirmwareInfo {
            boot: fields.first().cloned().unwrap_or_default(),
            download: fields.get(1).cloned().unwrap_or_default(),
            c02: fields.get(2).cloned().unwrap_or_default(),
            c03: fields.get(3).cloned().unwrap_or_default(),
        })
    }

    /// Performs the 2-step Layer 1 unlock (`21 18 02` auth token + `21 17 00` software load).
    ///
    /// After unlock succeeds, the post-unlock rolling `SEQ` counter starts at `0x10` so any
    /// delayed duplicate `01 61 17 00` reply from `21 17 00` is cleanly ignored.
    ///
    /// # Errors
    /// Returns [`ObdError`] if either unlock command is rejected or times out.
    pub fn unlock_layer1(&mut self, blobs: &UnlockBlobs) -> Result<(), ObdError> {
        let auth_payload = blobs.auth_token_payload();
        let auth_seq = auth_payload[0];
        let auth_resp = self.send_and_recv_seq(auth_seq, auth_payload, self.cmd_timeout)?;
        if auth_resp.len() < 5
            || auth_resp[1] != 0x61
            || auth_resp[2] != 0x18
            || auth_resp[3] != 0x02
            || auth_resp[4] != 0x00
        {
            return Err(ObdError::Protocol(
                "Layer 1 auth token (21 18 02) rejected by dongle".to_owned(),
            ));
        }

        let sw_payload = blobs.sw_load_payload();
        let sw_seq = sw_payload[0];
        let sw_resp = self.send_and_recv_seq(sw_seq, sw_payload, self.cmd_timeout)?;
        if sw_resp.len() < 4 || sw_resp[1] != 0x61 || sw_resp[2] != 0x17 || sw_resp[3] != 0x00 {
            return Err(ObdError::Protocol(
                "Layer 1 software load (21 17 00) rejected by dongle".to_owned(),
            ));
        }

        self.unlocked = true;
        // Start rolling SEQ at 0x10 so delayed duplicate 0x01 61 17 00 replies never collide.
        self.next_seq = POST_UNLOCK_SEQ_START;
        Ok(())
    }

    /// Initializes the OBD-II pin-mux / CAN transceiver (`27 01 60 01`) for `bus`.
    ///
    /// # Errors
    /// Returns [`ObdError::Locked`] if the dongle has not been unlocked (`67 04`).
    pub fn init_pin_mux(&mut self, bus: CanBus) -> Result<(), ObdError> {
        let seq = self.alloc_seq();
        let (pin_hi, pin_lo) = bus.pin_pair();
        let payload = [
            seq, 0x27, 0x01, 0x60, 0x01, 0xFF, 0xFF, pin_hi, pin_lo, 0x00, 0xFF, 0x01,
        ];
        let resp = self.send_and_recv_seq(seq, &payload, self.cmd_timeout)?;
        verify_27_01_ok(&resp, "pin-mux init (27 01 60 01)")?;
        self.pin_mux_ready = true;
        Ok(())
    }

    /// Opens the raw CAN controller (`27 01 63 01`) at `bus.baud()`.
    ///
    /// # Errors
    /// Returns [`ObdError::Locked`] or [`ObdError::PinMuxRequired`] if prerequisites were skipped.
    pub fn open_raw_can_only(&mut self, bus: CanBus) -> Result<(), ObdError> {
        let seq = self.alloc_seq();
        let baud_le = bus.baud().to_le_bytes();
        let payload = [
            seq, 0x27, 0x01, 0x63, 0x01, 0x04, 0x06, 0x0E, 0x00, 0x00, 0x00, 0x00, baud_le[0],
            baud_le[1], baud_le[2], baud_le[3],
        ];
        let resp = self.send_and_recv_seq(seq, &payload, self.cmd_timeout)?;
        verify_27_01_ok(&resp, "open raw CAN (27 01 63 01)")
    }

    /// Programs the hardware CAN acceptance filter (`27 01 63 05`).
    ///
    /// # Errors
    /// Returns [`ObdError`] if the dongle rejects the filter command.
    pub fn set_can_filter(&mut self, filter: CanFilter) -> Result<(), ObdError> {
        let seq = self.alloc_seq();
        let id_le = filter.id.to_le_bytes();
        let mask_le = filter.mask.to_le_bytes();
        let payload = [
            seq, 0x27, 0x01, 0x63, 0x05, 0x04, 0x01, id_le[0], id_le[1], id_le[2], id_le[3],
            mask_le[0], mask_le[1], mask_le[2], mask_le[3],
        ];
        let resp = self.send_and_recv_seq(seq, &payload, self.cmd_timeout)?;
        verify_27_01_ok(&resp, "set CAN filter (27 01 63 05)")
    }

    fn alloc_seq(&mut self) -> u8 {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        if self.next_seq < POST_UNLOCK_SEQ_START && self.unlocked {
            self.next_seq = POST_UNLOCK_SEQ_START;
        }
        seq
    }

    fn send_and_recv_seq(
        &mut self,
        expected_seq: u8,
        payload: &[u8],
        timeout: Duration,
    ) -> Result<Vec<u8>, ObdError> {
        let wire = KingProFrame::tx(payload.to_vec()).encode()?;
        self.stream.write_all(&wire)?;

        let deadline = Instant::now() + timeout;
        let mut scratch = [0_u8; 512];

        loop {
            while let Some(frame) = KingProFrame::decode_next(&mut self.rx_buf)? {
                if frame.direction != FrameDirection::DongleToHost {
                    continue;
                }
                if frame.is_nack() {
                    return Err(ObdError::Nack {
                        seq: frame.payload[0],
                        code: [frame.payload[1], frame.payload[2]],
                    });
                }
                // Tolerate delayed duplicate frames (e.g. stale 0x01 61 17 00) by matching SEQ.
                if frame.seq() != Some(expected_seq) {
                    continue;
                }
                return Ok(frame.payload);
            }

            let now = Instant::now();
            if now >= deadline {
                return Err(ObdError::Timeout {
                    operation: "KingPro VCI frame response",
                });
            }
            let remaining = deadline.saturating_duration_since(now);
            let n = self.stream.read_chunk(&mut scratch, remaining)?;
            if n == 0 {
                return Err(ObdError::Protocol(
                    "unexpected EOF on KingPro VCI stream".to_owned(),
                ));
            }
            self.rx_buf.extend_from_slice(&scratch[..n]);
        }
    }
}

impl<S: ByteStream> CanTransport for KingProSession<S> {
    fn open_can(&mut self, bus: CanBus, filter: CanFilter) -> Result<(), ObdError> {
        self.init_pin_mux(bus)?;
        self.open_raw_can_only(bus)?;
        self.set_can_filter(filter)
    }

    fn send_frame(&mut self, frame: &CanFrame) -> Result<(), ObdError> {
        let seq = self.alloc_seq();
        let Ok(id_u16) = u16::try_from(frame.id) else {
            return Err(ObdError::Protocol(format!(
                "KingPro 27 01 63 04 expects 11-bit CAN ID, got 0x{:X}",
                frame.id
            )));
        };
        let [id_hi, id_lo] = id_u16.to_be_bytes();
        let dlc = frame.dlc.min(8);

        let mut payload = Vec::with_capacity(23);
        payload.extend_from_slice(&[
            seq, 0x27, 0x01, 0x63, 0x04, 0x04, 0x01, 0x11, 0x00, 0x00, 0x00, 0x00, 0x00, dlc,
            id_hi, id_lo,
        ]);
        payload.extend_from_slice(&frame.data[..usize::from(dlc)]);

        let resp = self.send_and_recv_seq(seq, &payload, self.cmd_timeout)?;
        verify_27_01_ok(&resp, "CAN TX (27 01 63 04)")
    }

    fn poll_frames(&mut self, timeout: Duration) -> Result<Vec<CanFrame>, ObdError> {
        let seq = self.alloc_seq();
        let resp = self.send_and_recv_seq(seq, &[seq, 0x27, 0x01, 0x63, 0x03], timeout)?;
        if resp.len() >= 3 && resp[1] == 0x67 && resp[2] == 0x04 {
            return Err(ObdError::Locked);
        }
        if resp.len() < 6 || resp[1] != 0x67 || resp[2] != 0x01 {
            return Err(ObdError::Protocol(
                "unexpected CAN RX poll (27 01 63 03) response".to_owned(),
            ));
        }
        let count = usize::from(resp[5]);
        let mut frames = Vec::with_capacity(count);
        let mut pos = 6;
        for _ in 0..count {
            // Entry format: 11 00 00 00 <ts u16 BE> <dlc u8> <can_id u16 BE> <data[dlc]>
            if pos + 9 > resp.len() {
                return Err(ObdError::Protocol(
                    "truncated CAN RX entry in 27 01 63 03 response".to_owned(),
                ));
            }
            let ts = u64::from(u16::from_be_bytes([resp[pos + 4], resp[pos + 5]]));
            let dlc = resp[pos + 6].min(8);
            let can_id = u32::from(u16::from_be_bytes([resp[pos + 7], resp[pos + 8]]));
            pos += 9;
            if pos + usize::from(dlc) > resp.len() {
                return Err(ObdError::Protocol(
                    "truncated CAN RX payload bytes in 27 01 63 03 response".to_owned(),
                ));
            }
            let mut data = [0_u8; 8];
            data[..usize::from(dlc)].copy_from_slice(&resp[pos..pos + usize::from(dlc)]);
            pos += usize::from(dlc);
            frames.push(CanFrame {
                id: can_id,
                data,
                dlc,
                timestamp_ms: ts,
            });
        }
        Ok(frames)
    }

    fn close_can(&mut self) -> Result<(), ObdError> {
        let seq = self.alloc_seq();
        let resp =
            self.send_and_recv_seq(seq, &[seq, 0x27, 0x01, 0x63, 0x02, 0x04], self.cmd_timeout)?;
        verify_27_01_ok(&resp, "close CAN (27 01 63 02 04)")
    }
}

fn verify_27_01_ok(resp: &[u8], op: &str) -> Result<(), ObdError> {
    if resp.len() >= 3 && resp[1] == 0x67 && resp[2] == 0x04 {
        return Err(ObdError::Locked);
    }
    if resp.len() >= 5 && resp[1] == 0x67 && resp[2] == 0x01 && resp[3] == 0xFF && resp[4] == 0x01 {
        return Err(ObdError::PinMuxRequired);
    }
    if resp.len() >= 5 && resp[1] == 0x67 && resp[2] == 0x01 && resp[3] == 0xFF && resp[4] == 0x00 {
        return Ok(());
    }
    Err(ObdError::Protocol(format!("unexpected response for {op}")))
}

fn parse_tlv_strings(mut slice: &[u8]) -> Result<Vec<String>, ObdError> {
    let mut out = Vec::new();
    while slice.len() >= 2 {
        let len = usize::from(u16::from_be_bytes([slice[0], slice[1]]));
        slice = &slice[2..];
        if len > slice.len() {
            return Err(ObdError::Protocol(
                "truncated TLV string in KingPro response".to_owned(),
            ));
        }
        let raw = &slice[..len];
        let trimmed = raw
            .iter()
            .copied()
            .take_while(|&b| b != 0)
            .collect::<Vec<u8>>();
        out.push(String::from_utf8_lossy(&trimmed).trim().to_owned());
        slice = &slice[len..];
    }
    Ok(out)
}

fn mask_identifier(raw: &str) -> String {
    let clean = raw.trim();
    if clean.len() <= 4 {
        return "****".to_owned();
    }
    format!("****{}", &clean[clean.len() - 4..])
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{FirmwareInfo, KingProSession};
    use crate::error::ObdError;
    use crate::kingpro::diagnoselog::UnlockBlobs;
    use crate::kingpro::frame::KingProFrame;
    use crate::transport::{CanBus, CanFilter, CanFrame, CanTransport, MockByteStream};

    fn rx_bytes(payload: &[u8]) -> Vec<u8> {
        KingProFrame::rx(payload.to_vec())
            .encode()
            .unwrap_or_default()
    }

    fn tlv(s: &str) -> Vec<u8> {
        let bytes = s.as_bytes();
        #[allow(clippy::cast_possible_truncation)]
        let len = bytes.len() as u16;
        let mut out = len.to_be_bytes().to_vec();
        out.extend_from_slice(bytes);
        out
    }

    fn synthetic_blobs() -> UnlockBlobs {
        let mut auth = vec![0x00, 0x21, 0x18, 0x02];
        auth.resize(32, 0xAA);
        let mut sw = vec![0x01, 0x21, 0x17, 0x00];
        sw.resize(32, 0xBB);
        UnlockBlobs::new(auth, sw).unwrap_or_else(|_| unreachable!())
    }

    #[test]
    fn handles_cold_boot_locked_67_04_and_missing_pin_mux_67_01_ff_01() {
        let mut stream = MockByteStream::new();
        // Cold boot without unlock -> 67 04
        stream.push_rx(rx_bytes(&[0x02, 0x67, 0x04]));
        // Open CAN without pin-mux -> 67 01 ff 01
        stream.push_rx(rx_bytes(&[0x03, 0x67, 0x01, 0xFF, 0x01]));

        let mut sess = KingProSession::new(stream).with_timeout(Duration::from_millis(50));
        assert!(matches!(
            sess.init_pin_mux(CanBus::HsCan500k),
            Err(ObdError::Locked)
        ));
        assert!(matches!(
            sess.open_raw_can_only(CanBus::HsCan500k),
            Err(ObdError::PinMuxRequired)
        ));
    }

    #[test]
    fn tolerates_duplicate_61_17_00_and_starts_post_unlock_seq_at_0x10() {
        let mut stream = MockByteStream::new();
        // 21 18 02 -> 61 18 02 00 <5B nonce>
        stream.push_rx(rx_bytes(&[
            0x00, 0x61, 0x18, 0x02, 0x00, 0x11, 0x22, 0x33, 0x44, 0x55,
        ]));
        // 21 17 00 -> 61 17 00 (followed by delayed duplicate 01 61 17 00!)
        stream.push_rx(rx_bytes(&[0x01, 0x61, 0x17, 0x00]));
        stream.push_rx(rx_bytes(&[0x01, 0x61, 0x17, 0x00]));
        // Post-unlock pin-mux uses SEQ 0x10, open CAN uses 0x11, filter uses 0x12
        stream.push_rx(rx_bytes(&[0x10, 0x67, 0x01, 0xFF, 0x00]));
        stream.push_rx(rx_bytes(&[0x11, 0x67, 0x01, 0xFF, 0x00]));
        stream.push_rx(rx_bytes(&[0x12, 0x67, 0x01, 0xFF, 0x00]));

        let mut sess = KingProSession::new(stream).with_timeout(Duration::from_millis(50));
        let blobs = synthetic_blobs();
        assert!(sess.unlock_layer1(&blobs).is_ok());
        assert!(
            sess.open_can(CanBus::MsCan125k, CanFilter::obd2_responses())
                .is_ok()
        );
    }

    #[test]
    fn parses_multi_frame_rx_poll_and_firmware_compatibility() {
        let mut stream = MockByteStream::new();
        let mut fw_payload = vec![0x02, 0x61, 0x05];
        fw_payload.extend(tlv("V1.33.001"));
        fw_payload.extend(tlv("V33.02"));
        fw_payload.extend(tlv("V02.24"));
        fw_payload.extend(tlv("V03.00"));
        stream.push_rx(rx_bytes(&fw_payload));

        // 27 01 63 03 poll returning 2 CAN frames
        let mut poll = vec![0x03, 0x67, 0x01, 0x00, 0x00, 0x02];
        // Frame 1: id 0x07E8, dlc 8
        poll.extend_from_slice(&[
            0x11, 0x00, 0x00, 0x00, 0x00, 0x10, 0x08, 0x07, 0xE8, 0x04, 0x41, 0x0C, 0x0B, 0xB8,
            0x00, 0x00, 0x00,
        ]);
        // Frame 2: id 0x07E8, dlc 8
        poll.extend_from_slice(&[
            0x11, 0x00, 0x00, 0x00, 0x00, 0x20, 0x08, 0x07, 0xE8, 0x04, 0x41, 0x42, 0x36, 0xB0,
            0x00, 0x00, 0x00,
        ]);
        stream.push_rx(rx_bytes(&poll));
        // Close CAN
        stream.push_rx(rx_bytes(&[0x04, 0x67, 0x01, 0xFF, 0x00]));

        let mut sess = KingProSession::new(stream).with_timeout(Duration::from_millis(50));
        let fw = sess.query_firmware().ok();
        assert_eq!(
            fw,
            Some(FirmwareInfo {
                boot: "V1.33.001".to_owned(),
                download: "V33.02".to_owned(),
                c02: "V02.24".to_owned(),
                c03: "V03.00".to_owned(),
            })
        );
        assert!(fw.as_ref().is_some_and(FirmwareInfo::is_known_compatible));

        let frames = sess
            .poll_frames(Duration::from_millis(50))
            .unwrap_or_default();
        assert_eq!(frames.len(), 2);
        assert_eq!(
            frames[0],
            CanFrame {
                id: 0x07E8,
                data: [0x04, 0x41, 0x0C, 0x0B, 0xB8, 0x00, 0x00, 0x00],
                dlc: 8,
                timestamp_ms: 0x0010,
            }
        );
        assert!(sess.close_can().is_ok());

        let newer = FirmwareInfo {
            boot: "V1.99.000".to_owned(),
            download: "V99.00".to_owned(),
            c02: String::new(),
            c03: String::new(),
        };
        assert!(!newer.is_known_compatible());
        assert!(newer.compatibility_warning().is_some());
    }
}
