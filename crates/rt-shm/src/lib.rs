//! The shared pose file: the single contract between the rustytrack daemon
//! and every in-game bridge (linuxtrack shim, NPClient/FreeTrack DLLs running
//! under Wine/Proton or natively on Windows).
//!
//! It is a plain, file-backed, 128-byte memory map so that it is reachable
//! from inside Wine (via the `Z:` drive) and Steam's pressure-vessel container
//! (which shares `$HOME`). Consistency uses a seqlock: the writer bumps `seq`
//! to odd, writes the payload, then bumps it to even; readers retry while
//! `seq` is odd or changed during the read.
//!
//! Layout (little-endian, `#[repr(C)]`, stable — bump [`VERSION`] on change):
//!
//! | off | type     | field                                              |
//! |-----|----------|----------------------------------------------------|
//! |   0 | u32      | magic = `b"RTPO"`                                  |
//! |   4 | u32      | version                                            |
//! |   8 | u32      | seq (seqlock, atomic)                              |
//! |  12 | u32      | flags ([`FLAG_TRACKING`], [`FLAG_PAUSED`])         |
//! |  16 | f64 × 6  | pose: yaw, pitch, roll (deg), x, y, z (cm)         |
//! |  64 | u64      | timestamp, ns since UNIX epoch (writer clock)      |
//! |  72 | u32      | writer pid                                         |
//! |  76 | u8 × 52  | reserved, zero                                     |
//!
//! The pose is the *final* mapped pose (centred, filtered, curves applied),
//! in rt-core sign conventions. Bridges only convert units/signs to the
//! target protocol.

use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering, fence};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use memmap2::MmapMut;
use rt_core::{Error, Pose, Result};

pub const MAGIC: u32 = u32::from_le_bytes(*b"RTPO");
pub const VERSION: u32 = 1;
pub const SIZE: usize = 128;
pub const FLAG_TRACKING: u32 = 1 << 0;
pub const FLAG_PAUSED: u32 = 1 << 1;

/// File name inside the state directory.
pub const FILE_NAME: &str = "pose.shm";

#[repr(C)]
pub struct Layout {
    pub magic: u32,
    pub version: u32,
    pub seq: AtomicU32,
    pub flags: u32,
    pub pose: [f64; 6],
    pub timestamp_ns: u64,
    pub pid: u32,
    pub reserved: [u8; 52],
}

const _: () = assert!(std::mem::size_of::<Layout>() == SIZE);

/// Default location: `$HOME/.local/state/rustytrack/pose.shm` on Unix
/// (`$XDG_STATE_HOME` honoured), `%LOCALAPPDATA%\rustytrack\pose.shm` on Windows.
/// Override with `RUSTYTRACK_SHM`.
pub fn default_path() -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("RUSTYTRACK_SHM") {
        return Ok(PathBuf::from(p));
    }
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
    };
    base.map(|b| b.join("rustytrack").join(FILE_NAME))
        .ok_or_else(|| Error::NotFound("home / LOCALAPPDATA".into()))
}

/// A sample read from the shared file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub pose: Pose,
    pub flags: u32,
    pub timestamp: SystemTime,
    pub seq: u32,
}

impl Sample {
    pub fn tracking(&self) -> bool {
        self.flags & FLAG_TRACKING != 0
    }
    /// Age relative to now (zero if the clock went backwards).
    pub fn age(&self) -> Duration {
        SystemTime::now()
            .duration_since(self.timestamp)
            .unwrap_or_default()
    }
}

fn map(path: &Path, create: bool) -> Result<MmapMut> {
    if create && let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .truncate(false)
        .open(path)?;
    if create {
        file.set_len(SIZE as u64)?;
    } else if file.metadata()?.len() < SIZE as u64 {
        return Err(Error::Other("shared pose file too small".into()));
    }
    // SAFETY: the file is sized to SIZE; concurrent modification by other
    // processes is expected and only accessed through atomics / volatile reads.
    Ok(unsafe { MmapMut::map_mut(&file)? })
}

pub struct Writer {
    mmap: MmapMut,
}

impl Writer {
    pub fn create(path: &Path) -> Result<Self> {
        let mut w = Self {
            mmap: map(path, true)?,
        };
        let l = w.layout_mut();
        l.magic = MAGIC;
        l.version = VERSION;
        l.pid = std::process::id();
        l.flags = 0;
        Ok(w)
    }

