//! Loads a built DLL the way a game does and checks what it returns for the
//! pose published by the `write_pose` example. Also checks `FT_SharedMem`
//! when `--bridge` is given (the bridge must be running).
//!
//! Usage: `dll_probe <dll> [--bridge]`

#[cfg(target_os = "windows")]
mod probe {
    use std::ffi::{CStr, CString, c_char};
    use std::time::Duration;

    use rt_npclient::abi::{FtData, FtHeap, TirData};
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
    use windows_sys::Win32::System::Memory::{FILE_MAP_READ, MapViewOfFile, OpenFileMappingA};

    type Proc = unsafe extern "system" fn() -> isize;

    fn check_ft(data: &FtData) {
        let want = [-90f32.to_radians(), 45f32.to_radians(), 18f32.to_radians()];
        assert_eq!(data.pose[..3], want);
        assert_eq!(data.pose[3..], [250.0, -50.0, 100.0]);
    }

    pub fn run() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let name = CString::new(args[0].as_str()).unwrap();
        // SAFETY: NUL-terminated path to our own DLL.
        let dll = unsafe { LoadLibraryA(name.as_ptr().cast()) };
        assert!(!dll.is_null(), "LoadLibrary failed");
        let get = |symbol: &CStr| -> Proc {
            // SAFETY: valid module and NUL-terminated name.
            unsafe { GetProcAddress(dll, symbol.as_ptr().cast()) }
                .unwrap_or_else(|| panic!("missing export {symbol:?}"))
        };
        // SAFETY: each pointer is cast to the documented signature of that
        // export, and the out-pointers are valid.
        unsafe {
            let np_get: unsafe extern "system" fn(*mut TirData) -> i32 =
                std::mem::transmute(get(c"NP_GetData"));
            let np_version: unsafe extern "system" fn(*mut u16) -> i32 =
                std::mem::transmute(get(c"NP_QueryVersion"));
            let np_register: unsafe extern "system" fn(u16) -> i32 =
                std::mem::transmute(get(c"NP_RegisterProgramProfileID"));
            let ft_get: unsafe extern "system" fn(*mut FtData) -> i32 =
                std::mem::transmute(get(c"FTGetData"));
            let ft_provider: unsafe extern "system" fn() -> *const c_char =
                std::mem::transmute(get(c"FTProvider"));

            let mut version = 0;
            np_version(&mut version);
            assert_eq!(version, 0x0500);
            np_register(1234);
            assert_eq!(CStr::from_ptr(ft_provider()), c"FreeTrack");

            let mut a = TirData::default();
            let status = np_get(&mut a);
            println!("NP_GetData -> {status} {a:?}");
            assert_eq!(status, 0, "not tracking");
            assert_eq!((a.yaw, a.pitch), (-8191.5, 4095.75));
            assert!((a.roll - 1638.3).abs() < 0.01);
            assert_eq!(a.tx, 8191.5);
            std::thread::sleep(Duration::from_millis(100));
            let mut b = TirData::default();
            np_get(&mut b);
            assert_ne!(a.frame, b.frame, "frame did not advance");

            let mut ft = FtData::default();
            assert_eq!(ft_get(&mut ft), 1);
            println!("FTGetData -> {ft:?}");
            check_ft(&ft);
        }

        if args.iter().any(|a| a == "--bridge") {
            // SAFETY: the mapping is opened by name and checked; FtHeap is
            // plain data of the mapped size.
            let heap = unsafe {
                let mapping = OpenFileMappingA(FILE_MAP_READ, 0, c"FT_SharedMem".as_ptr().cast());
                assert!(!mapping.is_null(), "FT_SharedMem missing");
                let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, size_of::<FtHeap>());
                assert!(!view.Value.is_null());
                view.Value.cast::<FtHeap>().read_volatile()
            };
            println!("FT_SharedMem -> {heap:?}");
            check_ft(&heap.data);
        }
        println!("PASS");
    }
}

fn main() {
    #[cfg(target_os = "windows")]
    probe::run();
}
