# War Thunder native Linux: head tracking path and liblinuxtrack ABI

Status: research, Phase 2 (PLAN.md §9). Sources were read from GitHub raw files on `master` (fetched 2026-12-27). Items marked **UNVERIFIED** could not be confirmed from primary sources.

## TL;DR

- **Whether WT native Linux actually loads `liblinuxtrack.so.0` is UNVERIFIED.** I found no source, changelog or binary string dump that proves it. The only War Thunder-specific evidence is a 2024 forum RFI that concludes the Linux client is "unlikely" to contain any TrackIR/FreeTrack path, and a third-party fork's README that lists War Thunder as "supported" without a citation.
- The **ABI is fully specified** by uglyDwarf/linuxtrack. The game-facing `linuxtrack_*` API lives in `src/linuxtrack.c`, and it `dlopen()`s `liblinuxtrack.so.0`, then `dlsym()`s the `ltr_*` functions. Nine of those are mandatory.
- Recommendation: build `liblinuxtrack.so.0` as a Rust cdylib that exports exactly the `ltr_*` symbols from `src/liblt.sym`, with the struct layouts below. Install it where the library search finds it, and make the game-side behaviour **testable** before investing more. See §7.

## 1. Sources

| Item | URL (raw, master) |
|------|-------------------|
| Public header (game-facing API, struct `linuxtrack_pose_t`) | https://raw.githubusercontent.com/uglyDwarf/linuxtrack/master/src/linuxtrack.h |
| Game-side wrapper: dlopen, search order, `linuxtrack1.conf` parse | https://raw.githubusercontent.com/uglyDwarf/linuxtrack/master/src/linuxtrack.c |
| Shared-memory client impl (exported `ltr_*`) | https://raw.githubusercontent.com/uglyDwarf/linuxtrack/master/src/ltlib.c |
| Internal structs (`linuxtrack_full_pose_t`, `struct ltr_comm`) | https://raw.githubusercontent.com/uglyDwarf/linuxtrack/master/src/ltlib.h, `src/ltlib_int.h` |
| Exported symbol list | https://raw.githubusercontent.com/uglyDwarf/linuxtrack/master/src/liblt.sym |
| Shm/mmap, lock, server fork, `get_default_file_name`, `get_app_path` | `src/ipc_utils.c`, `src/ipc_utils.h`, `src/utils.c` (same base URL) |
| Pose computation (counter, units, axis sign) | `src/tracking.c` (same base URL) |
| Build: which .so exports what | `src/Makefile.am` lines 32, 46-49, 111-114 (same base URL) |
| Example config | `src/linuxtrack1.conf` |

No opentrack `proto-linuxtrack` exists. The opentrack `master` tree has no such directory (checked 2026-12-27 via the GitHub contents API). Its Linux-game path is `proto-wine` (see `wine-bridge.md`) and it has no native liblinuxtrack output.

## 2. What the game (or its linked helper) does

### 2.1 Game-side wrapper (`src/linuxtrack.c`)

The public header declares `linuxtrack_*`. `linuxtrack.c` implements them as a **dlopen shim**, and it is compiled into the consumer via `liblinuxtrack_int.la` (`Makefile.am` lines 51-52, marked `noinst`). Whether War Thunder embeds this exact file is **UNVERIFIED**; it may have its own loader.

Flow:
1. `linuxtrack_init(cust_section)` calls `linuxtrack_load_library()`, then `ltr_init_fun(cust_section)` (`linuxtrack.c` `linuxtrack_init`).
2. Library search, in order (`linuxtrack_find_library`, `linuxtrack.c`):
   1. Env var `LINUXTRACK_LIBS`, colon-separated paths, each tried with `dlopen(RTLD_NOW|RTLD_LOCAL)`.
   2. `prefix` from `$HOME/.config/linuxtrack/linuxtrack1.conf`. Parsed by `linuxtrack_get_prefix()` with `sscanf(line, "%s = \"%[^\"\n]")`, key compared case-insensitively to `prefix`. If the key is missing, the result is `err_NO_CONFIG`.
   3. For each entry in `lib_locations[]` the candidate path is `prefix + "/../" + entry`. Entries (`linuxtrack.c` `lib_locations`):
      - `/lib/linuxtrack/liblinuxtrack.so.0`
      - `/lib32/linuxtrack/liblinuxtrack32.so.0`
      - `/lib/i386-linux-gnu/linuxtrack/liblinuxtrack.so.0` (and 32-bit variant)
      - `/lib/x86_64-linux-gnu/linuxtrack/liblinuxtrack.so.0`
      - legacy: `/lib/liblinuxtrack.so.0`, `/lib32/liblinuxtrack.so.0`, `/lib32/liblinuxtrack32.so.0`, `/lib/i386-linux-gnu/liblinuxtrack.so.0`, `/lib/x86_64-linux-gnu/liblinuxtrack.so.0`.
   - Because of the `"/../"` join, `prefix = "/usr"` resolves to `/usr/../` + `/lib/...` = `/lib/...`. Only paths under the filesystem root `/lib*` are hit. A prefix of `/usr` does **not** find `/usr/lib/x86_64-linux-gnu/...` directly (on merged-/usr systems `/lib` is a symlink to `/usr/lib`, so it works there).
