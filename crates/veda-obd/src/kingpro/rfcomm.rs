//! Cross-platform RFCOMM / serial device byte streams (`#![forbid(unsafe_code)]`).
//!
//! - **Linux (default):** Native `BlueZ` `AF_BLUETOOTH` RFCOMM channel 1 via `bluer`
//!   (`features = ["rfcomm"]` — zero `dbus`, zero `sudo rfcomm bind`), plus `/dev/rfcommN` fallback.
//! - **macOS & Windows:** Safe `DeviceByteStream` over `/dev/cu.<Dongle>-*` or `\\.\COMx`.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::ObdError;
use crate::transport::ByteStream;

/// A paired Bluetooth adapter or serial device discovered on the host OS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairedAdapter {
    /// Bluetooth MAC address (`AA:BB:CC:DD:EE:FF`) or device path (`/dev/cu.*`, `/dev/rfcomm0`).
    pub address: String,
    /// Human-readable adapter label reported by the OS.
    pub name: String,
}

/// Discovers paired Bluetooth adapters or serial devices on the local host (zero new crates, zero regex).
///
/// - **Linux**: parses `bluetoothctl devices Paired` (plus any `/dev/rfcomm*` nodes).
/// - **macOS**: lists `/dev/cu.*` serial endpoints (excluding `cu.Bluetooth-Incoming-Port`).
/// - **Other OSes**: returns an empty list (use manual `\\.\COMx` override).
///
/// **Blocking-only:** Run inside `tokio::task::spawn_blocking` from async servers.
#[must_use]
pub fn discover_paired_adapters() -> Vec<PairedAdapter> {
    #[cfg(target_os = "linux")]
    {
        let mut found = Vec::new();
        if let Ok(output) = std::process::Command::new("bluetoothctl")
            .args(["devices", "Paired"])
            .output()
            && output.status.success()
        {
            let text = String::from_utf8_lossy(&output.stdout);
            found.extend(parse_bluetoothctl_devices(&text));
        }
        if let Ok(entries) = std::fs::read_dir("/dev") {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with("rfcomm") {
                    let path = format!("/dev/{name}");
                    found.push(PairedAdapter {
                        address: path.clone(),
                        name: format!("RFCOMM Device ({path})"),
                    });
                }
            }
        }
        found
    }
    #[cfg(target_os = "macos")]
    {
        let mut found = Vec::new();
        if let Ok(entries) = std::fs::read_dir("/dev") {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with("cu.") && name != "cu.Bluetooth-Incoming-Port" {
                    let path = format!("/dev/{name}");
                    found.push(PairedAdapter {
                        address: path,
                        name,
                    });
                }
            }
        }
        found.sort_by(|a, b| a.address.cmp(&b.address));
        found
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        Vec::new()
    }
}

/// Parses `bluetoothctl devices Paired` stdout lines (`Device <MAC> <Name>`) without regex.
#[must_use]
pub fn parse_bluetoothctl_devices(stdout: &str) -> Vec<PairedAdapter> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("Device ") else {
            continue;
        };
        let mut parts = rest.splitn(2, ' ');
        let Some(mac_str) = parts.next() else {
            continue;
        };
        if parse_bluetooth_mac(mac_str).is_none() {
            continue;
        }
        let name = parts
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(mac_str)
            .to_owned();
        out.push(PairedAdapter {
            address: mac_str.to_ascii_uppercase(),
            name,
        });
    }
    out
}

/// Number of retries when back-to-back RFCOMM connects hit transient kernel/BlueZ errors
/// (`EBUSY`, `ENOTCONN`, `ECONNRESET`, `EHOSTDOWN`).
const RFCOMM_MAX_RETRIES: usize = 3;
/// Delay between RFCOMM connect retries while `BlueZ` finishes releasing a prior ACL link.
const RFCOMM_RETRY_BACKOFF: Duration = Duration::from_millis(500);

