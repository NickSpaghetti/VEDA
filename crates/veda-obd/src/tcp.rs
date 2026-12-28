//! Pure-Rust TCP [`ByteStream`] for Wi-Fi OBD-II / ELM327 / STN adapters (such as `WiCAN` PRO).

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::error::ObdError;
use crate::kingpro::rfcomm::{DeviceByteStream, open_kingpro_stream, parse_bluetooth_mac};
use crate::transport::ByteStream;

/// Synchronous TCP byte stream implementing [`ByteStream`] with per-call read timeouts.
///
/// **Blocking-only:** Run inside `tokio::task::spawn_blocking` when called from async servers.
#[derive(Debug)]
pub struct TcpByteStream {
    stream: TcpStream,
}

impl TcpByteStream {
    /// Connects to a Wi-Fi OBD-II adapter endpoint (`host:port`, for example `192.168.0.10:35000`).
    ///
    /// # Errors
    /// Returns [`ObdError::Io`] or [`ObdError::Protocol`] if resolution or TCP connect fails.
    pub fn connect(addr: &str, timeout: Duration) -> Result<Self, ObdError> {
        let sock_addr = resolve_first_socket_addr(addr)?;
        let stream = TcpStream::connect_timeout(&sock_addr, timeout)?;
        stream.set_nodelay(true)?;
        stream.set_write_timeout(Some(timeout))?;
        Ok(Self { stream })
    }
}

impl ByteStream for TcpByteStream {
    fn write_all(&mut self, data: &[u8]) -> Result<(), ObdError> {
        self.stream.write_all(data)?;
        self.stream.flush()?;
        Ok(())
    }

    fn read_chunk(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize, ObdError> {
        self.stream.set_read_timeout(Some(timeout))?;
        match self.stream.read(buf) {
            Ok(n) => Ok(n),
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                Err(ObdError::Timeout {
                    operation: "TCP OBD-II stream read",
                })
            }
            Err(err) => Err(ObdError::Io(err)),
        }
    }
}

/// Returns `true` when `target` looks like a `host:port` TCP endpoint (and not a Bluetooth MAC
/// or filesystem path).
#[must_use]
pub fn looks_like_tcp_endpoint(target: &str) -> bool {
    let trimmed = target.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || parse_bluetooth_mac(trimmed).is_some()
    {
        return false;
    }
    if let Some((host, port_str)) = trimmed.rsplit_once(':') {
        !host.is_empty() && port_str.parse::<u16>().is_ok()
    } else {
        false
    }
}

/// Opens a [`ByteStream`] for an ELM327 / STN adapter from a TCP endpoint (`host:port`),
/// Bluetooth MAC address (Linux `BlueZ` RFCOMM channel 1), or serial device path.
///
/// **Blocking-only:** Always wrap in `tokio::task::spawn_blocking` inside async servers.
///
/// # Errors
/// Returns [`ObdError`] if the underlying TCP, Bluetooth, or serial connection fails.
pub fn open_elm327_stream(
    target: &str,
    connect_timeout: Duration,
) -> Result<Box<dyn ByteStream + Send>, ObdError> {
    let trimmed = target.trim();
    if looks_like_tcp_endpoint(trimmed) {
        let tcp = TcpByteStream::connect(trimmed, connect_timeout)?;
        return Ok(Box::new(tcp));
    }
    if parse_bluetooth_mac(trimmed).is_some() {
        return open_kingpro_stream(trimmed, connect_timeout);
    }
    let dev = DeviceByteStream::open(trimmed)?;
    Ok(Box::new(dev))
}

fn resolve_first_socket_addr(addr: &str) -> Result<SocketAddr, ObdError> {
    let mut addrs = addr.to_socket_addrs().map_err(ObdError::Io)?;
    addrs
        .next()
        .ok_or_else(|| ObdError::Protocol(format!("could not resolve TCP endpoint '{addr}'")))
}

#[cfg(test)]
mod tests {
    use super::looks_like_tcp_endpoint;

    #[test]
    fn distinguishes_tcp_endpoints_from_macs_and_paths() {
        assert!(looks_like_tcp_endpoint("192.168.0.10:35000"));
        assert!(looks_like_tcp_endpoint("wican.local:3333"));
        assert!(!looks_like_tcp_endpoint("AA:BB:CC:DD:EE:FF"));
        assert!(!looks_like_tcp_endpoint("/dev/ttyUSB0"));
        assert!(!looks_like_tcp_endpoint("/dev/cu.usbserial-10"));
        assert!(!looks_like_tcp_endpoint(r"\\.\COM3"));
    }
}
