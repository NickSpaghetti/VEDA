//! Core CAN, byte-stream, and OBD-II transport abstractions plus deterministic mocks.

use std::collections::VecDeque;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use veda_core::data_pack::SignalDefPackEntry;

use crate::error::ObdError;
use crate::obd::PCM_PHYSICAL_RX_ID;

/// A single raw Controller Area Network (CAN) frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanFrame {
    /// Arbitration identifier (11-bit standard or 29-bit extended).
    pub id: u32,
    /// Fixed 8-byte payload buffer (only the first `dlc` bytes are valid).
    pub data: [u8; 8],
    /// Data length code (`0..=8`).
    pub dlc: u8,
    /// Adapter or host timestamp in milliseconds.
    pub timestamp_ms: u64,
}

impl CanFrame {
    /// Builds a new CAN frame from a slice (capped at 8 bytes, zero-padded).
    #[must_use]
    pub fn new(id: u32, bytes: &[u8]) -> Self {
        let mut data = [0_u8; 8];
        let copy_len = bytes.len().min(8);
        data[..copy_len].copy_from_slice(&bytes[..copy_len]);
        #[allow(clippy::cast_possible_truncation)]
        let dlc = copy_len as u8;
        Self {
            id,
            data,
            dlc,
            timestamp_ms: 0,
        }
    }

    /// Returns the valid payload slice according to `dlc` (clamped to 8).
    #[must_use]
    pub fn data_slice(&self) -> &[u8] {
        let len = usize::from(self.dlc).min(8);
        &self.data[..len]
    }
}

/// Target CAN bus profile (baud rate and OBD-II DLC pin-mux configuration).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CanBus {
    /// High-Speed CAN on OBD-II pins 6 and 14 at 500 kbps.
    HsCan500k,
    /// Medium-Speed CAN on OBD-II pins 3 and 11 at 125 kbps (e.g., Ford MS-CAN).
    MsCan125k,
    /// Custom baud rate and adapter pin-mux pair.
    Custom {
        /// Bus baud rate in bits per second.
        baud: u32,
        /// Adapter CAN-High mux index.
        pin_hi: u8,
        /// Adapter CAN-Low mux index.
        pin_lo: u8,
    },
}

impl CanBus {
    /// Returns the nominal baud rate in bits per second.
    #[must_use]
    pub const fn baud(self) -> u32 {
        match self {
            Self::HsCan500k => 500_000,
            Self::MsCan125k => 125_000,
            Self::Custom { baud, .. } => baud,
        }
    }

    /// Returns the `KingPro` pin-mux `(pin_hi, pin_lo)` pair for this bus.
    #[must_use]
    pub const fn pin_pair(self) -> (u8, u8) {
        match self {
            Self::HsCan500k => (0x0A, 0x09),
            Self::MsCan125k => (0x06, 0x05),
            Self::Custom { pin_hi, pin_lo, .. } => (pin_hi, pin_lo),
        }
    }

    /// Canonical lowercase slug for CLI flags, TOML Data Packs, and JSON APIs.
    #[must_use]
    pub const fn as_slug(self) -> &'static str {
        match self {
            Self::HsCan500k => "hs-can",
            Self::MsCan125k => "ms-can",
            Self::Custom { .. } => "custom",
        }
    }

    /// Human-readable label for CLI and UI summaries.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::HsCan500k => "HS-CAN (500 kbps, pins 6/14)",
            Self::MsCan125k => "MS-CAN (125 kbps, pins 3/11)",
            Self::Custom { .. } => "Custom CAN",
        }
    }

    /// Parses a short bus identifier (`hs-can` or `ms-can`).
    #[must_use]
    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug.trim().to_ascii_lowercase().as_str() {
            "hs" | "hscan" | "hs-can" | "500k" => Some(Self::HsCan500k),
            "ms" | "mscan" | "ms-can" | "125k" => Some(Self::MsCan125k),
            _ => None,
        }
    }
}

/// Hardware acceptance filter for raw CAN reception.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanFilter {
    /// Base CAN identifier to match.
    pub id: u32,
    /// Bitmask applied to incoming CAN identifiers.
    pub mask: u32,
}