    fn layout_mut(&mut self) -> &mut Layout {
        // SAFETY: mapping is SIZE bytes, page-aligned, and Layout is repr(C) of SIZE.
        unsafe { &mut *(self.mmap.as_mut_ptr() as *mut Layout) }
    }

    pub fn write(&mut self, pose: &Pose, flags: u32) {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let l = self.layout_mut();
        let s = l.seq.load(Ordering::Relaxed);
        l.seq.store(s.wrapping_add(1) | 1, Ordering::Relaxed);
        fence(Ordering::Release);
        // SAFETY: plain field writes through a valid exclusive pointer; volatile so
        // they are not elided/reordered across the seqlock (readers are other processes).
        unsafe {
            std::ptr::write_volatile(&mut l.pose, pose.0);
            std::ptr::write_volatile(&mut l.flags, flags);
            std::ptr::write_volatile(&mut l.timestamp_ns, ts);
        }
        fence(Ordering::Release);
        let odd = l.seq.load(Ordering::Relaxed);
        l.seq.store(odd.wrapping_add(1), Ordering::Release);
    }

    /// Mark as not tracking (e.g. on shutdown), keeping the last pose.
    pub fn set_idle(&mut self) {
        // SAFETY: see `write`.
        let pose = Pose(unsafe { std::ptr::read_volatile(&self.layout_mut().pose) });
        self.write(&pose, 0);
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.set_idle();
    }
}

pub struct Reader {
    mmap: MmapMut,
}

impl Reader {
    pub fn open(path: &Path) -> Result<Self> {
        Ok(Self {
            mmap: map(path, false)?,
        })
    }

    fn layout(&self) -> &Layout {
        // SAFETY: see Writer::layout_mut.
        unsafe { &*(self.mmap.as_ptr() as *const Layout) }
    }

    /// Consistent snapshot, or `None` if the header is invalid or the writer
    /// is mid-update for too long.
    pub fn read(&self) -> Option<Sample> {
        let l = self.layout();
        if l.magic != MAGIC || l.version != VERSION {
            return None;
        }
        for _ in 0..64 {
            let s1 = l.seq.load(Ordering::Acquire);
            if s1 & 1 == 1 {
                std::hint::spin_loop();
                continue;
            }
            // SAFETY: volatile reads of plain data; torn reads are detected by seq.
            let (pose, flags, ts) = unsafe {
                (
                    std::ptr::read_volatile(&l.pose),
                    std::ptr::read_volatile(&l.flags),
                    std::ptr::read_volatile(&l.timestamp_ns),
                )
            };
            fence(Ordering::Acquire);
            if l.seq.load(Ordering::Relaxed) == s1 {
                return Some(Sample {
                    pose: Pose(pose),
                    flags,
                    timestamp: UNIX_EPOCH + Duration::from_nanos(ts),
                    seq: s1,
                });
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sub/pose.shm");
        let mut w = Writer::create(&p).unwrap();
        let r = Reader::open(&p).unwrap();
        let pose = Pose::new(1.0, 2.0, 3.0, 4.0, 5.0, 6.0);
        w.write(&pose, FLAG_TRACKING);
        let s = r.read().unwrap();
        assert_eq!(s.pose, pose);
        assert!(s.tracking());
        assert!(s.age() < Duration::from_secs(5));
        drop(w);
        assert!(!r.read().unwrap().tracking());
    }

    #[test]
    fn layout_offsets() {
        assert_eq!(std::mem::offset_of!(Layout, seq), 8);
        assert_eq!(std::mem::offset_of!(Layout, pose), 16);
        assert_eq!(std::mem::offset_of!(Layout, timestamp_ns), 64);
        assert_eq!(std::mem::offset_of!(Layout, pid), 72);
    }

    #[test]
    fn invalid_header_reads_none() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("pose.shm");
        std::fs::write(&p, [0u8; SIZE]).unwrap();
        assert!(Reader::open(&p).unwrap().read().is_none());
    }

    #[test]
    fn concurrent_reads_are_consistent() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("pose.shm");
        let mut w = Writer::create(&p).unwrap();
        let r = Reader::open(&p).unwrap();
        let h = std::thread::spawn(move || {
            for i in 0..200_000 {
                let v = i as f64;
                w.write(&Pose([v; 6]), FLAG_TRACKING);
            }
        });
        let mut n = 0;
        while !h.is_finished() {
            if let Some(s) = r.read() {
                assert!(s.pose.0.iter().all(|&x| x == s.pose.0[0]), "torn read");
                n += 1;
            }
        }
        h.join().unwrap();
        assert!(n > 0);
    }
}
