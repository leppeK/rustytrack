# rt-install

Discovers games on the host and installs rustytrack's game bridges into them.
Library crate; no UI. Linux is the target. The crate compiles on Windows, and
the Linux-only parts are behind `cfg` gates that return `Error::Unsupported`.

## What it does

### 1. Game discovery

`discover(home)` (or `discover_default()`, which uses `$HOME`) returns
`Vec<Game { name, source, prefix, install_dir, kind }>`.

| Source | Where it looks | Result |
|--------|----------------|--------|
| Steam | `~/.local/share/Steam`, `~/.steam/steam`, `~/.var/app/com.valvesoftware.Steam/.local/share/Steam`. Every library in `steamapps/libraryfolders.vdf` (new and old format). | `appmanifest_<appid>.acf` gives name and install dir. `steamapps/compatdata/<appid>/pfx` gives the prefix, and `kind = Proton`. Without a prefix, `kind = Native`. |
| Lutris | `~/.local/share/lutris/games/*.yml` | `name` and `game: prefix:`. The sqlite DB is not read. Games without a prefix are skipped. |
| Heroic | `~/.config/heroic/GamesConfig/*.json` | `winePrefix` per app. |
| Native War Thunder | Steam appid 236390 with `linux64/aces`, or `~/WarThunder` / `~/.local/share/WarThunder` with a `launcher` or `linux64/aces` | `source = Native`, `kind = Native`. |

Duplicate Steam roots and libraries (for example `~/.steam/steam` as a symlink)
are deduplicated by canonical path. Malformed entries are skipped.

### 2. Prefix installer

`install_into_prefix(prefix, &Artifacts, shm_path)` and
`uninstall_from_prefix(prefix)` (and `*_forced` variants that take a `force`
flag).

Install:
- Copies `NPClient64.dll`, `NPClient.dll`, `FreeTrackClient64.dll`,
  `FreeTrackClient.dll` and `rustytrack-ft-bridge.exe` into
  `<prefix>/drive_c/Program Files/rustytrack/`.
- Writes `rustytrack-shm.txt` in that directory. It holds the Windows path of
  the pose file, converted from `/a/b` to `Z:\a\b`.
- Sets `Path` = `C:\Program Files\rustytrack\` under
  `Software\NaturalPoint\NATURALPOINT\NPClient Location` and
  `Software\Freetrack\FreeTrackClient` in `user.reg`.
- Saves the original `user.reg` to `user.reg.rustytrack.bak` the first time only.
- Writes `user.reg` atomically, and only if the content changed.

Uninstall removes only `Path` values that still equal rustytrack's directory,
and deletes the installed files. Installing and then uninstalling gives back
the original `user.reg` byte for byte.

**Wineserver guard:** install and uninstall refuse to run while a `wineserver`
process has `WINEPREFIX` set to this prefix. A running server overwrites
`user.reg`. Pass `force` to override. The check reads `/proc` and is Linux only.

`reg` is the Wine text-registry editor. It edits one value and leaves all
other bytes alone. It escapes `\` and `"`, creates keys with a
`[Key] <unix secs>` header, and removes a key it left empty.

### 3. Native linuxtrack install

`install_native_linuxtrack(home, &liblinuxtrack)` (Linux only):
- Copies the shim to `~/.local/lib/rustytrack/liblinuxtrack.so.0`.
- Symlinks it at `~/.local/lib/linuxtrack/liblinuxtrack.so.0`.
- Sets `Prefix = "~/.local/share"` in `[Global]` of
  `~/.config/linuxtrack/linuxtrack1.conf`. Other keys are untouched. The
  original file is saved to `linuxtrack1.conf.rustytrack.bak`.

Why the symlink and the `Prefix` value: linuxtrack's loader looks for
`<Prefix>/../lib/linuxtrack/liblinuxtrack.so.0` (`docs/research/linuxtrack-war-thunder.md`
§2.1). The spec path `~/.local/lib/rustytrack/` cannot be reached from `Prefix`
alone, so the symlink bridges the two. This is a deviation from the requested
layout. The returned launch option does not depend on it.

`uninstall_native_linuxtrack(home)` removes the shim and symlink and restores
the previous `Prefix` value from the backup, or removes the key.

### 4. Steam launch options

These are strings. They are never written to Steam's files, because Steam
rewrites `localconfig.vdf` on exit. Paste them into Properties → Launch Options.

- `launch::proton_bridge(prefix)`: for Proton games that use the FreeTrack/NPClient
  bridge. The string is `sh -c '<script>' rustytrack %command%`. The script takes
  the Proton script path from `$1`, finds Proton's `wine` (`files/bin/wine`,
  or `dist/bin/wine` on older Proton), starts `rustytrack-ft-bridge.exe` in the
  same prefix in the background, then `exec`s the game command. The bridge uses
  the game's wineserver, so it exits with the game.
- `launch::native_linuxtrack(library)`: `LINUXTRACK_LIBS='<path>' %command%`,
  for native Linux War Thunder. The loader tries this path first.

**Status:** the Proton option is untested. Proton's layout and the wineserver
interaction have to be verified on a real Steam install (see
`docs/research/wine-bridge.md` §4).

## Modules

| Module | Contents |
|--------|----------|
| `vdf` | KeyValues parser (`libraryfolders.vdf`, `appmanifest_*.acf`) |
| `discover` | Steam, Lutris, Heroic and native War Thunder walkers; parsers |
| `reg` | Wine `user.reg` text editor |
| `prefix` | Prefix install / uninstall, wineserver guard |
| `native` | Native linuxtrack install, INI editor for `linuxtrack1.conf` |
| `launch` | Launch-option strings |

## Tests

`cargo test -p rt-install` runs 36 unit tests, all with tempdir fixtures and no
hardware. Coverage:
- VDF: nested blocks, comments, escapes, bare tokens, malformed input.
- Steam: library folders (both formats), app manifests, a full fixture home
  with Steam, Lutris, Heroic, native War Thunder, and root deduplication.
- Lutris and Heroic parsers, including quoting.
- Registry: insert, update, idempotence, untouched content, prefix-key
  non-matching, remove restores the original bytes, key kept when other values
  remain.
- Prefix: install and uninstall round trip, backup, idempotent reinstall,
  foreign `Path` values left alone, rejection of non-prefixes, environ matching.
- Native: INI set/get/remove, install/uninstall round trip, config creation.
- Launch options: quoting and string contents.

## Known limits

- An empty `[Key]` that existed before install is removed on uninstall.
  Nothing marks which keys rustytrack created.
- The Proton launch option is not verified on a real Steam install.
- `wine_prefix_in_use` checks `WINEPREFIX` in `/proc/*/environ` of
  `wineserver` processes. It may miss a server that does not set `WINEPREFIX`.
- Windows cross-compilation was not checked, because the Windows target is not
  installed in this environment. The non-Unix paths were reviewed by hand.
- The artifacts are only copied. Nothing here builds the DLLs or the bridge exe.
