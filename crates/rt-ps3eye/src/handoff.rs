//! Latest-frame triple buffer: the producer, the shared slot and the consumer
//! each own one buffer and only ever swap them, so nothing is copied under the
//! lock or allocated per frame.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rt_core::{Error, Result};

#[derive(Debug)]
pub(crate) struct Buffer {
    pub data: Vec<u8>,
    pub timestamp: Instant,
    pub sequence: u64,
}

impl Buffer {
    pub(crate) fn new(len: usize) -> Self {
        Self {
            data: vec![0; len],
            timestamp: Instant::now(),
            sequence: 0,
        }
    }
}

#[derive(Debug)]
struct Slot {
    buffer: Buffer,
    fresh: bool,
    failure: Option<String>,
}

#[derive(Debug)]
pub(crate) struct Handoff {
    slot: Mutex<Slot>,
    ready: Condvar,
}

impl Handoff {
    pub(crate) fn new(len: usize) -> Self {
        Self {
            slot: Mutex::new(Slot {
                buffer: Buffer::new(len),
                fresh: false,
                failure: None,
            }),
            ready: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Hand over a completed frame; `buffer` receives a recycled one. An
    /// unconsumed older frame is overwritten.
    pub(crate) fn publish(&self, buffer: &mut Buffer) {
        let mut slot = self.lock();
        std::mem::swap(&mut slot.buffer, buffer);
        slot.fresh = true;
        self.ready.notify_one();
    }

    /// Report that the producer has died.
    pub(crate) fn fail(&self, reason: String) {
        self.lock().failure = Some(reason);
        self.ready.notify_one();
    }

    /// Forget any pending frame or failure.
    pub(crate) fn reset(&self) {
        let mut slot = self.lock();
        slot.fresh = false;
        slot.failure = None;
    }

    /// Swap the newest unseen frame into `buffer`.
    pub(crate) fn take(&self, buffer: &mut Buffer, timeout: Duration) -> Result<()> {
        let (mut slot, _) = self
            .ready
            .wait_timeout_while(self.lock(), timeout, |s| !s.fresh && s.failure.is_none())
            .unwrap_or_else(PoisonError::into_inner);
        if slot.fresh {
            std::mem::swap(&mut slot.buffer, buffer);
            slot.fresh = false;
            return Ok(());
        }
        match &slot.failure {
            Some(reason) => Err(Error::Device(reason.clone())),
            None => Err(Error::Timeout),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivers_newest_once_then_reports_failure() {
        let h = Handoff::new(1);
        let (mut back, mut front) = (Buffer::new(1), Buffer::new(1));
        let short = Duration::from_millis(1);
        assert!(matches!(h.take(&mut front, short), Err(Error::Timeout)));
        for i in 1..=3 {
            back.data[0] = i;
            h.publish(&mut back);
        }
        h.take(&mut front, short).unwrap();
        assert_eq!(front.data, [3]);
        assert!(matches!(h.take(&mut front, short), Err(Error::Timeout)));
        h.fail("gone".into());
        assert!(matches!(h.take(&mut front, short), Err(Error::Device(_))));
    }
}