/// Parses a Classic Bluetooth MAC address (`AA:BB:CC:DD:EE:FF` or `AA-BB-CC-DD-EE-FF`) without regex.
#[must_use]
pub fn parse_bluetooth_mac(raw: &str) -> Option<[u8; 6]> {
    let trimmed = raw.trim();
    let sep = if trimmed.contains(':') {
        ':'
    } else if trimmed.contains('-') {
        '-'
    } else {
        return None;
    };
    let parts: Vec<&str> = trimmed.split(sep).collect();
    if parts.len() != 6 {
        return None;
    }
    let mut out = [0_u8; 6];
    for (idx, part) in parts.iter().enumerate() {
        if part.len() != 2 {
            return None;
        }
        out[idx] = u8::from_str_radix(part, 16).ok()?;
    }
    Some(out)
}

/// Safe cross-platform device file stream (`/dev/rfcommN`, `/dev/cu.*`, `\\.\COMx`).
///
/// **Blocking-only:** Always run on a dedicated OS thread or `tokio::task::spawn_blocking`.
/// Note that [`ByteStream::read_chunk`] performs a synchronous `File::read` and relies on
/// OS-configured serial/RFCOMM read timeouts (a silent device without OS timeouts will block).
#[derive(Debug)]
pub struct DeviceByteStream {
    file: File,
}

impl DeviceByteStream {
    /// Opens a serial/RFCOMM device node with automatic `EBUSY` retry/backoff.
    ///
    /// # Errors
    /// Returns [`ObdError::Io`] if the device cannot be opened after retries.
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self, ObdError> {
        let path_ref = path.as_ref();
        let mut attempt = 0;
        loop {
            match OpenOptions::new().read(true).write(true).open(path_ref) {
                Ok(file) => return Ok(Self { file }),
                Err(err) if is_retryable_bt_error(&err) && attempt < RFCOMM_MAX_RETRIES => {
                    attempt += 1;
                    thread::sleep(RFCOMM_RETRY_BACKOFF);
                }
                Err(err) => return Err(ObdError::Io(err)),
            }
        }
    }
}

impl ByteStream for DeviceByteStream {
    fn write_all(&mut self, data: &[u8]) -> Result<(), ObdError> {
        self.file.write_all(data)?;
        self.file.flush()?;
        Ok(())
    }

    fn read_chunk(&mut self, buf: &mut [u8], _timeout: Duration) -> Result<usize, ObdError> {
        let n = self.file.read(buf)?;
        Ok(n)
    }
}

/// Opens a `KingPro` RFCOMM byte stream from either a Bluetooth MAC address or a device path.
///
/// **Blocking-only:** Never invoke directly on a Tokio async worker thread; wrap calls in
/// `tokio::task::spawn_blocking` inside async servers such as `veda-web`.
///
/// - On **Linux**, passing a Bluetooth MAC (`AA:BB:CC:DD:EE:FF`) connects directly to
///   RFCOMM channel 1 via `BlueZ` (`bluer`) with zero `sudo rfcomm bind` required.
/// - On **macOS / Windows** (or when given a path like `/dev/rfcomm0`, `/dev/cu.*`, `\\.\COM3`),
///   opens [`DeviceByteStream`].
///
/// # Errors
/// Returns [`ObdError`] if the connection fails or if a raw MAC is supplied on a non-Linux OS.
pub fn open_kingpro_stream(
    target: &str,
    connect_timeout: Duration,
) -> Result<Box<dyn ByteStream + Send>, ObdError> {
    let trimmed = target.trim();
    if let Some(mac) = parse_bluetooth_mac(trimmed) {
        return open_bluez_rfcomm_channel1(mac, connect_timeout);
    }
    if trimmed.contains(':') && !trimmed.starts_with('/') && !trimmed.starts_with('\\') {
        return Err(ObdError::Protocol(
            "invalid Bluetooth MAC address (expected 6 hex pairs like AA:BB:CC:DD:EE:FF)"
                .to_owned(),
        ));
    }
    let dev = DeviceByteStream::open(trimmed)?;
    Ok(Box::new(dev))
}

