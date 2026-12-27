# Wine / Proton bridge: getting Linux head-tracking data into a game prefix

Status: research, Phase 2. Sources are opentrack `master` (`proto-wine/*`, `freetrackclient/*`, `contrib/npclient/*`), fetched 2026-12-27, plus community reports cited inline. **UNVERIFIED** marks anything I could not confirm from a primary source.

## TL;DR

- opentrack's Wine output (`proto-wine`) launches a **Wine-loadable Unix `.so`** (`opentrack-wrapper-wine.exe.so`) inside the target prefix. That wrapper copies pose data from a **POSIX shm** into a **Wine named file mapping** `FT_SharedMem`, and writes the NPClient/FreeTrack registry keys.
- The launch depends on the **exact Wine/Proton binary**. The wrapper must be loaded by a Wine that is ABI-compatible with the build. This is the main fragility.
- Community reports (2026) show that launching a separate `wine` against the same prefix starts a **second wineserver**, so named mappings and registry writes may not reach the running game. The working workaround was a Windows opentrack copy run inside the prefix with `protontricks-launch`, fed by UDP. **UNVERIFIED** as a general rule; a single report.
- Recommendation for rustytrack: no POSIX-shm bridge. Use a **file-backed** pose file under the Linux home (visible in the Proton sandbox), read by our Windows NPClient/FreeTrack DLLs inside the prefix. Add a small Windows helper exe only for registry setup and diagnostics. See §6.

## 1. Sources

| Item | URL (raw, opentrack `master`) |
|------|-------------------------------|
| Wine output: launch, env, prefix selection, shm open | https://raw.githubusercontent.com/opentrack/opentrack/master/proto-wine/ftnoir_protocol_wine.cpp |
| Proton env (`PATH`, `LD_LIBRARY_PATH`, runtime libs, compatdata lookup) | https://raw.githubusercontent.com/opentrack/opentrack/master/proto-wine/proton.cpp |
| Wrapper main (Linux side and Wine side loop) | https://raw.githubusercontent.com/opentrack/opentrack/master/proto-wine/opentrack-wrapper-wine-main.cxx |
| Wrapper, Windows build: registry writer | https://raw.githubusercontent.com/opentrack/opentrack/master/proto-wine/opentrack-wrapper-wine-windows.cxx |
| Wrapper, POSIX build | https://raw.githubusercontent.com/opentrack/opentrack/master/proto-wine/opentrack-wrapper-wine-posix.cxx |
| Shared struct and names | https://raw.githubusercontent.com/opentrack/opentrack/master/proto-wine/wine-shm.h |
| DeepWiki summary (secondary) | https://deepwiki.com/opentrack/opentrack/6.1-wine-protocol |
| Proton sandbox issue | https://github.com/opentrack/opentrack/issues/1898 |
| Proton/Lutris UMU RFC | https://github.com/opentrack/opentrack/issues/1923 |
| Wine/Proton communication thread (2026 reports) | https://github.com/opentrack/opentrack/issues/1442 |
| Distrobox case study (2026) | https://benninger.ca/posts/nuclear-option-head-tracking/ |

Note: the path `proto-wine/opentrack-wrapper-wine.exe.so` referenced in DeepWiki is built from `opentrack-wrapper-wine-main.cxx`, `-windows.cxx`, `-posix.cxx` and `compat/shm.cpp`. The `compat/` sources were not fetched.

## 2. How opentrack launches the wrapper (`ftnoir_protocol_wine.cpp`, `wine::initialize()`)

1. **Pick the Wine binary.**
   - Plain Wine: `wine_path = "wine"` (from `PATH`), or a selected/custom path. A leading `~` is expanded from `$HOME`.
   - Proton (`s.variant_proton`): `wine_path = <proton_path>/bin/wine`.
2. **Build the environment.** Start from `QProcessEnvironment::systemEnvironment()`.
   - Proton: `make_steam_environ(proton_path)` (`proton.cpp`):
     - `PATH` = `<PROTON_DIST>/bin:` + existing `PATH`.
     - `LD_LIBRARY_PATH` = `<PROTON_DIST>/lib:<PROTON_DIST>/lib64:` + Steam runtime dirs (`~/.local/share/Steam/ubuntu12_32/steam-runtime/{pinned_libs_32,pinned_libs_64,i386/...,amd64/...}`) + existing `LD_LIBRARY_PATH`.
     - Fails with "Couldn't find a Steam runtime." if no runtime directory exists.
   - Prefix:
     - Steam Play (`variant_proton_steamplay`): `WINEPREFIX` = `make_wineprefix(appid)` = the first existing of `~/.steam/steam/steamapps/compatdata/<appid>/pfx`, `~/.local/share/Steam/steamapps/compatdata/<appid>/pfx`, `~/.steam/debian-installation/...`. Note: **last match wins** (the loop overwrites `app_wineprefix`).
     - Otherwise: a user-supplied absolute prefix path (`wineprefix` or `protonprefix`). Relative paths are rejected.
   - `WINEESYNC=1` / `WINEFSYNC=1` if those options are on.
   - **`OTR_WINE_PROTO = protocol + 1`** (1 = FreeTrack, 2 = NPClient, 3 = both). Read by the wrapper (`create_registry_key`).
