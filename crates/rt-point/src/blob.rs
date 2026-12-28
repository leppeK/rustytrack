//! Threshold + 8-connected blob detection with union-find.
//!
//! All buffers are sized from the maximum frame dimensions at construction,
//! so [`BlobDetector::detect`] performs no heap allocation.

use rt_core::{Frame, PixelFormat, Point2};
use serde::{Deserialize, Serialize};

/// Blob detector settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BlobConfig {
    /// Pixels with luma `> threshold` are foreground. Weight is `luma - threshold`.
    pub threshold: u8,
    /// Minimum blob area in pixels (inclusive).
    pub min_area: u32,
    /// Maximum blob area as a fraction of the frame area.
    pub max_area_frac: f64,
    /// Maximum number of blobs returned; the largest are kept.
    pub max_blobs: usize,
}

impl Default for BlobConfig {
    fn default() -> Self {
        Self {
            threshold: 160,
            min_area: 3,
            max_area_frac: 0.02,
            max_blobs: 16,
        }
    }
}

/// A horizontal run of foreground pixels `[x0, x1)` in one row.
#[derive(Debug, Clone, Copy)]
struct Run {
    x0: u32,
    x1: u32,
    /// Union-find parent (index into the run list).
    parent: u32,
    sum_w: u64,
    sum_wx: u64,
    sum_wy: u64,
    peak: u8,
}

#[derive(Debug, Clone, Copy, Default)]
struct Acc {
    area: u64,
    sum_w: u64,
    sum_wx: u64,
    sum_wy: u64,
    peak: u8,
}

/// Detects bright blobs in camera frames.
pub struct BlobDetector {
    max_width: u32,
    max_height: u32,
    config: BlobConfig,
    row: Vec<u8>,
    runs: Vec<Run>,
    acc: Vec<Acc>,
    found: Vec<(Point2, u8)>,
    points: Vec<Point2>,
    peaks: Vec<u8>,
    rejected_large: usize,
}

impl BlobDetector {
    /// Pre-allocates all buffers for frames up to `max_width` x `max_height`.
    pub fn new(max_width: u32, max_height: u32, config: BlobConfig) -> Self {
        // A row holds at most ceil(w / 2) runs (alternating pixels).
        let max_runs = max_height as usize * (max_width as usize).div_ceil(2);
        Self {
            max_width,
            max_height,
            config,
            row: Vec::with_capacity(max_width as usize),
            runs: Vec::with_capacity(max_runs),
            acc: vec![Acc::default(); max_runs],
            found: Vec::with_capacity(max_runs),
            points: Vec::with_capacity(max_runs),
            peaks: Vec::with_capacity(max_runs),
            rejected_large: 0,
        }
    }

    /// Replaces the settings; the buffers only depend on the frame size.
    pub fn set_config(&mut self, config: BlobConfig) {
        self.config = config;
    }

    /// Peak luma of each blob returned by the last [`BlobDetector::detect`].
    pub fn peaks(&self) -> &[u8] {
        &self.peaks
    }

    /// Blobs of the last frame discarded for exceeding the maximum area.
    pub fn rejected_large(&self) -> usize {
        self.rejected_large
    }

