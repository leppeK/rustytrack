//! Polls the pose file and derives the state games see.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use rt_core::Pose;
use rt_shm::{FLAG_PAUSED, FLAG_TRACKING, Reader, Sample};

/// A writer that has not updated for this long is considered gone.
const STALE_AFTER: Duration = Duration::from_secs(1);
const RETRY_EVERY: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct State {
    /// Last pose seen; kept while tracking is lost so the view does not jump.
    pub pose: Pose,
    /// Incremented each time the writer publishes a new sample.
    pub frame: u32,
    pub tracking: bool,
}

pub struct Source {
    locate: fn() -> Option<PathBuf>,
    reader: Option<Reader>,
    next_open: Option<Instant>,
    last_seq: Option<u32>,
    state: State,
}

impl Source {
    pub const fn new(locate: fn() -> Option<PathBuf>) -> Self {
        Self {
            locate,
            reader: None,
            next_open: None,
            last_seq: None,
            state: State {
                pose: Pose::ZERO,
                frame: 0,
                tracking: false,
            },
        }
    }

    /// Whether the pose file is currently mapped.
    pub fn is_open(&self) -> bool {
        self.reader.is_some()
    }

    pub fn poll(&mut self) -> State {
        if self.reader.is_none() {
            self.open();
        }
        match self.reader.as_ref().and_then(Reader::read) {
            Some(sample) => self.apply(sample),
            None => self.state.tracking = false,
        }
        self.state
    }

    fn open(&mut self) {
        let now = Instant::now();
        if self.next_open.is_some_and(|t| now < t) {
            return;
        }
        self.next_open = Some(now + RETRY_EVERY);
        self.reader = (self.locate)().and_then(|p| Reader::open(&p).ok());
    }

    fn apply(&mut self, sample: Sample) {
        let live = sample.flags & (FLAG_TRACKING | FLAG_PAUSED) != 0;
        self.state.tracking = live && sample.age() < STALE_AFTER;
        if self.last_seq != Some(sample.seq) && sample.pose.0.iter().all(|v| v.is_finite()) {
            self.last_seq = Some(sample.seq);
            self.state.frame = self.state.frame.wrapping_add(1);
            self.state.pose = sample.pose;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rt_shm::Writer;
    use std::sync::OnceLock;

    static PATH: OnceLock<PathBuf> = OnceLock::new();

    #[test]
    fn follows_writer() {
        let dir = tempfile::tempdir().unwrap();
        let path = PATH.get_or_init(|| dir.path().join("pose.shm")).clone();
        let mut source = Source::new(|| PATH.get().cloned());
        assert_eq!(source.poll(), State::default());

        let mut writer = Writer::create(&path).unwrap();
        source.next_open = None;
        let pose = Pose::new(1.0, 2.0, 3.0, 4.0, 5.0, 6.0);
        writer.write(&pose, FLAG_TRACKING);
        let a = source.poll();
        assert!(a.tracking && a.pose == pose);
        assert_eq!(source.poll().frame, a.frame);
        writer.write(&pose, FLAG_TRACKING);
        assert_eq!(source.poll().frame, a.frame + 1);

        writer.set_idle();
        let idle = source.poll();
        assert!(!idle.tracking && idle.pose == pose);
    }
}
