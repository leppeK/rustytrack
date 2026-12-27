# rt-npclient

TrackIR (`NPClient`) and FreeTrack support for Windows games, native or under
Wine/Proton, fed by the rustytrack pose file (`rt-shm`).

## Build (NixOS)

```sh
crates/rt-npclient/build-windows.sh
```

Output in `target/win/dist/`: `NPClient.dll`, `NPClient64.dll`,
`FreeTrackClient.dll`, `FreeTrackClient64.dll` (the same library per
architecture, exporting both APIs) and `rustytrack-ft-bridge.exe` (64-bit).

The script uses rustup with the `x86_64-pc-windows-gnu` and
`i686-pc-windows-gnu` targets, nixpkgs' mingw compilers, and statically links
pthreads/mcfgthread so no MinGW DLLs need shipping. For a plain `cargo build`,
the script's environment variables are equivalent to this `.cargo/config.toml`
(library search paths still have to be supplied):

```toml
[target.x86_64-pc-windows-gnu]
linker = "x86_64-w64-mingw32-gcc"
[target.i686-pc-windows-gnu]
linker = "i686-w64-mingw32-gcc"
```

End-to-end test under Wine (after building): `crates/rt-npclient/wine-test.sh`.

## Install

Point the game at the directory holding the DLLs (trailing slash, forward
slashes), in the Windows registry or inside the Wine prefix:

| Key (`HKCU`) | Value `Path` |
|---|---|
| `Software\NaturalPoint\NATURALPOINT\NPClient Location` | DLL directory |
| `Software\Freetrack\FreeTrackClient` | DLL directory |

The pose file is found through, in order:

1. `RUSTYTRACK_SHM` (a Unix path is mapped to Wine's `Z:` drive);
2. `rustytrack-shm.txt` next to the DLL or bridge exe, containing one path;
3. `%LOCALAPPDATA%\rustytrack\pose.shm`.

Under Wine, (3) is inside the prefix, so the installer must use (1) or (2).

## Bridge

For games that read `FT_SharedMem` without loading a client DLL:

```
rustytrack-ft-bridge.exe [--wait-pid <windows pid>]
```

It must run in the same wineserver session as the game.

## Limitations

- `NP_GetSignature` returns empty strings, and packets are never encrypted.
  The genuine signature strings and per-game keys are NaturalPoint's and are
  not included, so games that require them will not work with this DLL.
- `NP_ReCenter` does nothing; centre through the rustytrack daemon.
