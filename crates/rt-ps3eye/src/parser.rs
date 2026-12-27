//! Reassembles frames from the camera's UVC-style bulk payloads.
//!
//! Each payload is at most [`PAYLOAD_SIZE`] bytes and starts with a 12-byte
//! header: length, flags, then a little-endian presentation timestamp (PTS).
//! A frame is all payloads sharing one PTS and frame-ID (FID) bit, ending with
//! the end-of-frame flag. There are no sequence numbers, so lost payloads are
//! detected by the frame coming out short.

pub(crate) const PAYLOAD_SIZE: usize = 2048;
pub(crate) const HEADER_SIZE: usize = 12;

const FID: u8 = 1 << 0;
const EOF: u8 = 1 << 1;
const PTS: u8 = 1 << 2;
const ERR: u8 = 1 << 6;

#[derive(Debug, Default)]
pub(crate) struct Parser {
    /// PTS and FID of the frame in progress or being skipped.
    key: Option<(u32, u8)>,
    collecting: bool,
    len: usize,
}

impl Parser {
    /// Feed one payload, writing its data into `frame`, whose length is the
    /// exact frame size. Returns `true` when `frame` has just been completed.
    /// The same buffer must be passed until then.
    pub(crate) fn push(&mut self, payload: &[u8], frame: &mut [u8]) -> bool {
        if payload.len() < HEADER_SIZE || usize::from(payload[0]) != HEADER_SIZE {
            self.collecting = false;
            return false;
        }
        let flags = payload[1];
        if flags & ERR != 0 || flags & PTS == 0 {
            self.collecting = false;
            return false;
        }
        let pts = u32::from_le_bytes([payload[2], payload[3], payload[4], payload[5]]);
        let key = Some((pts, flags & FID));
        if key != self.key {
            self.key = key;
            self.collecting = true;
            self.len = 0;
        }
        if !self.collecting {
            return false;
        }

        let data = &payload[HEADER_SIZE..];
        let Some(dst) = frame.get_mut(self.len..self.len + data.len()) else {
            self.collecting = false;
            return false;
        };
        dst.copy_from_slice(data);
        self.len += data.len();

        if flags & EOF == 0 {
            return false;
        }
        self.collecting = false;
        self.key = None;
        self.len == frame.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: usize = 5000;

    /// Payloads for one frame whose bytes all equal `fill`.
    fn packets(pts: u32, fid: u8, fill: u8) -> Vec<Vec<u8>> {
        let body = vec![fill; SIZE];
        let chunks: Vec<_> = body.chunks(PAYLOAD_SIZE - HEADER_SIZE).collect();
        chunks
            .iter()
            .enumerate()
            .map(|(i, chunk)| {
                let eof = if i + 1 == chunks.len() { EOF } else { 0 };
                let mut p = vec![HEADER_SIZE as u8, PTS | fid | eof];
                p.extend_from_slice(&pts.to_le_bytes());
                p.resize(HEADER_SIZE, 0);
                p.extend_from_slice(chunk);
                p
            })
            .collect()
    }

    fn feed(parser: &mut Parser, frame: &mut [u8], pkts: &[Vec<u8>]) -> usize {
        pkts.iter().filter(|p| parser.push(p, frame)).count()
    }

    #[test]
    fn assembles_frames_with_toggling_fid() {
        let (mut p, mut f) = (Parser::default(), vec![0; SIZE]);
        for i in 0..4u8 {
            // Constant PTS: the FID toggle alone must separate frames.
            assert_eq!(feed(&mut p, &mut f, &packets(7, i & 1, i)), 1);
            assert!(f.iter().all(|&b| b == i));
        }
    }

    #[test]
    fn dropped_packet_discards_only_that_frame() {
        for drop in 0..3 {
            let (mut p, mut f) = (Parser::default(), vec![0; SIZE]);
            let mut pkts = packets(1, 0, 1);
            pkts.remove(drop);
            assert_eq!(feed(&mut p, &mut f, &pkts), 0, "dropped {drop}");
            assert_eq!(feed(&mut p, &mut f, &packets(2, 1, 2)), 1);
            assert!(f.iter().all(|&b| b == 2));
        }
    }

    #[test]
    fn oversized_frame_is_discarded() {
        let (mut p, mut f) = (Parser::default(), vec![0; SIZE]);
        let mut pkts = packets(1, 0, 1);
        pkts.insert(1, pkts[0].clone());
        assert_eq!(feed(&mut p, &mut f, &pkts), 0);
        assert_eq!(feed(&mut p, &mut f, &packets(2, 1, 2)), 1);
    }

    #[test]
    fn bad_payloads_discard_the_frame() {
        let corrupt: [fn(&mut Vec<u8>); 4] = [
            |p| p[0] = 11,
            |p| p[1] |= ERR,
            |p| p[1] &= !PTS,
            |p| p.truncate(5),
        ];
        for c in corrupt {
            let (mut p, mut f) = (Parser::default(), vec![0; SIZE]);
            let mut pkts = packets(1, 0, 1);
            c(&mut pkts[1]);
            assert_eq!(feed(&mut p, &mut f, &pkts), 0);
            assert_eq!(feed(&mut p, &mut f, &packets(2, 1, 2)), 1);
        }
    }
}