3. **Start the wrapper.** `wrapper.start(wine_path, { OPENTRACK_BASE_PATH + OPENTRACK_LIBRARY_PATH + "opentrack-wrapper-wine.exe.so" })`. So the process is `wine <path>/opentrack-wrapper-wine.exe.so`. The `.exe.so` is an ELF shared object that Wine loads as a built-in PE-replacement. This is the "winelib" model. It is sensitive to the Wine version (ABI of `ntdll`/`kernel32` exports).
4. **Open the shm.** Both sides map `WINE_SHM_NAME`. The Linux side maps `WineSHM` with `shm_open`. The Wine side maps the named file mapping `FT_SharedMem` (`sizeof(FTHeap)`) and mutex `FT_Mutext` (`ShmWine("FT_SharedMem", "FT_Mutext", sizeof(FTHeap))`, `opentrack-wrapper-wine-main.cxx`).
5. **Pose updates** (`wine::pose()`): Linux side writes `shm->data[0..5]` (translation ×10, angles in radians) and copies `gameid`. The Wine-side loop then copies to `FT_SharedMem` every 4 ms.
6. **Shutdown.** `shm->stop = true`, wait 100 ms for the wrapper, else kill (`wine::~wine()`).

## 3. Byte layouts on the bridge

See `npclient-freetrack.md` §2–§3 for `FTData` (92 B), `FTHeap` (108 B), and `WineSHM` (72 B, computed by hand; **UNVERIFIED by compile**).

Summary of the POSIX side:
- name: `WINE_SHM_NAME = "facetracknoir-wine-shm"` (`wine-shm.h`). The POSIX path is probably `"/facetracknoir-wine-shm"` (**UNVERIFIED**: `compat/shm.cpp` not read).
- mutex: `WINE_MTX_NAME = "facetracknoir-wine-mtx"`.
- `WineSHM`: `double data[6]` (TX,TY,TZ,Yaw,Pitch,Roll), `int gameid, gameid2`, `uint8 table[8]`, `bool stop`.

## 4. Why the bridge is fragile (what the sources and reports show)

