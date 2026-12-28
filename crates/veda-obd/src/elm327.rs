//! Sans-I/O ELM327 / `STN21xx` / STN2255 ASCII AT-command [`ObdTransport`].
//!
//! Supports unlocked universal adapters (such as `Vgate` `vLinker` MS/MC+, `OBDLink` MX+/EX,
//! `WiCAN` PRO, and generic ELM327 dongles) over Bluetooth RFCOMM, USB serial, or Wi-Fi TCP,
//! including STN multi-bus switching (HS-CAN / Ford MS-CAN) and pre-2008 non-CAN auto-protocol.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::error::ObdError;
use crate::obd::{OBD2_FUNCTIONAL_TX_ID, PCM_PHYSICAL_TX_ID};
use crate::tcp::open_elm327_stream;
use crate::transport::{ByteStream, CanBus, ObdTransport};

/// Detected adapter command processor family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ElmChipKind {
    /// Standard ELM327 AT command set.
    Elm327,
    /// `OBD Solutions` `STN11xx` / `STN21xx` / STN2255 (`ST` extended commands + multi-bus).
    Stn,
}

/// Summary returned after initializing an ELM327 / STN adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ElmAdapterInfo {
    /// Detected chip family (`Elm327` or `Stn`).
    pub chip: ElmChipKind,
    /// Adapter identification string returned by `ATZ` / `ATI`.
    pub identity: String,
    /// Optional STN firmware identification string returned by `STI`.
    pub stn_version: Option<String>,
}

/// Sans-I/O ELM327 / STN transport over any [`ByteStream`].
#[derive(Debug)]
pub struct Elm327Transport<S: ByteStream> {
    stream: S,
    rx_buf: Vec<u8>,
    cmd_timeout: Duration,
    info: Option<ElmAdapterInfo>,
    can_bus_selected: bool,
    active_tx_id: Option<u32>,
    active_rx_id: Option<u32>,
}

impl Elm327Transport<Box<dyn ByteStream + Send>> {
    /// Connects to an ELM327 / `STN21xx` / STN2255 adapter over TCP, Bluetooth, or serial,
    /// runs standard AT initialization, and switches to `bus`.
    ///
    /// # Errors
    /// Returns [`ObdError`] if opening the stream, AT initialization, or bus switching fails.
    pub fn connect_and_init(
        target: &str,
        bus: CanBus,
        connect_timeout: Duration,
        cmd_timeout: Duration,
    ) -> Result<Self, ObdError> {
        let stream = open_elm327_stream(target, connect_timeout)?;
        let mut elm = Self::new(stream).with_timeout(cmd_timeout);
        let _ = elm.initialize()?;
        elm.switch_bus(bus)?;
        Ok(elm)
    }
}

impl<S: ByteStream> Elm327Transport<S> {
    /// Wraps `stream` in an uninitialized ELM327 / STN transport (call [`Self::initialize`] first).
    #[must_use]
    pub fn new(stream: S) -> Self {
        Self {
            stream,
            rx_buf: Vec::with_capacity(512),
            cmd_timeout: Duration::from_secs(3),
            info: None,
            can_bus_selected: false,
            active_tx_id: None,
            active_rx_id: None,
        }
    }

    /// Overrides the default AT-command response timeout.
    #[must_use]
    pub const fn with_timeout(mut self, timeout: Duration) -> Self {
        self.cmd_timeout = timeout;
        self
    }

    /// Returns the detected adapter info after [`Self::initialize`] succeeds.
    #[must_use]
    pub const fn adapter_info(&self) -> Option<&ElmAdapterInfo> {
        self.info.as_ref()
    }

    /// Borrows the underlying byte stream.
    #[must_use]
    pub const fn stream(&self) -> &S {
        &self.stream
    }