3. `dlsym` of each name in `functions[]` (`linuxtrack.c`). **Mandatory** (missing one aborts with `err_SYMBOL_LOOKUP`): `ltr_init`, `ltr_shutdown`, `ltr_suspend`, `ltr_wakeup`, `ltr_recenter`, `ltr_get_pose`, `ltr_get_pose_full`, `ltr_get_tracking_state`, `ltr_get_abs_pose`. **Optional**: `ltr_explain`, `ltr_request_frames`, `ltr_get_frame`, `ltr_notification_on`, `ltr_get_notify_pipe`, `ltr_wait`.
4. Logs go to `/tmp/linuxtrack.logXXXXXX` (`linuxtrack_log`).

### 2.2 The `linuxtrack1.conf` file

Path: `$HOME/.config/linuxtrack/linuxtrack1.conf` (`utils.c` `ltr_int_get_default_file_name`, and `linuxtrack.c` `linuxtrack_get_prefix`). The key the wrapper needs is `prefix`. The real server reads `PREFIX` (`utils.c` `ltr_int_get_app_path`, which does `strcasecmp(key,"PREFIX")` and then `" = \"..."`). Format: `Prefix = "/usr"` (case-insensitive key).

The shipped example (`src/linuxtrack1.conf`) contains sections `[Global]`, `[TrackIR]`, `[NP TrackClip]`, `[Default]` and so on, with `Model = NP TrackClip`. The section name is what `ltr_init(cust_section)` receives. It is `"Default"` when NULL (`ltlib.c` `ltr_int_init_helper`).

## 3. Exported ABI

### 3.1 Game-facing API (`src/linuxtrack.h`)

All functions are `extern "C"`. `linuxtrack_state_type` is a C enum (4 bytes):

| Value | Name |
|------:|------|
| 0 | `LINUXTRACK_OK` |
| 1 | `INITIALIZING` |
| 2 | `RUNNING` |
| 3 | `PAUSED` |
| 4 | `STOPPED` |
| -1 | `err_NOT_INITIALIZED` |
| -2 | `err_SYMBOL_LOOKUP` |
| -3 | `err_NO_CONFIG` |
| -4 | `err_NOT_FOUND` |
| -5 | `err_PROCESSING_FRAME` |

Signatures (`linuxtrack.h`):

```c
linuxtrack_state_type linuxtrack_init(const char *cust_section);
linuxtrack_state_type linuxtrack_shutdown(void);
linuxtrack_state_type linuxtrack_suspend(void);
linuxtrack_state_type linuxtrack_wakeup(void);
linuxtrack_state_type linuxtrack_recenter(void);
const char *linuxtrack_explain(linuxtrack_state_type err);
linuxtrack_state_type linuxtrack_get_tracking_state(void);
int linuxtrack_get_pose(float *heading, float *pitch, float *roll,
                        float *tx, float *ty, float *tz, uint32_t *counter);
int linuxtrack_get_pose_full(linuxtrack_pose_t *pose, float blobs[],
                             int num_blobs, int *blobs_read);
int linuxtrack_get_abs_pose(float *heading, float *pitch, float *roll,
                            float *tx, float *ty, float *tz, uint32_t *counter);
linuxtrack_state_type linuxtrack_request_frames(void);
int linuxtrack_get_frame(int *req_width, int *req_height,
                         size_t buf_size, uint8_t *buffer);
linuxtrack_state_type linuxtrack_notification_on(void);
int linuxtrack_get_notify_pipe(void);
int linuxtrack_wait(int timeout);
```

### 3.2 Internal `ltr_*` ABI (`src/liblt.sym`, implemented in `src/ltlib.c`)

This is the library the game actually dlopens. The file exports exactly these names:

`ltr_init ltr_shutdown ltr_suspend ltr_wakeup ltr_recenter ltr_get_pose ltr_get_pose_full ltr_get_tracking_state ltr_log_message ltr_explain ltr_get_abs_pose ltr_request_frames ltr_get_frame ltr_notification_on ltr_get_notify_pipe ltr_wait`

