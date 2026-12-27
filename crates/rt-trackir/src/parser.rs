//! Packet and stripe parser: USB transfers to blob centroids.
//!
//! Ported from linuxtrack `src/tir_img.c` and `src/image_process.c` (MIT, see
//! the crate docs). The camera thresholds on-device and sends horizontal runs
//! ("stripes") of bright pixels; this joins touching stripes into blobs.
//! All buffers are allocated up front.

use rt_core::Point2;

use crate::Model;

const MAX_STRIPES: usize = 4096;
/// Maximum number of blobs reported per frame; the largest are kept.
pub const MAX_POINTS: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stripe {
    pub vline: u32,
    pub hstart: u32,
    pub hstop: u32,
    /// Total intensity (pixel count on formats without intensity).
    pub sum: u64,
    /// Intensity-weighted sum of offsets from `hstart`.
    pub sum_x: u64,
    pub points: u32,
}

impl Stripe {
    fn binary(vline: u32, hstart: u32, hstop: u32) -> Option<Self> {
        let n = (hstop + 1).checked_sub(hstart)?;
        let n64 = u64::from(n);
        (n > 0).then(|| Self {
            vline,
            hstart,
            hstop,
            sum: n64,
            sum_x: n64 * (n64 - 1) / 2,
            points: n,
        })
    }

    /// 4-byte TrackIR 4 record (also TrackIR 5 packet type 0).
    pub fn tir4(p: [u8; 4]) -> Option<Self> {
        let rest = p[3];
        let bit = |mask: u8, value: u32| if rest & mask != 0 { value } else { 0 };
        Self::binary(
            u32::from(p[0]) | bit(0x20, 0x100),
            u32::from(p[1]) | bit(0x80, 0x100) | bit(0x10, 0x200),
            u32::from(p[2]) | bit(0x40, 0x100) | bit(0x08, 0x200),
        )
    }

    /// 8-byte TrackIR 5 grayscale record (packet type 5).
    pub fn tir5(p: [u8; 8]) -> Option<Self> {
        let b = p.map(u32::from);
        let hstart = (b[0] << 2) | (b[1] >> 6);
        let vline = ((b[1] & 0x3F) << 3) | (b[2] >> 5);
        let points = ((b[2] & 0x1F) << 5) | (b[3] >> 3);
        let sum_x = ((b[3] & 7) << 17) | (b[4] << 9) | (b[5] << 1) | (b[6] >> 7);
        let sum = ((b[6] & 0x7F) << 8) | b[7];
        (points > 0 && sum > 0).then(|| Self {
            vline,
            hstart,
            hstop: hstart + points - 1,
            sum: sum.into(),
            sum_x: sum_x.into(),
            points,
        })
    }
}

#[derive(Debug, Clone, Copy)]
struct Node {
    stripe: Stripe,
    parent: usize,
}

#[derive(Debug, Clone, Copy, Default)]
struct Acc {
    sum: f64,
    sum_x: f64,
    sum_y: f64,
    points: u64,
}

/// Sensor geometry and blob filter.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Geometry {
    pub width: u32,
    pub height: u32,
    /// Raw horizontal coordinates per output pixel (TrackIR 4: 2).
    pub x_ratio: u32,
    pub min_points: u32,
    pub max_points: u32,
    pub mirror_x: bool,
}

impl Geometry {
    pub fn new(model: Model) -> Self {
        let (width, height) = model.resolution();
        Self {
            width,
            height,
            x_ratio: if model == Model::Tir4 { 2 } else { 1 },
            min_points: 4,
            max_points: 2500,
            mirror_x: false,
        }
    }
}

struct Assembler {
    geometry: Geometry,
    nodes: Vec<Node>,
    acc: Vec<Acc>,
    /// Stripes of the previous line, `prev.0..prev.1`.
    prev: (usize, usize),
    /// First stripe of the current line.
    line_start: usize,
    line: Option<u32>,
    points: Vec<Point2>,
}

impl Assembler {
    fn new(geometry: Geometry) -> Self {
        Self {
            geometry,
            nodes: Vec::with_capacity(MAX_STRIPES),
            acc: vec![Acc::default(); MAX_STRIPES],
            prev: (0, 0),
            line_start: 0,
            line: None,
            points: Vec::with_capacity(MAX_STRIPES),
        }
    }

    fn add(&mut self, s: Stripe) {
        let g = &self.geometry;
        let max_x = g.width * g.x_ratio;
        if s.vline > g.height
            || s.hstart > max_x
            || s.hstop > max_x
            || self.nodes.len() == MAX_STRIPES
        {
            return;
        }
        let index = self.nodes.len();
        if self.line != Some(s.vline) {
            let adjacent = self.line.is_some_and(|l| l + 1 == s.vline);
            self.prev = if adjacent {
                (self.line_start, index)
            } else {
                (index, index)
            };
            self.line_start = index;
            self.line = Some(s.vline);
        }
        self.nodes.push(Node {
            stripe: s,
            parent: index,
        });
        for p in self.prev.0..self.prev.1 {
            let o = self.nodes[p].stripe;
            if s.hstart <= o.hstop + 1 && s.hstop + 1 >= o.hstart {
                let (a, b) = (self.find(p), self.find(index));
                self.nodes[a.max(b)].parent = a.min(b);
            }
        }
    }

