//! `KingBolen` `KingPro` / Launch `EasyDiag` 4 VCI raw-CAN protocol implementation.

pub mod diagnoselog;
pub mod frame;
pub mod rfcomm;
pub mod session;

pub use diagnoselog::{
    DEFAULT_MAX_LOG_BYTES, DiagnoseLogScanner, ExtractedLogBlobs, MAX_UNLOCK_PAYLOAD_LEN,
    MIN_UNLOCK_PAYLOAD_LEN, UnlockBlobSummary, UnlockBlobs, extract_unlock_blobs,
    extract_unlock_blobs_from_reader,
};
pub use frame::{FrameDirection, KingProFrame, MAX_FRAME_PAYLOAD_LEN};
#[cfg(target_os = "linux")]
pub use rfcomm::BluezRfcommStream;
pub use rfcomm::{
    DeviceByteStream, PairedAdapter, discover_paired_adapters, open_kingpro_stream,
    parse_bluetooth_mac, parse_bluetoothctl_devices,
};
pub use session::{
    DongleIdentity, FirmwareInfo, KNOWN_COMPATIBLE_FIRMWARE, KingProSession, KnownFirmwareBaseline,
};