    /// Detects blobs in `frame`.
    ///
    /// Returns blob centroids sorted by descending area (`Point2::weight`).
    /// Centroids are weighted by `luma - threshold`. Returns an empty slice if
    /// the frame exceeds the maximum dimensions or its buffer is malformed.
    pub fn detect(&mut self, frame: &Frame) -> &[Point2] {
        self.points.clear();
        self.peaks.clear();
        self.found.clear();
        self.rejected_large = 0;
        let (w, h) = (frame.width as usize, frame.height as usize);
        if w == 0 || h == 0 || frame.width > self.max_width || frame.height > self.max_height {
            return &self.points;
        }
        let bpp = match frame.format {
            PixelFormat::Gray8 => 1,
            PixelFormat::Yuyv => 2,
        };
        let row_bytes = w * bpp;
        let stride = frame.stride as usize;
        if stride < row_bytes || frame.data.len() < stride * (h - 1) + row_bytes {
            return &self.points;
        }

        let thr = self.config.threshold;
        self.runs.clear();
        let mut prev = 0..0;
        for y in 0..h {
            let src = &frame.data[y * stride..y * stride + row_bytes];
            let line: &[u8] = match frame.format {
                PixelFormat::Gray8 => src,
                PixelFormat::Yuyv => {
                    self.row.clear();
                    self.row.extend(src.iter().step_by(2));
                    &self.row
                }
            };

            let cur_start = self.runs.len();
            let mut x = 0;
            while x < w {
                if line[x] <= thr {
                    x += 1;
                    continue;
                }
                let x0 = x;
                let (mut sw, mut swx) = (0u64, 0u64);
                let mut peak = 0;
                while x < w && line[x] > thr {
                    let wgt = u64::from(line[x] - thr);
                    sw += wgt;
                    swx += wgt * x as u64;
                    peak = peak.max(line[x]);
                    x += 1;
                }
                let idx = self.runs.len() as u32;
                self.runs.push(Run {
                    x0: x0 as u32,
                    x1: x as u32,
                    parent: idx,
                    sum_w: sw,
                    sum_wx: swx,
                    sum_wy: sw * y as u64,
                    peak,
                });
            }

            // 8-connectivity: runs [a0,a1) and [b0,b1) touch iff a0 <= b1 && b0 <= a1.
            let mut p = prev.start;
            for c in cur_start..self.runs.len() {
                let (c0, c1) = (self.runs[c].x0, self.runs[c].x1);
                while p < prev.end && self.runs[p].x1 < c0 {
                    p += 1;
                }
                let mut q = p;
                while q < prev.end && self.runs[q].x0 <= c1 {
                    union(&mut self.runs, c, q);
                    q += 1;
                }
            }
            prev = cur_start..self.runs.len();
        }

        let n = self.runs.len();
        self.acc[..n].fill(Acc::default());
        for i in 0..n {
            let r = find(&mut self.runs, i);
            let run = self.runs[i];
            let a = &mut self.acc[r];
            a.area += u64::from(run.x1 - run.x0);
            a.sum_w += run.sum_w;
            a.sum_wx += run.sum_wx;
            a.sum_wy += run.sum_wy;
            a.peak = a.peak.max(run.peak);
        }

        let (lo, hi) = (
            u64::from(self.config.min_area),
            (self.config.max_area_frac * (w * h) as f64) as u64,
        );
        for r in 0..n {
            if self.runs[r].parent as usize != r {
                continue;
            }
            let a = self.acc[r];
            if a.area > hi {
                self.rejected_large += 1;
                continue;
            }
            if a.area < lo || a.sum_w == 0 {
                continue;
            }
            let point = Point2 {
                x: a.sum_wx as f64 / a.sum_w as f64,
                y: a.sum_wy as f64 / a.sum_w as f64,
                weight: a.area as f64,
            };
            self.found.push((point, a.peak));
        }

        self.found.sort_unstable_by(|(a, _), (b, _)| {
            b.weight
                .total_cmp(&a.weight)
                .then(a.y.total_cmp(&b.y))
                .then(a.x.total_cmp(&b.x))
        });
        self.found.truncate(self.config.max_blobs);
        self.points.extend(self.found.iter().map(|f| f.0));
        self.peaks.extend(self.found.iter().map(|f| f.1));
        &self.points
    }
}

fn find(runs: &mut [Run], mut i: usize) -> usize {
    while runs[i].parent as usize != i {
        let gp = runs[runs[i].parent as usize].parent;
        runs[i].parent = gp;
        i = gp as usize;
    }
    i
}