    /// Runs standard ELM327 initialization (`ATZ`, `ATE0`, `ATL0`, `ATS0`, `ATH1`, `ATAT1`,
    /// `ATSP0`) and probes `STI` to detect `STN21xx` / STN2255 extended multi-bus support.
    ///
    /// # Errors
    /// Returns [`ObdError`] if the adapter does not respond or rejects core AT commands.
    pub fn initialize(&mut self) -> Result<ElmAdapterInfo, ObdError> {
        let identity = self.send_at("ATZ")?;
        let _ = self.send_at("ATE0")?;
        let _ = self.send_at("ATL0")?;
        let _ = self.send_at("ATS0")?;
        let _ = self.send_at("ATH1")?;
        let _ = self.send_at("ATAT1")?;
        let _ = self.send_at("ATSP0")?;

        let stn_reply = self.send_at("STI").unwrap_or_default();
        let is_stn = !stn_reply.is_empty()
            && !stn_reply.contains('?')
            && stn_reply.to_ascii_uppercase().contains("STN");

        let info = ElmAdapterInfo {
            chip: if is_stn {
                ElmChipKind::Stn
            } else {
                ElmChipKind::Elm327
            },
            identity: clean_first_line(&identity),
            stn_version: is_stn.then(|| clean_first_line(&stn_reply)),
        };
        self.info = Some(info.clone());
        self.can_bus_selected = false;
        self.active_tx_id = None;
        self.active_rx_id = None;
        Ok(info)
    }

    /// Switches CAN bus protocol on STN adapters (`STP 33` for HS-CAN 500k, `STP 53` for Ford MS-CAN
    /// 125k) or falls back to standard ELM327 `ATSP6` / `ATSP0`.
    ///
    /// # Errors
    /// Returns [`ObdError`] if the adapter rejects the protocol command or if MS-CAN is requested
    /// on a non-STN ELM327 adapter.
    pub fn switch_bus(&mut self, bus: CanBus) -> Result<(), ObdError> {
        let is_stn = self
            .info
            .as_ref()
            .is_some_and(|i| i.chip == ElmChipKind::Stn);
        let cmd = match (bus, is_stn) {
            (CanBus::HsCan500k, true) => "STP33",
            (CanBus::HsCan500k, false) => "ATSP6",
            (CanBus::MsCan125k, true) => "STP53",
            (CanBus::MsCan125k, false) => {
                return Err(ObdError::UnsupportedHardware(
                    "Ford MS-CAN (125 kbps, pins 3/11) requires an STN21xx/STN2255 adapter or KingPro VCI"
                        .to_owned(),
                ));
            }
            (CanBus::Custom { .. }, _) => "ATSP0",
        };
        let reply = self.send_at(cmd)?;
        if reply.contains('?') || reply.to_ascii_uppercase().contains("ERROR") {
            return Err(ObdError::Protocol(format!(
                "adapter rejected bus switch command {cmd}: {reply}"
            )));
        }
        self.can_bus_selected = !matches!(bus, CanBus::Custom { .. });
        self.active_tx_id = None;
        self.active_rx_id = None;
        Ok(())
    }

    /// Sends a raw AT/ST command terminated by `\r` and reads until the `>` prompt.
    ///
    /// # Errors
    /// Returns [`ObdError`] on write/read failure or timeout.
    pub fn send_at(&mut self, cmd: &str) -> Result<String, ObdError> {
        self.exchange_line(cmd, self.cmd_timeout)
    }