impl CanFilter {
    /// Matches standard OBD-II ECU response identifiers `0x7E8..=0x7EF`.
    #[must_use]
    pub const fn obd2_responses() -> Self {
        Self {
            id: 0x07E8,
            mask: 0x07F8,
        }
    }

    /// Matches a single exact 11-bit CAN identifier.
    #[must_use]
    pub const fn exact(id: u32) -> Self {
        Self { id, mask: 0x07FF }
    }

    /// Computes the tightest hardware acceptance filter covering standard PCM `0x7E8` and all
    /// `rx_id` targets in `signal_defs`.
    ///
    /// Keeps [`Self::obd2_responses`] (`0x7E8 / 0x7F8`) when all active signals target standard
    /// OBD-II ECUs `0x7E8..=0x7EF`, and widens to the bitwise covering mask otherwise.
    #[must_use]
    pub fn for_signal_defs(signal_defs: &[SignalDefPackEntry]) -> Self {
        let all_standard_obd = signal_defs
            .iter()
            .all(|sig| (0x7E8..=0x7EF).contains(&sig.rx_id));
        if all_standard_obd {
            return Self::obd2_responses();
        }
        let mut diff: u32 = 0;
        let mut max_id: u32 = PCM_PHYSICAL_RX_ID;
        for sig in signal_defs {
            diff |= sig.rx_id ^ PCM_PHYSICAL_RX_ID;
            max_id = max_id.max(sig.rx_id);
        }
        let full_mask: u32 = if max_id <= 0x7FF { 0x7FF } else { 0x1FFF_FFFF };
        let mask = full_mask & !diff;
        Self {
            id: PCM_PHYSICAL_RX_ID & mask,
            mask,
        }
    }
}

/// Synchronous byte pipe abstraction enabling sans-I/O protocol testing.
pub trait ByteStream {
    /// Writes all bytes to the underlying transport.
    ///
    /// # Errors
    /// Returns [`ObdError::Io`] or [`ObdError::Timeout`] if the write fails.
    fn write_all(&mut self, data: &[u8]) -> Result<(), ObdError>;

    /// Reads up to `buf.len()` bytes, waiting at most `timeout`.
    ///
    /// Returns `Ok(0)` only on clean EOF; returns [`ObdError::Timeout`] when no
    /// bytes arrive within `timeout`.
    ///
    /// # Errors
    /// Returns [`ObdError::Timeout`] or [`ObdError::Io`] on failure.
    fn read_chunk(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize, ObdError>;
}

impl<S: ByteStream + ?Sized> ByteStream for Box<S> {
    fn write_all(&mut self, data: &[u8]) -> Result<(), ObdError> {
        (**self).write_all(data)
    }

    fn read_chunk(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize, ObdError> {
        (**self).read_chunk(buf, timeout)
    }
}

/// Raw CAN bus transport implemented by `KingPro` VCI, `SocketCAN`, and future adapters.
pub trait CanTransport {
    /// Configures the transceiver, opens the CAN controller, and applies a hardware filter.
    ///
    /// # Errors
    /// Returns [`ObdError`] if the adapter is locked, uninitialized, or rejects the bus settings.
    fn open_can(&mut self, bus: CanBus, filter: CanFilter) -> Result<(), ObdError>;

    /// Transmits a single CAN frame.
    ///
    /// # Errors
    /// Returns [`ObdError`] if the frame cannot be transmitted.
    fn send_frame(&mut self, frame: &CanFrame) -> Result<(), ObdError>;

    /// Polls or waits for incoming CAN frames up to `timeout`.
    ///
    /// # Errors
    /// Returns [`ObdError`] if the adapter fails or times out.
    fn poll_frames(&mut self, timeout: Duration) -> Result<Vec<CanFrame>, ObdError>;