Signatures are the same as the public API with `linuxtrack_` replaced by `ltr_`. Two differences: `ltr_init` returns `ltr_get_tracking_state()` on success, or `INITIALIZING` on failure. `ltr_log_message(const char *fmt, ...)` is also exported but is not in the wrapper's list.

### 3.3 Byte layouts (x86_64 SysV, all members 4-byte aligned, computed by hand; **UNVERIFIED by compiling**)

**`linuxtrack_pose_t`** (`linuxtrack.h`), `sizeof` = 64, `alignof` = 4:

| Offset | Type | Field | Meaning (from code) |
|-------:|------|-------|---------------------|
| 0 | float | pitch | degrees (postprocess uses `/180*M_PI`, `tracking.c`) |
| 4 | float | yaw | degrees |
| 8 | float | roll | degrees |
| 12 | float | tx | "displacement" units (see §5) |
| 16 | float | ty | |
| 20 | float | tz | |
| 24 | u32 | counter | frame counter |
| 28 | u32 | resolution_x | camera width |
| 32 | u32 | resolution_y | camera height |
| 36 | float | raw_pitch | unfiltered |
| 40 | float | raw_yaw | |
| 44 | float | raw_roll | |
| 48 | float | raw_tx | |
| 52 | float | raw_ty | |
| 56 | float | raw_tz | |
| 60 | u8 | status | 0 = normal |
| 61-63 | | padding | |

**`linuxtrack_abs_pose_t`** (`ltlib.h`), `sizeof` = 24: six floats `abs_yaw, abs_pitch, abs_roll, abs_tx, abs_ty, abs_tz` at offsets 0,4,...,20.

**`linuxtrack_full_pose_t`** (`ltlib.h`), `sizeof` = 308:

| Offset | Size | Field |
|-------:|-----:|-------|
| 0 | 64 | prev_pose (`linuxtrack_pose_t`) |
| 64 | 64 | pose |
| 128 | 24 | prev_abs_pose |
| 152 | 24 | abs_pose |
| 176 | 4 | blobs (u32) |
| 180 | 120 | blob_list `float[MAX_BLOBS(10) * BLOB_ELEMENTS(3)]` (x, y, score per blob) |
| 300 | 4 | timestamp (int, µs, monotonic, wraps every 1024 s) |
| 304 | 4 | prev_timestamp |

**`struct ltr_comm`** (`ltlib.h`), the shared-memory control block, `sizeof` = 316:
- `uint8 cmd` @0 (`RUN_CMD=0, PAUSE_CMD=1, STOP_CMD=2, FRAMES_CMD=3, NOP_CMD=4`), `uint8 recenter` @1, `uint8 notify` @2, `int8 state` @3, `linuxtrack_full_pose_t full_pose` @4..311, `uint8 dead_man_button` @312, `uint8 preparing_start` @313.

The shm file is `mkstemp("/tmp/ltr_mmapXXXXXX")` (`ipc_utils.c` `mmapped_file_name`, `ltr_int_mmap_file_exclusive`). Its size is `sizeof(struct mmap_s)` for the control block. Locking is `lockf(F_LOCK)` on the file descriptor (`ipc_utils.c` `ltr_int_lockSemaphore`). The **server** `ltr_server1` (forked by `ltr_init`, path = `PREFIX + "/ltr_server1"`, `ltlib.c` `ltr_int_init_helper`) writes this block. The client only reads it.

### 3.4 Pose semantics that a shim must reproduce

From `ltlib.c` `ltr_get_pose`:
- `heading = pose.yaw`, `pitch`, `roll`, `tx`, `ty`, `tz` from the extrapolated pose. `counter` in/out; the function returns **1 if the counter changed** (new data), else 0.
- `ltr_get_abs_pose` is the same but uses `abs_*` fields.
- If `state < LINUXTRACK_OK` (i.e. not running), all outputs are zeroed and the return is 0.
- Extrapolation (`ltlib.c` `ltr_int_extrapolation_factor`): linear up to 3× the frame interval, then asymptotic. Shims may skip this.

**Units and signs:** the angles are in degrees (`tracking.c` uses `pitch/180*M_PI`). The sign convention is **not** documented in `linuxtrack.h`. The code comments say "yaw to the left, roll to the left" only for the FreeTrack output. For linuxtrack itself the sign is **UNVERIFIED**; calibrate on hardware. Translation units are not documented either; config limits such as `Xtranslation-left-limit = 300` in `linuxtrack1.conf` suggest an arbitrary scale, **UNVERIFIED**.

## 4. What the shim must export (minimum for a drop-in)

Export at least these from `liblinuxtrack.so.0` (matching `liblt.sym`):

