//! Low-rate camera preview for UIs.
//!
//! The tracker publishes only while a consumer keeps asking
//! ([`PreviewHandle::copy_into`]), at most every [`MIN_INTERVAL`], and never
//! blocks on the consumer. Buffers are reused.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rt_core::{Frame, Point2};

use crate::Stats;

/// Upper bound on the preview width in pixels.
pub const MAX_WIDTH: u32 = 320;
pub const MIN_INTERVAL: Duration = Duration::from_millis(66);
/// Publishing stops this long after the last request.
const IDLE_AFTER: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Default)]
pub struct PreviewFrame {
    pub width: u32,
    pub height: u32,
    /// `width * height` luminance bytes. Each is the brightest pixel of the
    /// source block it covers, so small LEDs stay visible and thresholding the
    /// preview matches thresholding the camera image.
    pub gray: Vec<u8>,
    /// Detected blobs, in preview pixels.
    pub blobs: Vec<Point2>,
    /// Blobs assigned to model points 0..3, in preview pixels.
    pub model: Option<[Point2; 3]>,
    /// Names of the model points.
    pub labels: [&'static str; 3],
    pub stats: Stats,
    /// Increases with every published frame; 0 means nothing published yet.
    pub counter: u64,
}

#[derive(Default)]
struct State {
    frame: PreviewFrame,
    requested: Option<Instant>,
}

/// Shared between the tracker and one or more consumers.
#[derive(Clone, Default)]
pub struct PreviewHandle(Arc<Mutex<State>>);

impl PreviewHandle {
    /// Asks for preview frames, and copies the latest one into `out` if it is
    /// newer than what `out` holds. Returns whether `out` changed.
    pub fn copy_into(&self, out: &mut PreviewFrame) -> bool {
        let Ok(mut state) = self.0.lock() else {
            return false;
        };
        state.requested = Some(Instant::now());
        let f = &state.frame;
        if f.counter == 0 || f.counter == out.counter {
            return false;
        }
        out.gray.clone_from(&f.gray);
        out.blobs.clone_from(&f.blobs);
        (out.width, out.height) = (f.width, f.height);
        (out.model, out.labels) = (f.model, f.labels);
        (out.stats, out.counter) = (f.stats, f.counter);
        true
    }
}

/// The tracker's side.
#[derive(Default)]
pub(crate) struct Publisher {
    pub(crate) handle: PreviewHandle,
    last: Option<Instant>,
}

impl Publisher {
    pub(crate) fn publish(
        &mut self,
        frame: &Frame,
        blobs: &[Point2],
        model: Option<[Point2; 3]>,
        labels: [&'static str; 3],
        stats: Stats,
        now: Instant,
    ) {
        if self
            .last
            .is_some_and(|t| now.saturating_duration_since(t) < MIN_INTERVAL)
        {
            return;
        }
        let Ok(mut state) = self.handle.0.try_lock() else {
            return;
        };
        if state
            .requested
            .is_none_or(|t| now.saturating_duration_since(t) > IDLE_AFTER)
        {
            return;
        }
        let out = &mut state.frame;
        let factor = frame.width.div_ceil(MAX_WIDTH).max(1);
        if !downscale(frame, factor, &mut out.gray) {
            return;
        }
        (out.width, out.height) = (frame.width / factor, frame.height / factor);
        let scale = |p: &Point2| Point2 {
            x: (p.x + 0.5) / f64::from(factor) - 0.5,
            y: (p.y + 0.5) / f64::from(factor) - 0.5,
            weight: p.weight,
        };
        out.blobs.clear();
        out.blobs.extend(blobs.iter().map(scale));
        out.model = model.map(|m| m.map(|p| scale(&p)));
        out.labels = labels;
        out.stats = stats;
        out.counter += 1;
        self.last = Some(now);
    }
}

/// Max-pools the luminance by `factor`. False if the frame is malformed.
fn downscale(frame: &Frame, factor: u32, out: &mut Vec<u8>) -> bool {
    let bpp = match frame.format {
        rt_core::PixelFormat::Gray8 => 1,
        rt_core::PixelFormat::Yuyv => 2,
    };
    let (w, h) = (frame.width as usize, frame.height as usize);
    let stride = frame.stride as usize;
    if w == 0 || h == 0 || stride < w * bpp || frame.data.len() < stride * (h - 1) + w * bpp {
        return false;
    }
    let f = factor as usize;
    let (ow, oh) = (w / f, h / f);
    out.clear();
    out.resize(ow * oh, 0);
    for y in 0..oh * f {
        let row = &frame.data[y * stride..];
        let dst = &mut out[(y / f) * ow..][..ow];
        for (x, d) in dst.iter_mut().enumerate() {
            for k in 0..f {
                *d = (*d).max(row[(x * f + k) * bpp]);
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use rt_core::PixelFormat;

    fn frame(width: u32, height: u32, data: &[u8]) -> Frame<'_> {
        Frame {
            width,
            height,
            stride: width,
            format: PixelFormat::Gray8,
            data,
            timestamp: Instant::now(),
            sequence: 0,
        }
    }

    #[test]
    fn publishes_only_on_request_and_rate_limited() {
        let mut data = vec![0u8; 640 * 480];
        data[640 * 101 + 201] = 250;
        let f = frame(640, 480, &data);
        let mut p = Publisher::default();
        let mut out = PreviewFrame::default();
        let blob = [Point2::new(201.0, 101.0)];
        let go = |p: &mut Publisher, now| {
            p.publish(&f, &blob, None, ["a", "b", "c"], Stats::default(), now);
        };
        let t0 = Instant::now();

        go(&mut p, t0);
        assert!(!p.handle.copy_into(&mut out), "nobody had asked");
        let t1 = Instant::now();
        go(&mut p, t1);
        assert!(p.handle.copy_into(&mut out));
        assert_eq!((out.width, out.height, out.gray.len()), (320, 240, 76800));
        assert_eq!(out.gray[320 * 50 + 100], 250);
        assert_eq!((out.blobs[0].x, out.blobs[0].y), (100.25, 50.25));

        go(&mut p, t1 + MIN_INTERVAL / 2);
        assert!(!p.handle.copy_into(&mut out), "too soon");
        go(&mut p, Instant::now() + MIN_INTERVAL);
        assert!(p.handle.copy_into(&mut out));
        go(&mut p, Instant::now() + IDLE_AFTER * 2);
        assert!(!p.handle.copy_into(&mut out), "consumer went away");
    }

    #[test]
    fn downscale_handles_yuyv_and_short_buffers() {
        let data = [1u8, 99, 2, 99, 3, 99, 4, 99];
        let mut f = frame(2, 2, &data);
        f.format = PixelFormat::Yuyv;
        f.stride = 4;
        let mut out = Vec::new();
        assert!(downscale(&f, 2, &mut out));
        assert_eq!(out, [4]);
        f.data = &data[..5];
        assert!(!downscale(&f, 1, &mut out));
    }
}
