//! Publishes the rustytrack pose as `FT_SharedMem` for games that read
//! FreeTrack shared memory directly.
//!
//! Usage: `rustytrack-ft-bridge [--wait-pid <windows pid>]`

#[cfg(target_os = "windows")]
mod bridge {
    use std::io::{Error, Result};

    use rt_npclient::abi::{FtData, FtHeap};
    use rt_npclient::source::Source;
    use rt_npclient::{convert, win};
    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
    use windows_sys::Win32::Media::timeBeginPeriod;
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingA, FILE_MAP_WRITE, MapViewOfFile, PAGE_READWRITE,
    };
    use windows_sys::Win32::System::Threading::{
        CreateMutexA, OpenProcess, PROCESS_SYNCHRONIZE, ReleaseMutex, Sleep, WaitForSingleObject,
    };

    const PERIOD_MS: u32 = 4;
    const WAIT_ABANDONED: u32 = 0x80;

    fn check(handle: HANDLE) -> Result<HANDLE> {
        if handle.is_null() {
            Err(Error::last_os_error())
        } else {
            Ok(handle)
        }
    }

    fn wait_pid() -> Result<Option<u32>> {
        let mut args = std::env::args().skip(1);
        match (args.next().as_deref(), args.next(), args.next()) {
            (None, ..) => Ok(None),
            (Some("--wait-pid"), Some(pid), None) => pid.parse().map(Some).map_err(Error::other),
            _ => Err(Error::other(
                "usage: rustytrack-ft-bridge [--wait-pid <pid>]",
            )),
        }
    }

    pub fn run() -> Result<()> {
        let parent = match wait_pid()? {
            // SAFETY: plain FFI call; the result is checked.
            Some(pid) => Some(check(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) })?),
            None => None,
        };
        let size = size_of::<FtHeap>();
        // SAFETY: a pagefile-backed mapping with a NUL-terminated name.
        let mapping = check(unsafe {
            CreateFileMappingA(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE,
                0,
                size as u32,
                c"FT_SharedMem".as_ptr().cast(),
            )
        })?;
        // SAFETY: `mapping` is valid and at least `size` bytes.
        let view = unsafe { MapViewOfFile(mapping, FILE_MAP_WRITE, 0, 0, size) };
        let heap = view.Value.cast::<FtHeap>();
        if heap.is_null() {
            return Err(Error::last_os_error());
        }
        // SAFETY: NUL-terminated name, default security.
        let mutex =
            check(unsafe { CreateMutexA(std::ptr::null(), 0, c"FT_Mutext".as_ptr().cast()) })?;
        // SAFETY: plain FFI call; improves sleep resolution for this process.
        unsafe { timeBeginPeriod(1) };

        let mut source = Source::new(win::pose_path);
        let mut last: Option<FtData> = None;
        loop {
            let state = source.poll();
            let data = convert::ft_data(&state.pose, state.frame);
            // SAFETY: `mutex` is valid; `heap` points to a mapped, page-aligned
            // FtHeap. Other processes access it, hence volatile.
            unsafe {
                if matches!(
                    WaitForSingleObject(mutex, 16),
                    WAIT_OBJECT_0 | WAIT_ABANDONED
                ) {
                    // Echo the game ID with an all-zero key: no encryption.
                    let id = (&raw const (*heap).game_id).read_volatile();
                    (&raw mut (*heap).table).write_volatile([0; 8]);
                    (&raw mut (*heap).game_id2).write_volatile(id);
                    if source.is_open() && last != Some(data) {
                        (&raw mut (*heap).data).write_volatile(data);
                        last = Some(data);
                    }
                    ReleaseMutex(mutex);
                }
            }
            // SAFETY: `parent` is a valid process handle; Sleep has no preconditions.
            unsafe {
                match parent {
                    Some(p) if WaitForSingleObject(p, PERIOD_MS) == WAIT_OBJECT_0 => return Ok(()),
                    Some(_) => {}
                    None => Sleep(PERIOD_MS),
                }
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn main() -> std::io::Result<()> {
    bridge::run()
}

#[cfg(not(target_os = "windows"))]
fn main() {
    eprintln!("rustytrack-ft-bridge is a Windows program; build it for a windows target");
    std::process::exit(1);
}