    /// Closes the active CAN channel cleanly.
    ///
    /// # Errors
    /// Returns [`ObdError`] if the adapter rejects the close request.
    fn close_can(&mut self) -> Result<(), ObdError>;
}

/// High-level OBD-II / UDS request-response transport.
///
/// Implemented by software ISO-TP over any [`CanTransport`] as well as future
/// ELM327 / STN backends (including pre-2008 K-Line, ISO-9141, KWP2000, and J1850).
pub trait ObdTransport {
    /// Sends an OBD-II or UDS service request payload and returns the reassembled response payload.
    ///
    /// # Errors
    /// Returns [`ObdError`] on timeout, framing error, or transport failure.
    fn request_payload(
        &mut self,
        tx_id: u32,
        rx_id: u32,
        payload: &[u8],
        timeout: Duration,
    ) -> Result<Vec<u8>, ObdError>;
}

/// Deterministic in-memory [`ByteStream`] for unit and integration tests.
#[derive(Debug, Default)]
pub struct MockByteStream {
    rx_chunks: VecDeque<Vec<u8>>,
    tx_log: Vec<Vec<u8>>,
}

impl MockByteStream {
    /// Creates an empty mock byte stream.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Enqueues a raw byte chunk to be returned by subsequent `read_chunk` calls.
    pub fn push_rx(&mut self, bytes: Vec<u8>) {
        self.rx_chunks.push_back(bytes);
    }

    /// Returns all transmitted byte buffers recorded so far.
    #[must_use]
    pub fn tx_log(&self) -> &[Vec<u8>] {
        &self.tx_log
    }
}

impl ByteStream for MockByteStream {
    fn write_all(&mut self, data: &[u8]) -> Result<(), ObdError> {
        self.tx_log.push(data.to_vec());
        Ok(())
    }

    fn read_chunk(&mut self, buf: &mut [u8], _timeout: Duration) -> Result<usize, ObdError> {
        let Some(mut chunk) = self.rx_chunks.pop_front() else {
            return Err(ObdError::Timeout {
                operation: "mock byte stream read",
            });
        };
        let copy_len = chunk.len().min(buf.len());
        buf[..copy_len].copy_from_slice(&chunk[..copy_len]);
        if copy_len < chunk.len() {
            let remainder = chunk.split_off(copy_len);
            self.rx_chunks.push_front(remainder);
        }
        Ok(copy_len)
    }
}

/// Deterministic in-memory [`CanTransport`] for ISO-TP and OBD-II tests.
#[derive(Debug, Default)]
pub struct MockCanTransport {
    rx_batches: VecDeque<Vec<CanFrame>>,
    tx_frames: Vec<CanFrame>,
    opened: Option<(CanBus, CanFilter)>,
    closed_count: usize,
}

impl MockCanTransport {
    /// Creates an empty mock CAN transport.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Enqueues a batch of frames returned by the next `poll_frames` call.
    pub fn push_rx_batch(&mut self, frames: Vec<CanFrame>) {
        self.rx_batches.push_back(frames);
    }

    /// Returns all transmitted CAN frames recorded so far.
    #[must_use]
    pub fn tx_frames(&self) -> &[CanFrame] {
        &self.tx_frames
    }

    /// Returns the last `(bus, filter)` passed to `open_can`, if any.
    #[must_use]
    pub const fn opened(&self) -> Option<(CanBus, CanFilter)> {
        self.opened
    }

    /// Returns how many times `close_can` was invoked.
    #[must_use]
    pub const fn closed_count(&self) -> usize {
        self.closed_count
    }
}

impl CanTransport for MockCanTransport {
    fn open_can(&mut self, bus: CanBus, filter: CanFilter) -> Result<(), ObdError> {
        self.opened = Some((bus, filter));
        Ok(())
    }

    fn send_frame(&mut self, frame: &CanFrame) -> Result<(), ObdError> {
        self.tx_frames.push(frame.clone());
        Ok(())
    }

    fn poll_frames(&mut self, _timeout: Duration) -> Result<Vec<CanFrame>, ObdError> {
        self.rx_batches.pop_front().ok_or(ObdError::Timeout {
            operation: "mock CAN poll",
        })
    }

    fn close_can(&mut self) -> Result<(), ObdError> {
        self.closed_count = self.closed_count.saturating_add(1);
        Ok(())
    }
}
