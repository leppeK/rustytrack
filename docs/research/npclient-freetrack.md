# NPClient(64).dll and FreeTrack shared memory: TrackIR / FreeTrack protocols

Status: research, Phase 2. Sources are opentrack `master` (`contrib/npclient/npclient.c`, `freetrackclient/fttypes.h`, `freetrackclient/freetrackclient.c`, `proto-wine/*`), fetched 2026-12-27. **UNVERIFIED** marks anything I could not confirm from a primary source.

## TL;DR

- Games talk to TrackIR through `NPClient(64).dll` (exports `NP_*`), and to FreeTrack through `FreeTrackClient(64).dll` (exports `FT*`) or by reading the shared memory directly.
- The shared memory names are `FT_SharedMem` (file mapping, 108 bytes, `FTHeap`) and mutex `FT_Mutext` (sic). The data is written by the tracker, read by the game DLL. The data is `FTData` in radians (yaw/pitch/roll) and tracker units (x/y/z).
- NPClient's `NP_GetData` converts the same shared memory to a 68-byte `tir_data_t` with angles scaled to ±16383 (±π rad). It is the TrackIR-style result. Encryption is optional and driven by a table in the shared memory.
- Games find the DLL through a registry value `HKCU\Software\NaturalPoint\NATURALPOINT\NPClient Location` / `Path` (opentrack writes it; `proto-wine/opentrack-wrapper-wine-windows.cxx`). FreeTrack uses `HKCU\Software\Freetrack\FreeTrackClient` / `Path`.
- Copying NaturalPoint's `NP_GetSignature` strings is **not** recommended (see §6).

## 1. Sources and URLs

| Item | URL (raw, opentrack `master`) |
|------|-------------------------------|
| NPClient DLL implementation (exports, `FT_SharedMem` mapping, `tir_data_t`, scaling) | https://raw.githubusercontent.com/opentrack/opentrack/master/contrib/npclient/npclient.c |
| FreeTrack shared-memory struct (`FTData`, `FTHeap`, names) | https://raw.githubusercontent.com/opentrack/opentrack/master/freetrackclient/fttypes.h |
| FreeTrack client DLL (`FTGetData`, mapping + mutex) | https://raw.githubusercontent.com/opentrack/opentrack/master/freetrackclient/freetrackclient.c |
| Wine side: which DLL path is written to the registry, which shm is copied to `FT_SharedMem` | https://raw.githubusercontent.com/opentrack/opentrack/master/proto-wine/opentrack-wrapper-wine-main.cxx, `proto-wine/opentrack-wrapper-wine-windows.cxx` |
| Wine shm struct (`WineSHM`) | https://raw.githubusercontent.com/opentrack/opentrack/master/proto-wine/wine-shm.h |

The opentrack paths for FreeTrack and NPClient are `freetrackclient/` and `contrib/npclient/`. The earlier guess `proto-ft/` is the **Qt output UI** (`proto-ft/ftnoir_protocol_ft.cpp`), not the DLL.

## 2. FreeTrack shared memory (`FT_SharedMem`)

Source: `freetrackclient/fttypes.h` lines (struct `FTData__` / `FTHeap__`).

Constants (`fttypes.h`):
```c
#define FREETRACK_HEAP "FT_SharedMem"
#define FREETRACK_MUTEX "FT_Mutext"
```

### 2.1 `FTData` (92 bytes, all 4-byte members, no padding)

