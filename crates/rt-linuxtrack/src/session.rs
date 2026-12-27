//! Client state behind the C API. Nothing here may panic: it is called from
//! game code and release builds abort on panic.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use rt_shm::{FLAG_PAUSED, Reader};

use crate::convert::{LtrValues, to_linuxtrack};

/// `linuxtrack_state_type` from `linuxtrack.h`.
pub mod state {
    pub const OK: i32 = 0;
    pub const INITIALIZING: i32 = 1;
    pub const RUNNING: i32 = 2;
    pub const PAUSED: i32 = 3;
    pub const STOPPED: i32 = 4;
    pub const ERR_NOT_INITIALIZED: i32 = -1;
    pub const ERR_SYMBOL_LOOKUP: i32 = -2;
    pub const ERR_NO_CONFIG: i32 = -3;
    pub const ERR_NOT_FOUND: i32 = -4;
    pub const ERR_PROCESSING_FRAME: i32 = -5;
}

const STALE_AFTER: Duration = Duration::from_secs(1);
const REOPEN_EVERY: Duration = Duration::from_millis(500);

pub struct Session {
    initialized: bool,
    suspended: bool,
    path: Option<PathBuf>,
    reader: Option<Reader>,
    last_open: Option<Instant>,
    last_sample: Option<(u32, SystemTime)>,
    pub values: LtrValues,
    /// Bumped for every new pose; games compare it to detect fresh data.
    pub counter: u32,
    /// Counter value last reported by `wait`.
    pub notified: u32,
}

static SESSION: Mutex<Session> = Mutex::new(Session::new());

pub fn lock() -> MutexGuard<'static, Session> {
    SESSION.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Session {
    const fn new() -> Self {
        Self {
            initialized: false,
            suspended: false,
            path: None,
            reader: None,
            last_open: None,
            last_sample: None,
            values: LtrValues {
                heading: 0.0,
                pitch: 0.0,
                roll: 0.0,
                tx: 0.0,
                ty: 0.0,
                tz: 0.0,
            },
            counter: 0,
            notified: 0,
        }
    }

    pub fn initialized(&self) -> bool {
        self.initialized
    }

    pub fn init(&mut self) -> i32 {
        if !self.initialized {
            self.initialized = true;
            self.path = rt_shm::default_path().ok();
            self.reader = None;
            self.last_open = None;
        }
        self.suspended = false;
        self.poll()
    }

    pub fn shutdown(&mut self) -> i32 {
        if !self.initialized {
            return state::ERR_NOT_INITIALIZED;
        }
        *self = Session {
            counter: self.counter,
            notified: self.counter,
            ..Session::new()
        };
        state::OK
    }

    pub fn set_suspended(&mut self, suspended: bool) -> i32 {
        if !self.initialized {
            return state::ERR_NOT_INITIALIZED;
        }
        self.suspended = suspended;
        state::OK
    }

    /// The daemon may start (or recreate the file) after the game.
    fn reopen(&mut self) {
        if self.last_open.is_some_and(|t| t.elapsed() < REOPEN_EVERY) {
            return;
        }
        self.last_open = Some(Instant::now());
        if let Some(r) = self.path.as_deref().and_then(|p| Reader::open(p).ok()) {
            self.reader = Some(r);
        }
    }

    /// Refresh from shared memory and return the tracking state. The last good
    /// pose is held while not running, like upstream does while paused.
    pub fn poll(&mut self) -> i32 {
        if !self.initialized {
            return state::ERR_NOT_INITIALIZED;
        }
        if self.suspended {
            return state::PAUSED;
        }
        if self.reader.is_none() {
            self.reopen();
        }
        let Some(sample) = self.reader.as_ref().and_then(Reader::read) else {
            self.reopen();
            return if self.last_sample.is_some() {
                state::PAUSED
            } else {
                state::INITIALIZING
            };
        };
        if sample.age() > STALE_AFTER {
            self.reopen();
            return state::PAUSED;
        }
        if !sample.tracking() || sample.flags & FLAG_PAUSED != 0 {
            return state::PAUSED;
        }
        let id = (sample.seq, sample.timestamp);
        if self.last_sample != Some(id) {
            self.last_sample = Some(id);
            self.values = to_linuxtrack(&sample.pose);
            self.counter = self.counter.wrapping_add(1);
        }
        state::RUNNING
    }
}