```
ltr_init ltr_shutdown ltr_suspend ltr_wakeup ltr_recenter
ltr_get_pose ltr_get_pose_full ltr_get_tracking_state ltr_get_abs_pose
```

Plus `ltr_explain` and `ltr_get_notify_pipe` / `ltr_wait` if you want full coverage. If any of the nine mandatory ones is missing, the wrapper returns `err_SYMBOL_LOOKUP` before the game can use anything.

The shim does **not** need `ltr_server1`, camera capture, or the shm file. `ltr_init` may simply start a thread that reads from rustytrack's IPC or from a POSIX shm written by `rustytrack-d`. Keep `ltr_get_pose` allocation-free (PLAN §7).

## 5. Recommended approach for the rustytrack `liblinuxtrack.so.0` shim

1. Crate `shims/liblinuxtrack/`, `crate-type = ["cdylib"]`, output `liblinuxtrack.so.0` (set SONAME via linker arg `-Wl,-soname,liblinuxtrack.so.0`). Export only the `ltr_*` names above, `#[no_mangle] extern "C"`, using a version script to hide internals.
2. Mirror the exact `#[repr(C)]` layouts from §3.3 with compile-time `size_of` asserts (64 / 24 / 308 / 316).
3. Pose source: a POSIX shm file or a Unix socket fed by `rustytrack-d`. Use a seqlock or the same `lockf` approach so reads never block the game.
4. Install location: pick one of
   - `LINUXTRACK_LIBS` (only works if the game's launch environment carries it), or
   - `/usr/lib/linuxtrack/`-style paths that match `lib_locations[]` under `/lib/...`, together with `Prefix = "/usr"` in `~/.config/linuxtrack/linuxtrack1.conf`. Write this config from the installer.
5. Recentering: `ltr_recenter` sets a flag the daemon consumes.
6. Verify: `linuxtrack_hello_world.c` (shipped under `src/`) is a ready test client. Build it against our shim, not the original.

## 6. Forum and community evidence

- War Thunder forum RFI (2024-04-07), "Does native Linux build expose TrackIR support?": https://forum.warthunder.com/t/rfi-does-native-linux-build-expose-trackir-support/95689. The poster says the Windows client uses DLLs and memory mapping (NPClient/FreeTrack), that a Proton opentrack bridge works, and that **"it's unlikely the Linux binary even has any references to TrackIR or the Windows specific way of checking for it/loading the necessary DLL"**. Treat this as a hypothesis, not proof.
- uglyDwarf/linuxtrack issue #116, "does linuxtrack work with war thunder?" (2016-06-22, still open): https://github.com/uglyDwarf/linuxtrack/issues/116. The page was retrieved but the body was not readable in my fetch. **UNVERIFIED content.**
- opentrack issue #819, "War Thunder on Linux" (2018, closed, support label): https://github.com/opentrack/opentrack/issues/819. Body not readable in my fetch. **UNVERIFIED.**
- Third-party fork `fwfa123/linuxtrackx-ir` (MIT) README lists War Thunder under "Native Linux Games" for its linuxtrack server. This is a claim by the fork, not a War Thunder test. **UNVERIFIED.**
- The opentrack maintainer's 2018 position (as quoted in the RFI) was that there are no UNIX FreeTrack consumers. That matches the absence of a native Linux FreeTrack output.

## 7. Verification plan (before building the shim further)

1. Confirm whether the WT native client dlopens anything: `strings` / `ldd` / `strace -f -e trace=openat,open,access` on the installed `wt` binaries. Look for `liblinuxtrack`, `linuxtrack1.conf`, `LINUXTRACK_LIBS`, `ltr_init`, `linuxtrack_init`. Do this on the user's machine; I did not have the game installed.
2. If `strace` shows no lookup, WT native does **not** use liblinuxtrack. Then the Linux path must be Proton (`wine-bridge.md`) or UDP/virtual joystick.
3. If it does, run the shim with `LINUXTRACK_LIBS=/path/to/shim.so.0` set, and check `/tmp/linuxtrack.logXXXXXX` for the wrapper's `Trying to load ... Loaded OK` lines.

## 8. Risks

- **High:** WT native Linux may not use liblinuxtrack at all (see §6). The PLAN.md claim is currently an assumption.
- **Medium:** The game might embed a different loader or pin a different `ltr_*` ABI version. Only the headers and `liblt.sym` here are verified.
- **Medium:** Sign conventions and translation units are undocumented. Calibrate against the linuxtrack `tracking.c` output on hardware.
- **Low:** `/tmp` file-based IPC and `lockf` semantics are Linux-specific; they are not needed by the shim.