    fn configure_headers(&mut self, tx_id: u32, rx_id: u32) -> Result<(), ObdError> {
        // Under ATSP0 auto-protocol (including pre-2008 K-Line / ISO-9141 / KWP2000 / J1850),
        // default OBD-II addressing should not force CAN-only ATSH/ATCRA commands.
        if !self.can_bus_selected && (tx_id == OBD2_FUNCTIONAL_TX_ID || tx_id == PCM_PHYSICAL_TX_ID)
        {
            return Ok(());
        }
        if self.active_tx_id != Some(tx_id) {
            let cmd = if tx_id <= 0x7FF {
                format!("ATSH{tx_id:03X}")
            } else {
                format!("ATSH{tx_id:08X}")
            };
            let _ = self.send_at(&cmd)?;
            self.active_tx_id = Some(tx_id);
        }
        if self.active_rx_id != Some(rx_id) {
            let cmd = if rx_id <= 0x7FF {
                format!("ATCRA{rx_id:03X}")
            } else {
                format!("ATCRA{rx_id:08X}")
            };
            // ATCRA is CAN-only; ignore '?' on legacy non-CAN protocols.
            let _ = self.send_at(&cmd);
            self.active_rx_id = Some(rx_id);
        }
        Ok(())
    }

    fn exchange_line(&mut self, line: &str, timeout: Duration) -> Result<String, ObdError> {
        let mut wire = line.as_bytes().to_vec();
        wire.push(b'\r');
        self.stream.write_all(&wire)?;

        let deadline = Instant::now() + timeout;
        let mut scratch = [0_u8; 256];

        loop {
            if let Some(prompt_pos) = self.rx_buf.iter().position(|&b| b == b'>') {
                let raw: Vec<u8> = self.rx_buf.drain(..=prompt_pos).collect();
                let without_prompt = &raw[..raw.len().saturating_sub(1)];
                return Ok(String::from_utf8_lossy(without_prompt).trim().to_owned());
            }

            let now = Instant::now();
            if now >= deadline {
                return Err(ObdError::Timeout {
                    operation: "ELM327 prompt '>'",
                });
            }
            let remaining = deadline.saturating_duration_since(now);
            let n = self.stream.read_chunk(&mut scratch, remaining)?;
            if n == 0 {
                return Err(ObdError::Protocol(
                    "unexpected EOF on ELM327 stream".to_owned(),
                ));
            }
            self.rx_buf.extend_from_slice(&scratch[..n]);
        }
    }
}

impl<S: ByteStream> ObdTransport for Elm327Transport<S> {
    fn request_payload(
        &mut self,
        tx_id: u32,
        rx_id: u32,
        payload: &[u8],
        timeout: Duration,
    ) -> Result<Vec<u8>, ObdError> {
        self.configure_headers(tx_id, rx_id)?;
        let hex_req = encode_upper_hex(payload);
        let raw = self.exchange_line(&hex_req, timeout)?;
        parse_elm327_response(&raw, rx_id)
    }
}

/// Parses an ELM327 response block (single-frame or multi-frame ISO-TP, with or without `ATH1`
/// headers) into the reassembled OBD-II / UDS payload bytes without regex.
///
/// # Errors
/// Returns [`ObdError`] if the adapter reports `NO DATA`, `CAN ERROR`, `UNABLE TO CONNECT`,
/// or if no valid hex payload lines are present.
pub fn parse_elm327_response(raw: &str, expected_rx_id: u32) -> Result<Vec<u8>, ObdError> {
    let (expected_hdr, hdr_len) = if expected_rx_id <= 0x7FF {
        (format!("{expected_rx_id:03X}"), 3)
    } else {
        (format!("{expected_rx_id:08X}"), 8)
    };
    let mut frames: Vec<Vec<u8>> = Vec::new();
    let mut saw_no_data = false;

    for raw_line in raw.split(['\r', '\n']) {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let upper = line.to_ascii_uppercase();
        if upper.contains("SEARCHING") || upper.contains("BUS INIT") {
            continue;
        }
        if upper.contains("NO DATA") {
            saw_no_data = true;
            continue;
        }
        if upper.contains("UNABLE TO CONNECT")
            || upper.contains("CAN ERROR")
            || upper.contains("BUS ERROR")
            || upper == "?"
        {
            return Err(ObdError::Protocol(format!("ELM327 error: {line}")));
        }

        // Strip optional ELM327 multi-frame index prefix like "0:" or "1:".
        let stripped = if line.len() >= 2
            && line.as_bytes()[0].is_ascii_hexdigit()
            && line.as_bytes()[1] == b':'
        {
            line[2..].trim()
        } else {
            line
        };

        // Strip optional 11-bit (3-char) or 29-bit (8-char) CAN header when ATH1 is enabled.
        let compact: String = stripped
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .map(|c| c.to_ascii_uppercase())
            .collect();

        if compact.is_empty() {
            continue;
        }

        let payload_hex = if compact.len() > hdr_len
            && compact.starts_with(&expected_hdr)
            && (compact.len() - hdr_len).is_multiple_of(2)
        {
            &compact[hdr_len..]
        } else if compact.len() == 3 && compact.chars().all(|c| c.is_ascii_hexdigit()) {
            // Bare ISO-TP total length line (e.g. "014" before "0:490201...") — skip.
            continue;
        } else {
            compact.as_str()
        };

        if let Some(bytes) = decode_hex_bytes(payload_hex)
            && !bytes.is_empty()
        {
            frames.push(bytes);
        }
    }

    if frames.is_empty() {
        if saw_no_data {
            return Err(ObdError::Timeout {
                operation: "ELM327 ECU response (NO DATA)",
            });
        }
        return Err(ObdError::Protocol(format!(
            "no hex payload bytes in ELM327 response: '{raw}'"
        )));
    }

    Ok(reassemble_elm_frames(&frames))
}