1. **Wine binary must match the wrapper.** `ftnoir_protocol_wine.cpp` passes the `.exe.so` path to whatever `wine_path` points at. A mismatched Proton/Wine version fails at load time (not verified here; the build is version-specific by design).
2. **Separate wineserver.** Report (opentrack issue #1442, 2026-09-13, Jess713): running the bridge against a Proton prefix that is already in use **starts a second, independent `wineserver`**. `ps aux` showed it. Named objects (`FT_SharedMem`, the mutex) and registry writes then did not reach the game. **UNVERIFIED** as a general rule; one detailed, recent report.
3. **Sandbox path visibility.** The game runs inside Proton's bwrap container. The registry path it reads must exist **inside that sandbox**. Issue #1898 (sthalik, 2024-07-22; kakra's reply) explains that Proton "executes within a bwrap container, it can access stuff in your home directory but only very selected locations of the system". Use a path under `$HOME`, or install the DLL under the prefix's `drive_c`.
4. **Distrobox/containers.** The 2026 case study (https://benninger.ca/posts/nuclear-option-head-tracking/) shows the same issue: the opentrack wrapper in a container must share `/tmp` (wineserver socket), `/dev/shm` (pose), and the same absolute paths as the host game. A non-host path written to the registry (`/usr/libexec/opentrack` inside a container) is invisible to the game.
5. **Steam library drive**: the case study notes the game living on another drive mattered; **UNVERIFIED** cause, treat as a path-visibility issue.
6. **Proton-only Steam support.** The opentrack RFC (https://github.com/opentrack/opentrack/issues/1923) says the Proton variant only searches `~/.steam/steam/steamapps/common` for Proton builds, and does not work with UMU/Lutris-launched titles. **UNVERIFIED** current state.

## 5. Alternatives

| Approach | How | Status / evidence |
|----------|-----|-------------------|
| **opentrack `proto-wine`** (above) | POSIX shm → Wine `.exe.so` wrapper → `FT_SharedMem` | Works for some users (2021 X4 writeup https://beko.famkos.net/2021/05/03/head-tracking-for-x4-foundations-on-linux/; 2026 distrobox writeup). Version-sensitive. |
| **Windows opentrack inside prefix + UDP** (`protontricks-launch --appid <id> opentrack.exe`) | Linux opentrack outputs UDP to `127.0.0.1:<port>`; the Windows copy inside the prefix takes UDP input and outputs FreeTrack 2.0 Enhanced | Confirmed working by one 2026 report (opentrack #1442 comment, Jess713). Also suggested by lesliev upthread. UDP avoids shm entirely. |
| **Direct UDP into a Windows DLL** | Our Linux daemon sends UDP; a Windows DLL in the prefix receives it | Not implemented by any project we found. It would be ours to build. |
| **linuxtrack-wine / linuxtrackx-ir "MinGW PE Wine bridge"** | Fork README says it uses a MinGW PE bridge and "no winegcc". | Fork claim only. Not read. **UNVERIFIED.** https://github.com/fwfa123/linuxtrackx-ir |
| **Virtual joystick** (libevdev/uinput) | Map head axes to a joystick the game binds | Works everywhere, but worse input response (War Thunder forum RFI, 2024). |

## 6. Recommended rustytrack design (Linux daemon → prefix)

Goal: Linux daemon writes pose; game in Proton prefix reads it through NPClient64 / FreeTrack64 DLLs we ship.

```
rustytrack-d (Linux)
   │  writes pose every frame, lock-free, 1 file
   ▼
~/.local/share/rustytrack/pose.dat   (108-byte FTHeap layout, see npclient-freetrack.md §2.2)
   ▲  mapped via CreateFileMappingA(<file handle>) by the Windows DLL
   │
NPClient64.dll / FreeTrackClient64.dll  (ours, in <prefix>/drive_c/... or under $HOME)
   ▲  loaded by the game via the registry Path value
   │
game (Proton, bwrap sandbox; $HOME visible)
```

Steps:
1. **Pose file, not shm.** `rustytrack-d` writes a fixed 108-byte `FTHeap` into a file under `$HOME` (e.g. `~/.local/share/rustytrack/pose.dat`, created with `ftruncate`). The Windows DLL maps the same file via a host-visible path (`Z:\home\<user>\.local\share\rustytrack\pose.dat`). Wine turns file mappings into host `mmap`s, so writes are coherent across processes. This avoids the named-object and second-wineserver problems in §4. **UNVERIFIED** in Proton; test first (CI test under Wine, PLAN §10).
2. **Seqlock or DataID** in the file: the daemon increments `DataID` and writes the struct; the DLL copies under a retry loop. Avoid the `FT_Mutext` mutex in the daemon path.
3. **Registry from the installer, not from the daemon.** Write `HKCU\Software\NaturalPoint\NATURALPOINT\NPClient Location` / `Path` and `HKCU\Software\Freetrack\FreeTrackClient` / `Path` into `<prefix>/user.reg` **while no wineserver for that prefix is running**, or via `wine reg add` with `WINEPREFIX` set and the game stopped. Mixing in a live wineserver caused the §4.2 problem.
4. **Helper exe**: a small `rustytrack-wine.exe` (mingw-w64, shipped by our installer) for diagnostics only: it prints `FT_SharedMem` / pose file contents and the registry value, so users can check a prefix without the game. Do not run it as a bridge.
5. **Launch**: the installer detects `compatdata/<appid>/pfx` (Steam) or the Lutris/Heroic prefix, writes the registry keys, and copies the DLLs. The daemon does not need to launch Wine at all. This avoids the wrapper ABI fragility in §4.1 entirely.
6. **Fallback**: if file mapping fails in some Proton build, fall back to UDP into a Windows helper inside the prefix (the §5 approach that was confirmed working in 2026).

Test matrix additions (PLAN §7 and §10):
- A CI job that runs the DLL under a pinned Wine with a pre-created pose file and checks `NP_GetData` output ranges (±16383).
- Manual: Proton Experimental + one stable Proton, War Thunder Steam build (PLAN §5 test matrix).

## 7. Risks

- **High:** file-backed `FTHeap` visibility across Proton's sandbox and wineserver is **UNVERIFIED**. Must be validated before committing to design §6.
- **High:** registry writes to a prefix whose wineserver is running may be lost. Write only when the prefix is idle.
- **Medium:** game may check `NP_GetSignature` or `QueryVersion` (see npclient-freetrack.md §6).
- **Medium:** Steam library on another drive; paths must be resolvable inside bwrap. Prefer `$HOME`.
- **Low:** Proton version drift affects only the DLL route (no `.exe.so`), which is why the file-backed design is preferred.