| Offset | Type | Field | Notes |
|-------:|------|-------|-------|
| 0 | u32 | DataID | incremented by writer; the client resets to 0 if > 2^29 (`freetrackclient.c` `FTGetData`) |
| 4 | i32 | CamWidth | |
| 8 | i32 | CamHeight | |
| 12 | f32 | Yaw | virtual pose, positive = left (comment in fttypes.h) |
| 16 | f32 | Pitch | positive = up |
| 20 | f32 | Roll | positive = left |
| 24 | f32 | X | |
| 28 | f32 | Y | |
| 32 | f32 | Z | |
| 36 | f32 | RawYaw | unsmoothed |
| 40 | f32 | RawPitch | |
| 44 | f32 | RawRoll | |
| 48 | f32 | RawX | |
| 52 | f32 | RawY | |
| 56 | f32 | RawZ | |
| 60 | f32 | X1 | blob points, sorted by Y, origin top-left |
| 64 | f32 | Y1 | |
| 68 | f32 | X2 | |
| 72 | f32 | Y2 | |
| 76 | f32 | X3 | |
| 80 | f32 | Y3 | |
| 84 | f32 | X4 | |
| 88 | f32 | Y4 | |

Total 92 bytes (`sizeof(FTData)`).

### 2.2 `FTHeap` (108 bytes)

| Offset | Type | Field |
|-------:|------|-------|
| 0 | FTData | data (92 bytes) |
| 92 | i32 | GameID |
| 96 | u8[8] | table (union with `i32 table_ints[2]`) |
| 104 | i32 | GameID2 |

`sizeof(FTHeap)` = 108. The mapping size used by the DLL is `sizeof(FTHeap)` (`freetrackclient.c` line creating `CreateFileMappingA`, and `npclient.c` `FTCreateMapping`).

### 2.3 Who writes and who reads

- **FreeTrackClient** (`freetrackclient/freetrackclient.c`): `FT_EXPORT(BOOL) FTGetData(FTData* data)` opens `CreateFileMappingA(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, sizeof(FTHeap), "FT_SharedMem")`, maps it, takes `FT_Mutext` (wait 16 ms), and `memcpy`s `FTData` out. If `DataID > 2^29` it resets it to 0. Other exports: `FTReportID(int)`, `FTReportName(int)`, `FTGetDllVersion()` returns `"1.0.0.0"`, `FTProvider()` returns `"FreeTrack"`. Exports on 32-bit MSVC use `__stdcall` with `_FTGetData@4` decoration.
- **NPClient** (`contrib/npclient/npclient.c`, `FTCreateMapping`/`FTDestroyMapping`): creates the same `FT_SharedMem` mapping (`sizeof(FTMemMap)` = 108 bytes, identical layout) and mutex `FT_Mutext`, and reads from it in `NP_GetData`.
- **opentrack writer (wine case)** (`proto-wine/opentrack-wrapper-wine-main.cxx`, `main()`): `ShmWine lck_wine("FT_SharedMem", "FT_Mutext", sizeof(FTHeap))`. Loop body (runs every 4 ms via `Sleep(4)`):
  ```
  data->Yaw   = -shm_posix->data[Yaw];
  data->Pitch = -shm_posix->data[Pitch];
  data->Roll  =  shm_posix->data[Roll];
  data->X     =  shm_posix->data[TX];
  data->Y     =  shm_posix->data[TY];
  data->Z     =  shm_posix->data[TZ];
  data->DataID++;
  data->CamWidth = 250;  data->CamHeight = 100;
  shm_wine->GameID2 = shm_posix->gameid2;
  shm_posix->gameid = shm_wine->GameID;
  for (i in 0..7) shm_wine->table[i] = shm_posix->table[i];
  ```
  Enum `Axis { TX=0, TY, TZ, Yaw, Pitch, Roll }` (same file). `WineSHM.data` order is therefore `[TX,TY,TZ,Yaw,Pitch,Roll]`.

### 2.4 Units written by opentrack (wine path)

From `proto-wine/ftnoir_protocol_wine.cpp` `wine::pose()`:
- angles: `shm->data[3..5] = headpose[3..5] * π / 180` (degrees → radians).
- translations: `shm->data[0..2] = headpose[0..2] * 10`.