#[cfg(target_os = "linux")]
mod linux_bluez {
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};

    use bluer::Address;
    use bluer::rfcomm::{SocketAddr, Stream};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::runtime::{Builder, Handle, Runtime};

    use super::{
        RFCOMM_MAX_RETRIES, RFCOMM_RETRY_BACKOFF, is_not_connected_error, is_retryable_bt_error,
    };
    use crate::error::ObdError;
    use crate::transport::ByteStream;

    /// Process-wide lightweight Tokio runtime shared across `BluezRfcommStream` connections
    /// when invoked from synchronous callers (such as `veda-cli`). Inside `tokio::task::spawn_blocking`,
    /// the existing runtime handle is reused directly with zero extra runtime allocation.
    static BLUEZ_RT: OnceLock<Result<Runtime, String>> = OnceLock::new();

    fn block_on_bluez<F: std::future::Future>(fut: F) -> Result<F::Output, ObdError> {
        if let Ok(handle) = Handle::try_current() {
            return Ok(handle.block_on(fut));
        }
        let res = BLUEZ_RT.get_or_init(|| {
            Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())
        });
        match res {
            Ok(rt) => Ok(rt.block_on(fut)),
            Err(msg) => Err(ObdError::Protocol(format!(
                "failed to initialize BlueZ RFCOMM runtime: {msg}"
            ))),
        }
    }

    /// Native Linux `BlueZ` RFCOMM channel 1 stream (`#![forbid(unsafe_code)]`, zero `dbus`).
    ///
    /// **Blocking-only:** Must be constructed and driven from a blocking thread
    /// (`tokio::task::spawn_blocking` inside async applications).
    #[derive(Debug)]
    pub struct BluezRfcommStream {
        stream: Stream,
    }

    impl BluezRfcommStream {
        /// Connects directly to `mac` on RFCOMM channel 1 with writable readiness gating and
        /// retry/backoff (`3 x 500 ms`) on transient `BlueZ` errors (`EBUSY`, `ENOTCONN`,
        /// `ECONNRESET`, `EHOSTDOWN`).
        ///
        /// # Errors
        /// Returns [`ObdError`] if the Bluetooth link cannot be established within `timeout`.
        pub fn connect_channel1(mac: [u8; 6], timeout: Duration) -> Result<Self, ObdError> {
            let addr = SocketAddr::new(Address::new(mac), 1);

            let stream = block_on_bluez(async {
                let mut attempt = 0;
                loop {
                    let connect_res = tokio::time::timeout(timeout, Stream::connect(addr)).await;
                    match connect_res {
                        Ok(Ok(mut stream)) => {
                            let gate_deadline = Instant::now() + timeout;
                            let ready_res = async {
                                // In Linux `net/bluetooth/rfcomm/sock.c`, `RFCOMM_CONNINFO`
                                // (`conn_info()`) succeeds only once `sk->sk_state == BT_CONNECTED`,
                                // unlike `peer_addr()` which can return Ok during teardown.
                                loop {
                                    match stream.as_ref().conn_info() {
                                        Ok(_) => {
                                            let _ = stream.peer_addr()?;
                                            stream.flush().await?;
                                            return Ok(());
                                        }
                                        Err(err)
                                            if is_not_connected_error(&err)
                                                && Instant::now() < gate_deadline =>
                                        {
                                            tokio::time::sleep(Duration::from_millis(25)).await;
                                        }
                                        Err(err) => return Err(err),
                                    }
                                }
                            }
                            .await;

                            match ready_res {
                                Ok(()) => return Ok(stream),
                                Err(err)
                                    if is_retryable_bt_error(&err)
                                        && attempt < RFCOMM_MAX_RETRIES =>
                                {
                                    drop(stream);
                                    attempt += 1;
                                    tokio::time::sleep(RFCOMM_RETRY_BACKOFF).await;
                                }
                                Err(err) => return Err(ObdError::Io(err)),
                            }
                        }
                        Ok(Err(err))
                            if is_retryable_bt_error(&err) && attempt < RFCOMM_MAX_RETRIES =>
                        {
                            attempt += 1;
                            tokio::time::sleep(RFCOMM_RETRY_BACKOFF).await;
                        }
                        Ok(Err(err)) => return Err(ObdError::Io(err)),
                        Err(_) if attempt < RFCOMM_MAX_RETRIES => {
                            attempt += 1;
                            tokio::time::sleep(RFCOMM_RETRY_BACKOFF).await;
                        }
                        Err(_) => {
                            return Err(ObdError::Timeout {
                                operation: "BlueZ RFCOMM channel 1 connect",
                            });
                        }
                    }
                }
            })??;

            Ok(Self { stream })
        }
    }

    impl ByteStream for BluezRfcommStream {
        fn write_all(&mut self, data: &[u8]) -> Result<(), ObdError> {
            block_on_bluez(async {
                match self.stream.write_all(data).await {
                    Ok(()) => {
                        self.stream.flush().await?;
                        Ok::<(), ObdError>(())
                    }
                    Err(err) if is_not_connected_error(&err) => {
                        // Brief wait + `RFCOMM_CONNINFO` check for late DLC transition on first write.
                        tokio::time::sleep(Duration::from_millis(150)).await;
                        let _ = self.stream.as_ref().conn_info()?;
                        self.stream.write_all(data).await?;
                        self.stream.flush().await?;
                        Ok(())
                    }
                    Err(err) => Err(ObdError::Io(err)),
                }
            })?
        }

        fn read_chunk(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize, ObdError> {
            block_on_bluez(async {
                match tokio::time::timeout(timeout, self.stream.read(buf)).await {
                    Ok(Ok(n)) => Ok(n),
                    Ok(Err(err)) => Err(ObdError::Io(err)),
                    Err(_) => Err(ObdError::Timeout {
                        operation: "BlueZ RFCOMM read",
                    }),
                }
            })?
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux_bluez::BluezRfcommStream;

#[cfg(target_os = "linux")]
fn open_bluez_rfcomm_channel1(
    mac: [u8; 6],
    timeout: Duration,
) -> Result<Box<dyn ByteStream + Send>, ObdError> {
    let stream = BluezRfcommStream::connect_channel1(mac, timeout)?;
    Ok(Box::new(stream))
}

#[cfg(not(target_os = "linux"))]
fn open_bluez_rfcomm_channel1(
    _mac: [u8; 6],
    _timeout: Duration,
) -> Result<Box<dyn ByteStream + Send>, ObdError> {
    Err(ObdError::UnsupportedHardware(
        "Direct Bluetooth MAC connect uses Linux BlueZ. On macOS pass /dev/cu.<Dongle>-* and on Windows pass \\\\.\\COMx."
            .to_owned(),
    ))
}

fn is_not_connected_error(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::NotConnected || err.raw_os_error() == Some(107)
}

fn is_retryable_bt_error(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::ResourceBusy
            | io::ErrorKind::NotConnected
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::HostUnreachable
    ) || matches!(err.raw_os_error(), Some(16 | 104 | 107 | 112))
}

#[cfg(test)]
mod tests {
    use super::{PairedAdapter, parse_bluetooth_mac, parse_bluetoothctl_devices};

    #[test]
    fn parses_colon_and_hyphen_bluetooth_macs() {
        assert_eq!(
            parse_bluetooth_mac("AA:BB:CC:11:22:33"),
            Some([0xAA, 0xBB, 0xCC, 0x11, 0x22, 0x33])
        );
        assert_eq!(
            parse_bluetooth_mac("aa-bb-cc-11-22-33"),
            Some([0xAA, 0xBB, 0xCC, 0x11, 0x22, 0x33])
        );
        assert_eq!(parse_bluetooth_mac("/dev/rfcomm0"), None);
        assert_eq!(parse_bluetooth_mac("ZZ:BB:CC:11:22:33"), None);
    }

    #[test]
    fn parses_bluetoothctl_paired_devices_output() {
        let sample = "\
Device AA:BB:CC:11:22:33 KingPro-VCI\n\
Device dd:ee:ff:44:55:66 OBD-Adapter\n\
Malformed line without mac\n";
        let parsed = parse_bluetoothctl_devices(sample);
        assert_eq!(
            parsed,
            vec![
                PairedAdapter {
                    address: "AA:BB:CC:11:22:33".to_owned(),
                    name: "KingPro-VCI".to_owned(),
                },
                PairedAdapter {
                    address: "DD:EE:FF:44:55:66".to_owned(),
                    name: "OBD-Adapter".to_owned(),
                },
            ]
        );
    }
}