/// Merges sets; the smaller index becomes the root (deterministic).
fn union(runs: &mut [Run], a: usize, b: usize) {
    let (ra, rb) = (find(runs, a), find(runs, b));
    match ra.cmp(&rb) {
        std::cmp::Ordering::Less => runs[rb].parent = ra as u32,
        std::cmp::Ordering::Greater => runs[ra].parent = rb as u32,
        std::cmp::Ordering::Equal => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    const W: u32 = 64;
    const H: u32 = 48;

    fn gray_frame(w: u32, h: u32, data: &[u8]) -> Frame<'_> {
        Frame {
            width: w,
            height: h,
            stride: w,
            format: PixelFormat::Gray8,
            data,
            timestamp: Instant::now(),
            sequence: 0,
        }
    }

    fn set(buf: &mut [u8], w: u32, x: u32, y: u32, v: u8) {
        buf[(y * w + x) as usize] = v;
    }

    fn rect(buf: &mut [u8], w: u32, x0: u32, y0: u32, x1: u32, y1: u32, v: u8) {
        for y in y0..=y1 {
            for x in x0..=x1 {
                set(buf, w, x, y, v);
            }
        }
    }

    /// Anti-aliased disc (8x8 supersampling), pixel centres at integer coords.
    fn draw_disc(buf: &mut [u8], w: u32, h: u32, cx: f64, cy: f64, r: f64, v: u8) {
        for y in 0..h {
            for x in 0..w {
                let mut hits = 0u32;
                for sy in 0..8 {
                    for sx in 0..8 {
                        let px = x as f64 - 0.5 + (sx as f64 + 0.5) / 8.0;
                        let py = y as f64 - 0.5 + (sy as f64 + 0.5) / 8.0;
                        if (px - cx).powi(2) + (py - cy).powi(2) <= r * r {
                            hits += 1;
                        }
                    }
                }
                let val = (f64::from(v) * f64::from(hits) / 64.0) as u8;
                let p = &mut buf[(y * w + x) as usize];
                *p = (*p).max(val);
            }
        }
    }

    fn detect_gray(det: &mut BlobDetector, w: u32, h: u32, buf: &[u8]) -> Vec<Point2> {
        det.detect(&gray_frame(w, h, buf)).to_vec()
    }

    #[test]
    fn default_config() {
        let c = BlobConfig::default();
        assert_eq!(
            (c.threshold, c.min_area, c.max_area_frac, c.max_blobs),
            (160, 3, 0.02, 16)
        );
    }

    #[test]
    fn disc_centroid_subpixel() {
        let mut buf = vec![0u8; (W * H) as usize];
        draw_disc(&mut buf, W, H, 20.3, 15.7, 3.0, 255);
        let mut det = BlobDetector::new(W, H, BlobConfig::default());
        let pts = detect_gray(&mut det, W, H, &buf);
        assert_eq!(pts.len(), 1);
        assert!((pts[0].x - 20.3).abs() < 0.1, "x = {}", pts[0].x);
        assert!((pts[0].y - 15.7).abs() < 0.1, "y = {}", pts[0].y);
        assert!(
            (20.0..=36.0).contains(&pts[0].weight),
            "area {}",
            pts[0].weight
        );
    }

    #[test]
    fn diagonal_touching_blobs_merge() {
        let mut buf = vec![0u8; (W * H) as usize];
        rect(&mut buf, W, 1, 1, 2, 2, 255);
        rect(&mut buf, W, 3, 3, 4, 4, 255);
        let mut det = BlobDetector::new(W, H, BlobConfig::default());
        let pts = detect_gray(&mut det, W, H, &buf);
        assert_eq!(pts.len(), 1);
        assert_eq!(pts[0].weight, 8.0);
        assert!((pts[0].x - 2.5).abs() < 1e-9 && (pts[0].y - 2.5).abs() < 1e-9);
    }

    #[test]
    fn one_pixel_gap_does_not_merge() {
        let mut buf = vec![0u8; (W * H) as usize];
        rect(&mut buf, W, 1, 1, 2, 2, 255);
        rect(&mut buf, W, 4, 4, 5, 5, 255);
        let mut det = BlobDetector::new(W, H, BlobConfig::default());
        assert_eq!(detect_gray(&mut det, W, H, &buf).len(), 2);
    }

    #[test]
    fn area_filter() {
        let mut buf = vec![0u8; (W * H) as usize];
        set(&mut buf, W, 2, 2, 255); // area 1
        rect(&mut buf, W, 10, 10, 11, 11, 255); // area 4
        rect(&mut buf, W, 20, 20, 22, 22, 255); // area 9
        rect(&mut buf, W, 30, 30, 33, 33, 255); // area 16
        let cfg = BlobConfig {
            min_area: 4,
            max_area_frac: 10.5 / f64::from(W * H),
            ..BlobConfig::default()
        };
        let mut det = BlobDetector::new(W, H, cfg);
        let areas: Vec<f64> = detect_gray(&mut det, W, H, &buf)
            .iter()
            .map(|p| p.weight)
            .collect();
        assert_eq!(areas, vec![9.0, 4.0]);
        assert_eq!(det.rejected_large(), 1);
        assert_eq!(det.peaks(), [255, 255]);
    }

    #[test]
    fn max_blobs_keeps_largest_sorted() {
        let mut buf = vec![0u8; (W * H) as usize];
        rect(&mut buf, W, 2, 2, 4, 4, 255); // 9
        rect(&mut buf, W, 10, 10, 11, 11, 255); // 4
        rect(&mut buf, W, 20, 20, 20, 22, 255); // 3
        let cfg = BlobConfig {
            max_blobs: 2,
            ..BlobConfig::default()
        };
        let mut det = BlobDetector::new(W, H, cfg);
        let pts = detect_gray(&mut det, W, H, &buf);
        let areas: Vec<f64> = pts.iter().map(|p| p.weight).collect();
        assert_eq!(areas, vec![9.0, 4.0]);
        assert!((pts[0].x - 3.0).abs() < 1e-9);
    }

    #[test]
    fn yuyv_matches_gray8() {
        let mut gray = vec![0u8; (W * H) as usize];
        draw_disc(&mut gray, W, H, 12.4, 9.6, 3.0, 230);
        rect(&mut gray, W, 40, 30, 43, 32, 200);
        let mut yuyv = vec![128u8; (W * H * 2) as usize];
        for y in 0..H {
            for x in 0..W {
                yuyv[((y * W + x) * 2) as usize] = gray[(y * W + x) as usize];
            }
        }
        let mut det = BlobDetector::new(W, H, BlobConfig::default());
        let a = detect_gray(&mut det, W, H, &gray);
        let yf = Frame {
            width: W,
            height: H,
            stride: W * 2,
            format: PixelFormat::Yuyv,
            data: &yuyv,
            timestamp: Instant::now(),
            sequence: 0,
        };
        let b = det.detect(&yf).to_vec();
        assert_eq!(a.len(), 2);
        assert_eq!(a, b);
    }

    #[test]
    fn frame_larger_than_max_is_empty() {
        let buf = vec![255u8; 32 * 32];
        let mut det = BlobDetector::new(16, 16, BlobConfig::default());
        assert!(det.detect(&gray_frame(32, 32, &buf)).is_empty());
    }

    #[test]
    fn malformed_buffer_is_empty() {
        let buf = vec![255u8; 10];
        let mut det = BlobDetector::new(W, H, BlobConfig::default());
        assert!(det.detect(&gray_frame(W, H, &buf)).is_empty());
    }
}
