//! opentrack-compatible UDP pose protocol.
//!
//! Wire format: one datagram of 48 bytes, six little-endian `f64` values in the
//! order X, Y, Z (centimetres), Yaw, Pitch, Roll (degrees). This matches the
//! opentrack UDP tracker/protocol layout. Values are passed through without
//! sign changes, because rustytrack's conventions (see `rt_core`) follow
//! opentrack's: yaw right+, pitch up+, roll right+, X right+, Y up+, Z toward
//! the screen+.

use rt_core::{Error, Output, Pose, PoseSource, Result, TimedPose};
use serde::{Deserialize, Serialize};
use std::net::{ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

/// Size of one opentrack UDP datagram in bytes.
pub const PACKET_LEN: usize = 48;

/// Encode a pose as an opentrack UDP datagram (X, Y, Z, Yaw, Pitch, Roll).
pub fn encode(pose: &Pose) -> [u8; PACKET_LEN] {
    let mut out = [0u8; PACKET_LEN];
    // Wire order differs from `Pose` storage order (yaw, pitch, roll, x, y, z).
    let wire = [
        pose.x(),
        pose.y(),
        pose.z(),
        pose.yaw(),
        pose.pitch(),
        pose.roll(),
    ];
    for (chunk, v) in out.chunks_exact_mut(8).zip(wire) {
        chunk.copy_from_slice(&v.to_le_bytes());
    }
    out
}

/// Decode an opentrack UDP datagram. Returns `None` unless the slice is exactly
/// 48 bytes and every value is finite.
pub fn decode(buf: &[u8]) -> Option<Pose> {
    if buf.len() != PACKET_LEN {
        return None;
    }
    let mut v = [0.0f64; 6];
    for (dst, chunk) in v.iter_mut().zip(buf.chunks_exact(8)) {
        let mut b = [0u8; 8];
        b.copy_from_slice(chunk);
        *dst = f64::from_le_bytes(b);
    }
    if v.iter().any(|x| !x.is_finite()) {
        return None;
    }
    Some(Pose::new(v[3], v[4], v[5], v[0], v[1], v[2]))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UdpOutputConfig {
    /// Destination `host:port`.
    pub address: String,
}

impl Default for UdpOutputConfig {
    fn default() -> Self {
        Self {
            address: "127.0.0.1:4242".to_string(),
        }
    }
}

/// Sends each pose as an opentrack datagram to a fixed destination.
pub struct UdpOutput {
    socket: UdpSocket,
    name: String,
}

impl UdpOutput {
    pub fn new(config: UdpOutputConfig) -> Result<Self> {
        let target = config
            .address
            .to_socket_addrs()
            .map_err(|e| Error::Config(format!("bad UDP address '{}': {e}", config.address)))?
            .next()
            .ok_or_else(|| Error::Config(format!("no address for '{}'", config.address)))?;
        let socket = UdpSocket::bind("0.0.0.0:0")?;
        socket.set_nonblocking(true)?;
        socket.connect(target)?;
        Ok(Self {
            socket,
            name: format!("udp:{target}"),
        })
    }
}

impl Output for UdpOutput {
    fn name(&self) -> &str {
        &self.name
    }

    fn write(&mut self, pose: &Pose) -> Result<()> {
        let packet = encode(pose);
        match self.socket.send(&packet) {
            Ok(_) => Ok(()),
            // Receiver not listening (ICMP port unreachable) or send buffer full:
            // a lost pose is harmless for a real-time stream.
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::WouldBlock
                ) =>
            {
                Ok(())
            }
            Err(e) => Err(e.into()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UdpInputConfig {
    /// Local `host:port` to listen on.
    pub bind: String,
}

impl Default for UdpInputConfig {
    fn default() -> Self {
        Self {
            bind: "0.0.0.0:4242".to_string(),
        }
    }
}

/// Receives opentrack datagrams and yields the most recent valid pose.
pub struct UdpInput {
    socket: UdpSocket,
    name: String,
    buf: [u8; PACKET_LEN + 1],
}

impl UdpInput {
    pub fn bind(config: UdpInputConfig) -> Result<Self> {
        let socket = UdpSocket::bind(&config.bind)
            .map_err(|e| Error::Config(format!("cannot bind '{}': {e}", config.bind)))?;
        Ok(Self {
            name: format!("udp-in:{}", socket.local_addr()?),
            socket,
            buf: [0; PACKET_LEN + 1],
        })
    }

    /// Local address actually bound (useful with port 0).
    pub fn local_addr(&self) -> Result<std::net::SocketAddr> {
        Ok(self.socket.local_addr()?)
    }

    /// Receive one datagram into `buf`, returning the decoded pose if valid.
    fn recv_valid(&mut self) -> std::io::Result<Option<Pose>> {
        let n = self.socket.recv(&mut self.buf)?;
        Ok(decode(&self.buf[..n]))
    }
}

impl PoseSource for UdpInput {
    fn name(&self) -> &str {
        &self.name
    }

    fn start(&mut self) -> Result<()> {
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        Ok(())
    }

    /// Waits up to `timeout` for a packet, then drains everything already queued
    /// and returns the newest valid pose. Malformed packets are skipped.
    fn poll(&mut self, timeout: Duration) -> Result<Option<TimedPose>> {
        let deadline = Instant::now() + timeout;
        let mut latest: Option<Pose> = None;

        // Wait for the first datagram (or the deadline).
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            self.socket.set_nonblocking(false)?;
            self.socket.set_read_timeout(Some(remaining))?;
            let res = self.recv_valid();
            match res {
                Ok(Some(p)) => {
                    latest = Some(p);
                    break;
                }
                Ok(None) => continue,
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => continue,
                Err(e) => return Err(e.into()),
            }
        }

        // Drain whatever else is already queued, keeping the newest.
        self.socket.set_nonblocking(true)?;
        loop {
            match self.recv_valid() {
                Ok(Some(p)) => latest = Some(p),
                Ok(None) => {}
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {}
                Err(e) => return Err(e.into()),
            }
        }

        Ok(latest.map(|pose| TimedPose {
            pose,
            timestamp: Instant::now(),
            confidence: 1.0,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_decode_roundtrip() {
        let p = Pose::new(10.5, -20.25, 3.0, 1.5, -2.0, 45.0);
        let bytes = encode(&p);
        assert_eq!(bytes.len(), PACKET_LEN);
        assert_eq!(decode(&bytes), Some(p));
    }

    #[test]
    fn wire_order_is_xyz_then_ypr() {
        let bytes = encode(&Pose::new(1.0, 2.0, 3.0, 4.0, 5.0, 6.0));
        let vals: Vec<f64> = bytes
            .chunks_exact(8)
            .map(|c| f64::from_le_bytes(c.try_into().unwrap()))
            .collect();
        assert_eq!(vals, vec![4.0, 5.0, 6.0, 1.0, 2.0, 3.0]);
    }

    #[test]
    fn decode_rejects_bad_length_and_nan() {
        assert_eq!(decode(&[0u8; 47]), None);
        assert_eq!(decode(&[0u8; 49]), None);
        let mut bytes = encode(&Pose::ZERO);
        bytes[0..8].copy_from_slice(&f64::NAN.to_le_bytes());
        assert_eq!(decode(&bytes), None);
    }

    fn loopback_input() -> UdpInput {
        UdpInput::bind(UdpInputConfig {
            bind: "127.0.0.1:0".to_string(),
        })
        .unwrap()
    }

    #[test]
    fn loopback_output_to_input() {
        let mut input = loopback_input();
        input.start().unwrap();
        let addr = input.local_addr().unwrap();
        let mut output = UdpOutput::new(UdpOutputConfig {
            address: addr.to_string(),
        })
        .unwrap();

        let sent = Pose::new(-7.0, 12.0, 0.5, 3.0, 4.0, -5.0);
        output.write(&sent).unwrap();

        let got = input
            .poll(Duration::from_secs(2))
            .unwrap()
            .expect("pose expected");
        assert_eq!(got.pose, sent);
    }

    #[test]
    fn drains_to_latest_packet() {
        let mut input = loopback_input();
        input.start().unwrap();
        let addr = input.local_addr().unwrap();
        let mut output = UdpOutput::new(UdpOutputConfig {
            address: addr.to_string(),
        })
        .unwrap();
        for i in 0..5 {
            output
                .write(&Pose::new(i as f64, 0.0, 0.0, 0.0, 0.0, 0.0))
                .unwrap();
        }
        let got = input.poll(Duration::from_secs(2)).unwrap().unwrap();
        assert_eq!(got.pose.yaw(), 4.0);
    }

    #[test]
    fn malformed_packet_is_ignored() {
        let mut input = loopback_input();
        input.start().unwrap();
        let addr = input.local_addr().unwrap();
        let raw = UdpSocket::bind("127.0.0.1:0").unwrap();
        raw.send_to(&[1, 2, 3], addr).unwrap();
        raw.send_to(&encode(&Pose::new(9.0, 0.0, 0.0, 0.0, 0.0, 0.0)), addr)
            .unwrap();

        let got = input.poll(Duration::from_secs(2)).unwrap().unwrap();
        assert_eq!(got.pose.yaw(), 9.0);

        raw.send_to(&[0u8; 10], addr).unwrap();
        assert!(input.poll(Duration::from_millis(50)).unwrap().is_none());
    }

    #[test]
    fn timeout_returns_none() {
        let mut input = loopback_input();
        input.start().unwrap();
        let start = Instant::now();
        assert!(input.poll(Duration::from_millis(30)).unwrap().is_none());
        assert!(start.elapsed() >= Duration::from_millis(25));
    }
}
