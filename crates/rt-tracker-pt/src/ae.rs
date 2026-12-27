//! Software auto-exposure for IR LEDs: bright but unclipped dots on a dark
//! background, rather than a well exposed picture.

use rt_core::{Frame, PixelFormat};

/// Frames between changes; new exposure takes a couple of frames to arrive.
const INTERVAL: u32 = 4;
/// Accepted LED peak luma around the target.
const BELOW: u8 = 20;
const ABOVE: u8 = 25;
/// Luma from which a pixel counts as saturated.
const SATURATED: u8 = 250;
/// Saturated fraction of the frame that LEDs alone never reach.
pub(crate) const MAX_SATURATED: f32 = 0.02;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AeState {
    /// Disabled, unsupported, or the exposure was set by the user.
    #[default]
    Off,
    /// Looking for the LEDs.
    Searching,
    Adjusting,
    Locked,
    /// Wants to go further than the camera or frame rate allows.
    AtLimit,
}

impl AeState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Searching => "searching",
            Self::Adjusting => "adjusting",
            Self::Locked => "locked",
            Self::AtLimit => "at limit",
        }
    }
}

/// What the controller sees of one frame.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Measurement {
    pub background: f32,
    pub saturated: f32,
    /// Peak luma of the LED blobs (of all blobs while not tracking).
    pub peak: u8,
    pub blobs: usize,
    pub rejected_large: usize,
    /// The LEDs are identified with good confidence.
    pub confident: bool,
}

/// Mean luma and saturated fraction, from every 4th pixel of every 4th row.
pub(crate) fn frame_levels(frame: &Frame) -> (f32, f32) {
    let bpp = match frame.format {
        PixelFormat::Gray8 => 1,
        PixelFormat::Yuyv => 2,
    };
    let (mut sum, mut sat, mut n) = (0u64, 0u64, 0u64);
    for row in frame
        .data
        .chunks(frame.stride.max(1) as usize)
        .take(frame.height as usize)
        .step_by(4)
    {
        for &l in row.iter().take(frame.width as usize * bpp).step_by(4 * bpp) {
            sum += u64::from(l);
            sat += u64::from(l >= SATURATED);
            n += 1;
        }
    }
    let n = n.max(1) as f32;
    (sum as f32 / n, sat as f32 / n)
}

#[derive(Debug, Default)]
pub(crate) struct AutoExposure {
    wait: u32,
    state: AeState,
}

impl AutoExposure {
    /// Returns the exposure to set, if any, and the controller's state.
    pub(crate) fn update(
        &mut self,
        m: &Measurement,
        exposure: i32,
        (lo, hi): (i32, i32),
        target: u8,
        max_background: u8,
    ) -> (Option<i32>, AeState) {
        let clamped = exposure.clamp(lo, hi.max(lo));
        if clamped != exposure {
            self.wait = INTERVAL;
            self.state = AeState::Adjusting;
            return (Some(clamped), self.state);
        }
        if self.wait > 0 {
            self.wait -= 1;
            return (None, self.state);
        }
        let factor = factor(m, target, f32::from(max_background));
        let searching = m.blobs < 3;
        if factor == 1.0 {
            self.state = if searching {
                AeState::Searching
            } else {
                AeState::Locked
            };
            return (None, self.state);
        }
        // Multiplicative steps, at least one unit.
        let mut next = (f64::from(exposure) * factor).round() as i32;
        if next == exposure {
            next += if factor > 1.0 { 1 } else { -1 };
        }
        let next = next.clamp(lo, hi.max(lo));
        if next == exposure {
            self.state = AeState::AtLimit;
            return (None, self.state);
        }
        self.wait = INTERVAL - 1;
        self.state = if searching {
            AeState::Searching
        } else {
            AeState::Adjusting
        };
        (Some(next), self.state)
    }
}

fn factor(m: &Measurement, target: u8, max_background: f32) -> f64 {
    let flooded = m.rejected_large > 0 || m.saturated > MAX_SATURATED;
    // A lamp or window must not drag the exposure down once the LEDs are found.
    if m.background > 1.6 * max_background || (flooded && !m.confident) {
        return 0.6;
    }
    if m.blobs < 3 {
        // Creep up, but keep the scene dark.
        return if m.background > max_background {
            0.8
        } else {
            1.15
        };
    }
    if m.peak > target.saturating_add(ABOVE) {
        0.85
    } else if m.peak < target.saturating_sub(BELOW) {
        let f = (f64::from(target) / f64::from(m.peak.max(1))).min(1.25);
        if f64::from(m.background) * f > f64::from(max_background) + 10.0 {
            1.0
        } else {
            f
        }
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A camera whose luma is proportional to exposure and saturates at 255,
    /// with the change arriving two frames late.
    fn run(start: i32, led: f64, background: f64, frames: usize) -> (i32, AeState, Vec<i32>) {
        let mut ae = AutoExposure::default();
        let (mut set, mut history) = (start, Vec::new());
        let mut pipe = [start; 2];
        let mut state = AeState::Off;
        for _ in 0..frames {
            let e = f64::from(pipe[0]);
            pipe = [pipe[1], set];
            let peak = (led * e).min(255.0) as u8;
            let blobs = if peak > 160 { 3 } else { 0 };
            let m = Measurement {
                background: (background * e).min(255.0) as f32,
                saturated: 0.0,
                peak,
                blobs,
                rejected_large: 0,
                confident: blobs == 3,
            };
            let (change, s) = ae.update(&m, set, (10, 333), 220, 25);
            state = s;
            if let Some(v) = change {
                set = v;
                history.push(v);
            }
        }
        (set, state, history)
    }

    #[test]
    fn converges_from_overexposed_and_from_dark() {
        for start in [625, 333, 10] {
            let (e, state, history) = run(start, 1.4, 0.15, 150);
            let peak = 1.4 * f64::from(e);
            assert!((200.0..=245.0).contains(&peak), "{start}: {history:?}");
            assert_eq!(state, AeState::Locked);
        }
        let (e, ..) = run(625, 1.4, 0.15, 30);
        assert!((1.4 * f64::from(e)) <= 245.0);
    }

    #[test]
    fn creeps_up_without_blobs_but_keeps_the_scene_dark() {
        let (e, state, _) = run(100, 0.0, 0.2, 200);
        assert!(0.2 * f64::from(e) <= 40.0, "{e}");
        assert_ne!(state, AeState::Off);
        let (e, state, _) = run(100, 0.0, 0.0, 200);
        assert_eq!((e, state), (333, AeState::AtLimit));
    }

    #[test]
    fn changes_are_rate_limited() {
        let (.., history) = run(333, 3.0, 0.3, 8);
        assert!(history.len() <= 2, "{history:?}");
    }
}