fn is_uds_response_pending(frame: &[u8]) -> bool {
    // Raw payload without PCI byte: 7F <svc> 78
    if frame.len() >= 3 && frame[0] == 0x7F && frame[2] == 0x78 {
        return true;
    }
    // Single-frame ISO-TP with PCI byte: 03 7F <svc> 78 ...
    frame.len() >= 4 && frame[0] == 0x03 && frame[1] == 0x7F && frame[3] == 0x78
}

fn reassemble_elm_frames(frames: &[Vec<u8>]) -> Vec<u8> {
    // Filter out any UDS 0x78 (ResponsePending) frames preceding the real response.
    let filtered: Vec<&Vec<u8>> = frames
        .iter()
        .filter(|f| !is_uds_response_pending(f))
        .collect();
    let active: &[&Vec<u8>] = &filtered;
    if active.is_empty() {
        return Vec::new();
    }

    if active.len() == 1 {
        let f = active[0];
        // With ATH1 enabled, single-frame CAN responses start with PCI length byte (0x01..=0x07).
        if f.len() >= 2 && (1..=7).contains(&f[0]) && f.len() > usize::from(f[0]) {
            let sf_len = usize::from(f[0]);
            return f[1..=sf_len].to_vec();
        }
        return f.clone();
    }

    // Multi-frame ISO-TP with ATH1: FF starts with 0x1N LL, followed by CFs 0x21, 0x22, ...
    let first = active[0];
    if first.len() >= 2 && (first[0] >> 4) == 0x01 {
        let total_len = (usize::from(first[0] & 0x0F) << 8) | usize::from(first[1]);
        let mut out = Vec::with_capacity(total_len);
        out.extend_from_slice(&first[2..]);
        for cf in &active[1..] {
            if cf.len() >= 2 && (cf[0] >> 4) == 0x02 {
                out.extend_from_slice(&cf[1..]);
            }
        }
        out.truncate(total_len);
        return out;
    }

    // ELM327 pre-reassembled multi-line (0:, 1:, 2: without PCI bytes): concatenate directly.
    let mut out = Vec::new();
    for f in active {
        out.extend_from_slice(f);
    }
    out
}

fn clean_first_line(raw: &str) -> String {
    raw.split(['\r', '\n'])
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
        .to_owned()
}

fn encode_upper_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(char::from(HEX[usize::from(b >> 4)]));
        out.push(char::from(HEX[usize::from(b & 0x0F)]));
    }
    out
}

