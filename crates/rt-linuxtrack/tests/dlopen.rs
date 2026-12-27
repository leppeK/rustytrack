//! Loads the built cdylib the way upstream's wrapper does. A single test, since
//! it sets the process environment and the library keeps global state.
#![cfg(target_os = "linux")]

use std::ffi::{CStr, c_char, c_int};
use std::ptr::null_mut;
use std::time::Duration;

use libloading::Library;
use rt_core::Pose;
use rt_shm::{FLAG_PAUSED, FLAG_TRACKING, Writer};

type State = unsafe extern "C" fn() -> c_int;
type Init = unsafe extern "C" fn(*const c_char) -> c_int;
type GetPose = unsafe extern "C" fn(
    *mut f32,
    *mut f32,
    *mut f32,
    *mut f32,
    *mut f32,
    *mut f32,
    *mut u32,
) -> c_int;
type GetFull = unsafe extern "C" fn(*mut [u32; 16], *mut f32, c_int, *mut c_int) -> c_int;

const INITIALIZING: c_int = 1;
const RUNNING: c_int = 2;
const PAUSED: c_int = 3;
const NOT_INITIALIZED: c_int = -1;

/// # Safety
/// `T` must be the symbol's real type.
unsafe fn sym<T: Copy>(lib: &Library, name: &str) -> T {
    // SAFETY: guaranteed by the caller.
    unsafe { *lib.get::<T>(name.as_bytes()).expect(name) }
}

fn read(f: GetPose, counter: &mut u32) -> (c_int, [f32; 6]) {
    let mut v = [99.0f32; 6];
    let p = v.as_mut_ptr();
    // SAFETY: six distinct valid floats and a valid counter.
    let r = unsafe { f(p, p.add(1), p.add(2), p.add(3), p.add(4), p.add(5), counter) };
    (r, v)
}

#[test]
fn pose_through_c_abi() {
    let dir = tempfile::tempdir().unwrap();
    let shm = dir.path().join("pose.shm");
    // SAFETY: this test binary has one test and no other threads use the env.
    unsafe { std::env::set_var("RUSTYTRACK_SHM", &shm) };
    let so = std::env::current_exe()
        .unwrap()
        .with_file_name("liblinuxtrack.so");
    // SAFETY: our own library, without load-time side effects.
    let lib = unsafe { Library::new(&so) }.unwrap();

    for prefix in ["ltr_", "linuxtrack_"] {
        let n = |s: &str| format!("{prefix}{s}");
        // SAFETY: types match linuxtrack.h.
        let (init, state, shutdown, suspend, wakeup, recenter, get, abs, full) = unsafe {
            (
                sym::<Init>(&lib, &n("init")),
                sym::<State>(&lib, &n("get_tracking_state")),
                sym::<State>(&lib, &n("shutdown")),
                sym::<State>(&lib, &n("suspend")),
                sym::<State>(&lib, &n("wakeup")),
                sym::<State>(&lib, &n("recenter")),
                sym::<GetPose>(&lib, &n("get_pose")),
                sym::<GetPose>(&lib, &n("get_abs_pose")),
                sym::<GetFull>(&lib, &n("get_pose_full")),
            )
        };
        let _ = std::fs::remove_file(&shm);
        let mut counter = 0;

        // SAFETY (all calls below): signatures match; pointers are valid or null.
        unsafe {
            assert_eq!(state(), NOT_INITIALIZED);
            assert_eq!(recenter(), NOT_INITIALIZED);
            // Daemon not running yet.
            assert_eq!(init(std::ptr::null()), INITIALIZING);
            assert_eq!(read(get, &mut counter).1, [0.0; 6]);

            let mut w = Writer::create(&shm).unwrap();
            w.write(&Pose::new(10.0, 20.0, 30.0, 1.0, 2.0, 3.0), FLAG_TRACKING);
            std::thread::sleep(Duration::from_millis(600));
            assert_eq!(state(), RUNNING);

            let expected = [-10.0, 20.0, -30.0, 10.0, 20.0, -30.0];
            assert_eq!(read(get, &mut counter), (1, expected));
            assert_eq!(read(get, &mut counter), (0, expected));
            let mut c2 = 0;
            assert_eq!(read(abs, &mut c2), (1, expected));

            let mut pose = [0u32; 16];
            let mut blobs_read = -1;
            assert_eq!(full(&mut pose, null_mut(), 0, &mut blobs_read), 1);
            assert_eq!(blobs_read, 0);
            assert_eq!(f32::from_bits(pose[0]), 20.0); // pitch
            assert_eq!(f32::from_bits(pose[1]), -10.0); // yaw
            assert_eq!(pose[6], counter);

            assert_eq!(
                get(
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut()
                ),
                1
            );
            assert_eq!(full(null_mut(), null_mut(), 0, null_mut()), 0);

            assert_eq!(suspend(), 0);
            w.write(&Pose::new(1.0, 1.0, 1.0, 1.0, 1.0, 1.0), FLAG_TRACKING);
            assert_eq!(state(), PAUSED);
            assert_eq!(read(get, &mut counter), (0, expected));
            assert_eq!(wakeup(), 0);
            assert_eq!(read(get, &mut counter).0, 1);

            w.write(&Pose::ZERO, FLAG_TRACKING | FLAG_PAUSED);
            assert_eq!(state(), PAUSED);
            w.write(&Pose::ZERO, 0);
            assert_eq!(state(), PAUSED);

            w.write(&Pose::ZERO, FLAG_TRACKING);
            assert_eq!(state(), RUNNING);
            std::thread::sleep(Duration::from_millis(1100));
            assert_eq!(state(), PAUSED, "stale");

            assert_eq!(recenter(), 0);
            assert_eq!(shutdown(), 0);
            assert_eq!(shutdown(), NOT_INITIALIZED);
        }
    }

    // SAFETY: types match linuxtrack.h.
    unsafe {
        let init: Init = sym(&lib, "ltr_init");
        let wait: unsafe extern "C" fn(c_int) -> c_int = sym(&lib, "ltr_wait");
        let explain: unsafe extern "C" fn(c_int) -> *const c_char = sym(&lib, "ltr_explain");
        assert_eq!(wait(0), -1);
        let mut w = Writer::create(&shm).unwrap();
        w.write(&Pose::ZERO, FLAG_TRACKING);
        assert_eq!(init(c"Default".as_ptr()), RUNNING);
        assert_eq!(wait(0), 1);
        assert_eq!(wait(5), 0);
        assert_eq!(CStr::from_ptr(explain(RUNNING)), c"Linuxtrack is running.");
    }
}