So FreeTrack `Yaw/Pitch/Roll` are **radians**, and `X/Y/Z` are opentrack translation ×10 (opentrack's internal unit is not stated in the file, so the physical unit is **UNVERIFIED**; PLAN.md says centimetres). Signs: FreeTrack yaw/pitch are negated relative to opentrack's internal convention (the wrapper negates them), roll is not.

## 3. Wine-side shm the wrapper reads (`WineSHM`)

Source: `proto-wine/wine-shm.h`.

Names:
```c
#define WINE_SHM_NAME "facetracknoir-wine-shm"
#define WINE_MTX_NAME "facetracknoir-wine-mtx"
```

Struct:
```c
struct WineSHM {
    double data[6];     // 0..47 : TX,TY,TZ,Yaw,Pitch,Roll
    int gameid, gameid2; // 48, 52
    unsigned char table[8]; // 56..63
    bool stop;          // 64
};
```
Layout: `data` @0 (48 bytes), `gameid` @48, `gameid2` @52, `table` @56 (8 bytes), `stop` @64 (1 byte), then tail padding to 8-byte alignment. `sizeof` = **72** (computed by hand; **UNVERIFIED by compile**; the struct has a `double` so alignment is 8).

On POSIX the wrapper maps this with `shm_open`. `proto-wine/wine.cpp` (`wine::~wine()`) contains `shm_unlink("/" WINE_SHM_NAME)` (commented out), which suggests the POSIX name is `"/facetracknoir-wine-shm"`. `compat/shm.cpp` was not fetched, so **UNVERIFIED**. The mutex is `"facetracknoir-wine-mtx"`.

## 4. How the game finds the DLL: registry

The DLL search goes through the registry. opentrack writes these keys **inside the Wine prefix** from the Windows wrapper (`opentrack-wrapper-wine-windows.cxx`, `write_path`):

| Key (HKCU) | Value | Type | Written by |
|-----------|-------|------|-----------|
| `Software\NaturalPoint\NATURALPOINT\NPClient Location` | `Path` | REG_SZ | `write_path(..., use_npclient)` |
| `Software\Freetrack\FreeTrackClient` | `Path` | REG_SZ | `write_path(..., use_freetrack)` |

The value is `GetCurrentDirectoryA()` with `\` → `/`, plus a trailing `/` and `OPENTRACK_LIBRARY_PATH`. If the proto is not selected, the value is written as the empty string (`if (!path) dir[0] = '\0';`). Selection values from `OTR_WINE_PROTO`: `1` = FreeTrack, `2` = NPClient, `3` = both (`create_registry_key`).

The registry check happens as a path lookup by the game. opentrack issue #1898 (https://github.com/opentrack/opentrack/issues/1898, comment by sthalik, 2024-07-22) confirms the TrackIR key points games to `NPClient64.dll`. The Proton sandbox bug there is about bwrap path visibility (see `wine-bridge.md`).

Inside the prefix, `HKCU` lives in `<prefix>/user.reg` (Wine's text registry). **UNVERIFIED** exact formatting here; the general format is `[Software\\NaturalPoint\\NATURALPOINT\\NPClient Location] <timestamp>` followed by `"Path"="Z:/..."` lines. Write it through `RegSetValueEx` from a helper, or with `wine reg add`, rather than editing the file by hand.

## 5. NP functions and signatures (NPClient)

All exports use `NP_DECLSPEC __declspec(dllexport)` and `NP_EXPORT(t) t NP_DECLSPEC __stdcall` (`npclient.c` lines 55-56). The 64-bit build ignores `__stdcall`. The source has no `.def` file; the names are exported as-is.

Types (`npclient.c`):

```c
typedef struct tir_data {        // sizeof 68
    short    status;             // @0
    short    frame;              // @2
    unsigned cksum;              // @4
    float    roll, pitch, yaw;   // @8, @12, @16
    float    tx, ty, tz;         // @20, @24, @28
    float    padding[9];         // @32 .. @67
} tir_data_t;

typedef struct tir_signature {   // sizeof 400
    char DllSignature[200];      // @0
    char AppSignature[200];      // @200
} tir_signature_t;
```

`tir_data_t` size 68 is computed by hand; **UNVERIFIED by compile**.

| Export | Signature (from `npclient.c`) | Behaviour in opentrack |
|--------|-------------------------------|------------------------|
| `NP_GetData` | `int NP_GetData(tir_data_t *data)` | Main data call. Returns `NPCLIENT_STATUS_OK (0)` or `NPCLIENT_STATUS_DISABLED (1)`; `status` field is written as the same value (non-zero pose ⇒ 0). Sets `frame` (incremented per call) and `cksum` (`cksum()` over the struct with `cksum=0`). If `bEncryption` is set, the struct is XORed with `table` by `enhance()` after the checksum. |
| `NP_GetSignature` | `int NP_GetSignature(tir_signature_t *sig)` | Fills two 200-byte strings (XOR-obfuscated in the source). See §6. |
| `NP_QueryVersion` | `int NP_QueryVersion(unsigned short *version)` | `*version = 0x0500` (i.e. 5.0). |
| `NP_RegisterProgramProfileID` | `int NP_RegisterProgramProfileID(unsigned short id)` | Writes `pMemData->GameId = id` into `FT_SharedMem`. |
| `NP_RegisterWindowHandle` | `int NP_RegisterWindowHandle(HWND hwnd)` | No-op, returns 0. |
| `NP_UnregisterWindowHandle` | `int NP_UnregisterWindowHandle(void)` | No-op. |
| `NP_RequestData` | `int NP_RequestData(unsigned short req)` | No-op. |
| `NP_StartDataTransmission` | `int NP_StartDataTransmission(void)` | No-op, returns 0. |
| `NP_StopDataTransmission` | `int NP_StopDataTransmission(void)` | No-op. |
| `NP_StartCursor` / `NP_StopCursor` | `int (void)` | No-op. |
| `NP_ReCenter` | `int NP_ReCenter(void)` | No-op. |
| `NP_SetParameter` | `int NP_SetParameter(int arg0, int arg1)` | No-op. |
| `NP_GetParameter` | `int NP_GetParameter(int arg0, int arg1)` | Returns 0. |
| `NPPriv_ClientNotify`, `NPPriv_GetLastError`, `NPPriv_SetData`, `NPPriv_SetLastError`, `NPPriv_SetParameter`, `NPPriv_SetSignature`, `NPPriv_SetVersion` | `int (void)` | Stubs (`/* @stub in .spec */`). |

Missing from the opentrack export list: a `NP_GetRaw...` or `NP_Halt` variant; **UNVERIFIED** whether the original NaturalPoint DLL exports more names than opentrack.

### 5.1 Data scaling in `NP_GetData` (opentrack)

From `npclient.c` `NP_GetData` (`NP_AXIS_MAX = 16383`):
```c
y = pMemData->data.Yaw   * 16383 / M_PI;   // rad -> ±16383 for ±π
p = pMemData->data.Pitch * 16383 / M_PI;
r = pMemData->data.Roll  * 16383 / M_PI;
tx = pMemData->data.X * 16383 / 500.;      // ±500 -> ±16383
ty = pMemData->data.Y * 16383 / 500.;
tz = pMemData->data.Z * 16383 / 500.;
data->yaw = clamp(y, -16383, 16383); // likewise pitch, roll, tx, ty, tz
```
So the **angle axis** is ±16383 for ±180° (π rad), and the translation axis is ±16383 for ±500 FreeTrack units. The sign convention carried through is `yaw = +FT.Yaw` (FreeTrack positive = left).

**Encryption** (`npclient.c` `NP_GetData`): if `pMemData->GameId == pMemData->GameId2` the first time, `table[0..7]` is copied from `FTHeap.table`. If any entry is non-zero, `bEncryption` is set and `enhance(data, 68, table, 8)` is applied after `cksum`. The `enhance()` and `cksum()` helper bodies are in the truncated part of the file; **UNVERIFIED** details beyond the names.

The wine wrapper copies the table from the Linux side (`shm_wine->table[i] = shm_posix->table[i]`), so a non-zero table is what opentrack's per-game encryption depends on (see §6).

## 6. Game-ID and encryption table: what it is

- `GameId` is the profile ID the game writes with `NP_RegisterProgramProfileID`. The Linux wrapper reads `shm_posix->gameid`, converts it via `getGameData(shm->gameid, shm->table, gamename)` (in `ftnoir_protocol_wine.cpp`), and writes the matching `table` back to `FTHeap.table`.
- The lookup data comes from `game_data.c` in linuxtrack (`get_game_data`) and from opentrack's `contrib/` game table. The table is RC4-encrypted (`game_data.c` `secret_key` starts with the bytes `0x0e 0x9a 0x63 0x71 0x05` = MD5 prefix of "NaturalPoint"; `rc4()`). **The key material is NaturalPoint's**; do not copy it into rustytrack. Use the game-id table only as data if it is licensed.
- `NP_GetSignature` (`npclient.c`) returns two 200-byte strings built from `part1_1/part1_2/part2_1/part2_2` (XOR-combined byte arrays). They are the NaturalPoint "DllSignature" / "AppSignature" that games may check. **Do not reproduce these bytes in rustytrack.** Whether any game verifies them is **UNVERIFIED**; for our DLL, return a clean-room signature or an empty string and test the game.

Practical implication for rustytrack: we do not need encryption to work with games that do not enable it (`table` all zero ⇒ `bEncryption = false`). Start with `table = 0`.

## 7. Recommended rustytrack output design (FreeTrack + NPClient)

1. Our Windows shims (`shims/npclient/`, Rust cdylib, `x86_64-pc-windows-gnu`/`i686-pc-windows-gnu`) export the same names and signatures as §5 and §2.
2. Data path inside the prefix:
   - Option A (opentrack's model): the DLL maps `FT_SharedMem` (named mapping). Only works if Wine's named mapping is visible across the game process and our writer (see `wine-bridge.md` §4 — **UNVERIFIED** across separate wineservers).
   - Option B (recommended): a file-backed mapping (`CreateFileMappingA` on a real file path, e.g. `Z:\home\<user>\.local\share\rustytrack\ft.dat`). Wine backs file mappings with a host `mmap`, which is coherent across processes. Write the 108-byte `FTHeap` layout from §2.2 there. **UNVERIFIED** in Proton.
3. Keep the same struct sizes (92 / 108 / 68) and units (radians; FT translation units), and NPClient scaling (§5.1).
4. Registry: write `HKCU\Software\NaturalPoint\NATURALPOINT\NPClient Location` / `Path` and `HKCU\Software\Freetrack\FreeTrackClient` / `Path` from the installer (a Windows helper, or `wine reg add`). The value must be a path the **game's** sandbox can reach (§6 of wine-bridge).
5. Do not ship NaturalPoint's signature data. Return an empty signature and verify on Windows native WT that it still loads.

## 8. Risks

- **High:** WT's NPClient usage (which exports it calls, whether it checks `NP_GetSignature`, `QueryVersion`, `table`) is **UNVERIFIED**. Test with a Windows WT install.
- **Medium:** Named-mapping visibility across Proton processes (opentrack issue #1442 comment, 2026-09-13: "a second, independent wineserver ... nothing written by the bridge is ever visible"). Mitigate with the file-backed mapping (§7 option B).
- **Medium:** Sign and unit conventions must match what the game expects; only the opentrack wrapper is verified, not War Thunder.
- **Low:** EAC. The forum claims the NPClient/FreeTrack DLLs are whitelisted by EAC (https://forum.warthunder.com/t/rfi-does-native-linux-build-expose-trackir-support/95689, unverified). Keep the shim's behaviour identical to the documented layouts.