    fn find(&mut self, mut i: usize) -> usize {
        while self.nodes[i].parent != i {
            self.nodes[i].parent = self.nodes[self.nodes[i].parent].parent;
            i = self.nodes[i].parent;
        }
        i
    }

    fn finish(&mut self) {
        let n = self.nodes.len();
        self.acc[..n].fill(Acc::default());
        for i in 0..n {
            let root = self.find(i);
            let s = self.nodes[i].stripe;
            let a = &mut self.acc[root];
            let sum = s.sum as f64;
            a.sum += sum;
            a.sum_x += sum * f64::from(s.hstart) + s.sum_x as f64;
            a.sum_y += sum * f64::from(s.vline);
            a.points += u64::from(s.points);
        }
        let g = self.geometry;
        self.points.clear();
        for i in 0..n {
            let a = self.acc[i];
            if self.nodes[i].parent != i
                || a.sum <= 0.0
                || a.points < g.min_points.into()
                || a.points > g.max_points.into()
            {
                continue;
            }
            let mut x = a.sum_x / a.sum / f64::from(g.x_ratio);
            if g.mirror_x {
                x = f64::from(g.width - 1) - x;
            }
            self.points.push(Point2 {
                x,
                y: a.sum_y / a.sum,
                weight: a.points as f64,
            });
        }
        self.points.sort_unstable_by(|a, b| {
            b.weight
                .total_cmp(&a.weight)
                .then(a.y.total_cmp(&b.y))
                .then(a.x.total_cmp(&b.x))
        });
        self.points.truncate(MAX_POINTS);
        self.nodes.clear();
        self.prev = (0, 0);
        self.line_start = 0;
        self.line = None;
    }
}

/// Stateful parser; a TrackIR 4 frame may span several transfers.
pub(crate) struct Parser {
    assembler: Assembler,
    /// Last line seen in the TrackIR 4 stream.
    tir4_line: u32,
}

impl Parser {
    pub fn new(geometry: Geometry) -> Self {
        Self {
            assembler: Assembler::new(geometry),
            tir4_line: 0,
        }
    }

    /// Blobs of the most recently completed frame.
    pub fn points(&self) -> &[Point2] {
        &self.assembler.points
    }

    /// Drops any partially received frame.
    pub fn reset(&mut self) {
        self.assembler.finish();
        self.assembler.points.clear();
        self.tir4_line = 0;
    }

    /// Consumes one bulk transfer. Returns `true` if a frame was completed.
    pub fn feed(&mut self, data: &[u8]) -> bool {
        let mut frame = false;
        let mut at = 0;
        while at + 2 <= data.len() {
            let rest = &data[at..];
            let mut len = usize::from(rest[0]);
            match rest[1] {
                // Status and device information replies.
                0x20 | 0x40 => {}
                // TrackIR 4 stripes.
                0x1c => {
                    if len >= 2 && len <= rest.len() {
                        frame |= self.tir4(&rest[2..len]);
                        // linuxtrack: 62-byte messages are padded to 64.
                        if len == 0x3E {
                            len += 2;
                        }
                    }
                }
                // TrackIR 5.
                0x10 => {
                    if rest.len() >= 4 && matches!(rest[2], 0 | 5) {
                        frame |= self.tir5(rest);
                        break;
                    }
                }
                _ => break,
            }
            if len < 2 {
                break;
            }
            at += len;
        }
        frame
    }

    fn tir4(&mut self, payload: &[u8]) -> bool {
        let mut frame = false;
        for r in payload.chunks_exact(4) {
            let r = [r[0], r[1], r[2], r[3]];
            if r == [0; 4] {
                self.assembler.finish();
                self.tir4_line = 0;
                frame = true;
                continue;
            }
            let line = u32::from(r[0]) | if r[3] & 0x20 != 0 { 0x100 } else { 0 };
            if line < self.tir4_line {
                self.assembler.finish();
                frame = true;
            }
            self.tir4_line = line;
            if let Some(s) = Stripe::tir4(r) {
                self.assembler.add(s);
            }
        }
        frame
    }

    /// A TrackIR 5 frame is one transfer: 4-byte header, stripes and a
    /// big-endian payload length.
    fn tir5(&mut self, packet: &[u8]) -> bool {
        let n = packet.len();
        if n < 8 || packet[0] ^ packet[1] ^ packet[2] ^ packet[3] != 0xAA {
            return false;
        }
        let size = u32::from_be_bytes([packet[n - 4], packet[n - 3], packet[n - 2], packet[n - 1]]);
        if size as usize != n - 8 {
            return false;
        }
        let payload = &packet[4..n - 4];
        if packet[2] == 5 {
            for chunk in payload.chunks_exact(8) {
                let mut r = [0; 8];
                r.copy_from_slice(chunk);
                if let Some(s) = Stripe::tir5(r) {
                    self.assembler.add(s);
                }
            }
        } else {
            for r in payload.chunks_exact(4) {
                let r = [r[0], r[1], r[2], r[3]];
                if let Some(s) = Stripe::tir4(r) {
                    self.assembler.add(s);
                }
            }
        }
        self.assembler.finish();
        true
    }
}

#[cfg(test)]
mod tests;
