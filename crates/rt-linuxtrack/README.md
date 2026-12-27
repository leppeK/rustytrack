# rt-linuxtrack

A drop-in replacement for [linuxtrack](https://github.com/uglyDwarf/linuxtrack)'s
client library. Games and plugins that support linuxtrack get their pose from
rustytrack's shared pose file. No `ltr_server1` or linuxtrack install is needed.

**Whether native Linux War Thunder loads linuxtrack at all is unverified** (see
`docs/research/linuxtrack-war-thunder.md`). Check it as described below.

## How games find the library

The `linuxtrack_*` API that games use is a small wrapper
([`linuxtrack.c`](https://github.com/uglyDwarf/linuxtrack/blob/master/src/linuxtrack.c))
compiled *into* the game. It loads `liblinuxtrack.so.0` and looks up the
`ltr_*` functions. It tries, in order:

1. each **file** in `$LINUXTRACK_LIBS` (colon-separated);
2. `<Prefix>/../lib/linuxtrack/liblinuxtrack.so.0` (and a few variants), with
   `Prefix` read from `~/.config/linuxtrack/linuxtrack1.conf`.

This library exports both `ltr_*` and `linuxtrack_*`, so it also works for a
program that links or `dlopen`s `liblinuxtrack.so.0` and calls the API directly.

## Install

```sh
cargo build --release -p rt-linuxtrack
dest=~/.local/lib/rustytrack
mkdir -p $dest/bin $dest/lib/linuxtrack
install -m755 target/release/liblinuxtrack.so $dest/lib/linuxtrack/
ln -sf liblinuxtrack.so $dest/lib/linuxtrack/liblinuxtrack.so.0
```

`bin/` stays empty, but it must exist for `<Prefix>/..` to resolve.

Create `~/.config/linuxtrack/linuxtrack1.conf`. If you already have linuxtrack,
back the file up and change only `Prefix`. Use your real home directory, as the
wrapper does not expand `~` or `$HOME`:

```ini
[Global]
Prefix = "/home/YOU/.local/lib/rustytrack/bin"
```

For Steam, set the game's launch options:

```
LINUXTRACK_LIBS="$HOME/.local/lib/rustytrack/lib/linuxtrack/liblinuxtrack.so.0" LD_LIBRARY_PATH="$HOME/.local/lib/rustytrack/lib/linuxtrack:$LD_LIBRARY_PATH" %command%
```

`LD_LIBRARY_PATH` only matters for programs that load the library by name. For
a game started outside Steam, export the same variables before launching it.

The library must be built against a glibc no newer than the one the game runs
with (check the Steam runtime container, if used).

The pose file is `$XDG_STATE_HOME/rustytrack/pose.shm`, by default
`~/.local/state/rustytrack/pose.shm`. Override it with `RUSTYTRACK_SHM` in both
the daemon and the game.

## Check that War Thunder loads it

Look for linuxtrack names in the game binaries (adjust the path):

```sh
cd ~/.local/share/Steam/steamapps/common/War\ Thunder
grep -ralE 'liblinuxtrack|linuxtrack1\.conf|LINUXTRACK_LIBS|ltr_get_pose' . 2>/dev/null
```

Trace file access. Use these launch options, with the variables above placed
before `strace` if wanted, then enter a cockpit and quit:

```
strace -f -o /tmp/wt.strace -e trace=openat,access,stat,statx %command%
```

```sh
grep -E 'linuxtrack|pose\.shm' /tmp/wt.strace
ls /tmp/linuxtrack.log*   # written by the upstream wrapper; lists what it tried
```

While the game runs, this shows whether the library is mapped:

```sh
grep -l liblinuxtrack /proc/[0-9]*/maps 2>/dev/null
```

To see the calls, attach `ltrace` (anti-cheat may block tracing; do not try to
work around it, and prefer a custom or test flight):

```sh
ltrace -f -e 'ltr_*' -e 'linuxtrack_*' -p "$(pgrep -n aces)"
```

`ltrace` can miss calls made through `dlsym`ed pointers, so the `strace` and
`maps` checks are the reliable ones. If nothing mentions linuxtrack, the native
client does not use it; use the Proton path instead.

## Behaviour

| | |
|---|---|
| Units | degrees, millimetres |
| Signs | heading + left, pitch + up, roll + left, x right, y up, z back |
| State | `INITIALIZING` until a pose file appears; `RUNNING`; `PAUSED` if suspended, not tracking, or older than 1 s |
| While paused | the last pose is held and the counter does not change |
| Recenter | accepted but does nothing; use the rustytrack hotkey |
| Absolute pose | same as the relative pose |
| Frames, blobs, notify pipe | not provided (`ltr_wait` works) |

Signs are inferred from upstream's consumers (see `src/convert.rs`) and still
need checking in a game.