fn decode_hex_bytes(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Some(out)
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{Elm327Transport, ElmChipKind, parse_elm327_response};
    use crate::error::ObdError;
    use crate::transport::{CanBus, MockByteStream, ObdTransport};

    #[test]
    fn initializes_stn_adapter_switches_mscan_and_reads_mode01_and_multiframe_vin() {
        let mut mock = MockByteStream::new();
        // ATZ, ATE0, ATL0, ATS0, ATH1, ATAT1, ATSP0, STI
        mock.push_rx(b"ELM327 v2.3\r\r>".to_vec());
        mock.push_rx(b"OK\r>".to_vec());
        mock.push_rx(b"OK\r>".to_vec());
        mock.push_rx(b"OK\r>".to_vec());
        mock.push_rx(b"OK\r>".to_vec());
        mock.push_rx(b"OK\r>".to_vec());
        mock.push_rx(b"OK\r>".to_vec());
        mock.push_rx(b"STN2255 v5.6.5\r>".to_vec());
        // STP53 (Ford MS-CAN)
        mock.push_rx(b"OK\r>".to_vec());
        // ATSH7E0, ATCRA7E8, 010C -> 7E804410C0BB8
        mock.push_rx(b"OK\r>".to_vec());
        mock.push_rx(b"OK\r>".to_vec());
        mock.push_rx(b"SEARCHING...\r7E804410C0BB8\r>".to_vec());
        // 0902 multi-frame VIN (reuses cached ATSH/ATCRA!)
        mock.push_rx(b"7E81014490201314641\r7E82136503843463048\r7E82235303030303031\r>".to_vec());

        let mut elm = Elm327Transport::new(mock).with_timeout(Duration::from_millis(50));
        let info = elm.initialize().ok();
        assert_eq!(info.as_ref().map(|i| i.chip), Some(ElmChipKind::Stn));
        assert!(elm.switch_bus(CanBus::MsCan125k).is_ok());

        let rpm = elm
            .request_payload(0x7E0, 0x7E8, &[0x01, 0x0C], Duration::from_millis(50))
            .ok();
        assert_eq!(rpm, Some(vec![0x41, 0x0C, 0x0B, 0xB8]));

        let vin = elm
            .request_payload(0x7E0, 0x7E8, &[0x09, 0x02], Duration::from_millis(50))
            .ok();
        assert_eq!(vin, Some(b"\x49\x02\x011FA6P8CF0H5000001".to_vec()));
    }

    #[test]
    fn reports_no_data_as_timeout_and_rejects_mscan_on_plain_elm327() {
        let mut mock = MockByteStream::new();
        mock.push_rx(b"ELM327 v1.5\r>".to_vec());
        for _ in 0..6 {
            mock.push_rx(b"OK\r>".to_vec());
        }
        mock.push_rx(b"?\r>".to_vec());

        let mut elm = Elm327Transport::new(mock).with_timeout(Duration::from_millis(50));
        let info = elm.initialize().ok();
        assert_eq!(info.as_ref().map(|i| i.chip), Some(ElmChipKind::Elm327));
        assert!(matches!(
            elm.switch_bus(CanBus::MsCan125k),
            Err(ObdError::UnsupportedHardware(_))
        ));
        assert!(matches!(
            parse_elm327_response("NO DATA", 0x7E8),
            Err(ObdError::Timeout { .. })
        ));
    }

    #[test]
    fn handles_29bit_can_headers_and_filters_uds_response_pending_78() {
        // 29-bit CAN ECU response header 18DAF110 + single-frame RPM
        let ext = parse_elm327_response("18DAF11004410C0BB8", 0x18DA_F110).ok();
        assert_eq!(ext, Some(vec![0x41, 0x0C, 0x0B, 0xB8]));

        // UDS 0x78 ResponsePending followed by real 0x62 response in the same block
        let uds = parse_elm327_response("7E8037F2278\r7E80562F40C0C80", 0x7E8).ok();
        assert_eq!(uds, Some(vec![0x62, 0xF4, 0x0C, 0x0C, 0x80]));
    }
}
