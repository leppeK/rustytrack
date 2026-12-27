//! Converting kernel `CLOCK_MONOTONIC` timestamps to [`Instant`].

use std::sync::OnceLock;
use std::time::{Duration, Instant};

fn monotonic_now() -> Duration {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid, writable timespec; CLOCK_MONOTONIC always exists.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
}

/// Turn a buffer timestamp into an `Instant` and its age. Without a monotonic
/// kernel timestamp this is `(now, None)`.
///
/// `Instant` is `CLOCK_MONOTONIC` on Linux but opaque, so the correspondence
/// between the two is measured once, on first use.
pub fn kernel_timestamp(sec: i64, usec: i64, monotonic: bool) -> (Instant, Option<Duration>) {
    static BASE: OnceLock<(Instant, Duration)> = OnceLock::new();
    let &(base_instant, base_mono) = BASE.get_or_init(|| (Instant::now(), monotonic_now()));
    let now = Instant::now();
    if !monotonic || (sec <= 0 && usec <= 0) {
        return (now, None);
    }
    let stamp = Duration::from_secs(sec.max(0) as u64) + Duration::from_micros(usec.max(0) as u64);
    let instant = match stamp.checked_sub(base_mono) {
        Some(after) => base_instant.checked_add(after),
        None => base_instant.checked_sub(base_mono - stamp),
    };
    match instant {
        Some(t) => (t.min(now), Some(monotonic_now().saturating_sub(stamp))),
        None => (now, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_past_monotonic_timestamps() {
        let then = monotonic_now() - Duration::from_millis(50);
        let (instant, delay) =
            kernel_timestamp(then.as_secs() as i64, then.subsec_micros().into(), true);
        for d in [delay.unwrap(), instant.elapsed()] {
            assert!(d >= Duration::from_millis(49) && d < Duration::from_secs(1));
        }
    }

    #[test]
    fn non_monotonic_timestamps_are_ignored() {
        assert_eq!(kernel_timestamp(1, 0, false).1, None);
        assert_eq!(kernel_timestamp(0, 0, true).1, None);
    }
}
