# rustytrack — Cross-platform 6DoF Head Tracking in Rust

A lightweight, open-source head tracker for Linux (first-class) and Windows.
Target games: War Thunder (native Linux and Steam/Proton), DCS, IL-2, MSFS, X-Plane, FlightGear, Elite Dangerous, ARMA, and other sims.

**License:** `MIT OR Apache-2.0` (see §8).

## 1. Goals and non-goals

| Goals | Non-goals (v1) |
|-------|----------------|
| Linux first, with no Wine needed for the tracker itself | macOS (keep it possible, but don't ship it) |
| Windows as a full-feature target from the same codebase | Eye tracking, VR headsets |
| < 2% CPU on one core, < 30 MB RAM, < 10 ms from camera frame to game | Every legacy opentrack plugin |
| Hardware: DelanClip, TrackIR 5/4, PS3 Eye, generic webcams, IMUs | |
| Wayland, X11, and headless (CLI) on Linux; Win10/11 | |

## 2. Architecture

```
 Input ──frames──► Tracker ──pose──► Filter chain ──► Mapping/curves ──► Outputs (fan-out)
   ▲                                                                       │
   └─────────── core daemon (rustytrack-d), lock-free queues ──────────────┘
                  ▲ IPC: Unix socket (Linux) / named pipe (Windows)
           GUI (egui)  ·  CLI  ·  profiles = TOML
```

Platform-specific code lives behind small traits in `rt-platform`. Each piece is compiled in with `#[cfg(target_os)]`:

| Concern | Linux | Windows |
|---------|-------|---------|
| Camera | Native V4L2 ioctls (`v4l` crate as optional fallback) | Media Foundation (`windows` crate). Or use `nokhwa` to cover both. |
| PS3 Eye / TrackIR USB | `rusb` (libusb) + udev rules | `rusb` + WinUSB (install with Zadig or our own installer) |
| Shared memory to games | POSIX shm | Win32 file mapping (`FT_SharedMem`, `NPClient`) |
| Virtual joystick | uinput | ViGEmBus or vJoy (optional dependency) |
| Global hotkeys / joystick binds | XDG GlobalShortcuts portal + evdev | `RegisterHotKey` + Raw Input / XInput |
| IPC | Unix socket | Named pipe (`interprocess` crate covers both) |
| Autostart | systemd user unit | Startup shortcut / Task Scheduler |
| Config dir | `~/.config/rustytrack` | `%APPDATA%\rustytrack` (`directories` crate) |
| Packaging | AUR, Flatpak, .deb/.rpm, static tarball | MSI (`cargo-wix`) + portable zip |

## 3. Workspace layout

```
crates/
  rt-core/        Pose types, pipeline, traits: Input, Tracker, Filter, Output
  rt-platform/    OS abstraction (shm, hotkeys, IPC, paths, autostart)
  rt-camera/      Generic UVC capture (V4L2 / Media Foundation)
  rt-ps3eye/      PS3 Eye userspace driver over rusb (high fps, manual exposure) — both OSes
  rt-trackir/     TrackIR 4/5 USB driver (see §4.2)
  rt-point/       IR blob detection + point models (DelanClip, TrackClip, cap, custom)
  rt-pnp/         Lambda-Twist P3P + Levenberg–Marquardt refine (nalgebra)
  rt-face/        (feature) webcam face tracking, ONNX via `ort`/`tract`
  rt-imu/         (feature) serial/UDP IMU input + fusion
  rt-filter/      Accela, One-Euro, Kalman, EWMA, deadzone
  rt-mapping/     Spline curves, limits, invert, centering, relative translation
  rt-output-*/    linuxtrack, freetrack-npclient, wine-bridge, udp, joystick, mouse, xplane, flightgear
  rt-ipc/         Daemon ↔ client protocol
  rustytrack-d/   Daemon
  rustytrack/     CLI
  rustytrack-gui/ egui: preview, 3D head, curve editor, profiles, game installer
shims/
  npclient/       NPClient(64).dll + FreeTrackClient(64).dll, built in Rust with
                  cdylib for x86_64/i686-pc-windows-gnu. On Windows the same DLL is used natively.
  liblinuxtrack/  liblinuxtrack.so.0 drop-in for native Linux games (War Thunder)
```

## 4. Inputs (trackers)

### 4.1 DelanClip and other IR point models
1. Capture the luminance plane only, with no per-frame allocation. PS3 Eye runs at 320×240@187 or 640×480@75.
2. Threshold the image, find connected blobs, and compute each blob's brightness-weighted centroid. Hand-written code, no OpenCV.
3. Built-in models: DelanClip/TrackClip (3-point), TrackClip PRO / cap (3–4 point), and custom dimensions.
4. Solve the pose with P3P (Lambda-Twist) and keep the solution closest to the previous frame. Refine with LM, then recover point identity after occlusion.
5. Apply a head-pivot offset with a guided calibration ("look straight, turn left/right").

### 4.2 TrackIR 4/5 hardware
- The camera does blob detection on-device and streams blob lists over USB, so it reuses the `rt-point` model fitting and skips image processing.
- Driver based on the reverse-engineered protocol documented by linuxtrack (MIT). It must upload NaturalPoint firmware at start.
  - **Legal:** we cannot ship that firmware. Provide a "Extract firmware from your TrackIR installer" helper, as linuxtrack does.
- **Windows alternative:** a "TrackIR software" input that reads poses from NaturalPoint's own software. This is zero-risk and lets TrackIR owners use our filters and outputs.
- Also support TrackIR's IR illumination and the TrackClip models.

### 4.3 Others
- Generic UVC webcams with IR filter mods; Wiimote IR camera (later).
- Face tracking with no hardware (ONNX).
- IMUs (ESP32 + BNO085, phone apps that send opentrack UDP) and IMU+IR fusion.
- An opentrack UDP **input**, so existing opentrack setups can feed rustytrack.

## 5. Outputs (how games get the pose)

| Output | Platform | Games |
|--------|----------|-------|
| **liblinuxtrack shim** | Linux native | **War Thunder native Linux** (verify ABI against opentrack `proto-linuxtrack` first) |
| **Wine/Proton bridge**: Linux daemon writes POSIX shm; our `NPClient64.dll`/`FreeTrackClient64.dll` inside the prefix reads it (wine-builtin or a small helper exe that maps the Linux shm into Win32 `FT_SharedMem`) | Linux | **War Thunder via Steam/Proton**, DCS, IL-2, MSFS, Elite, ARMA |
| **Native NPClient / FreeTrack** (same DLLs, registry keys set) | Windows | All TrackIR/FreeTrack games incl. War Thunder |
| Prefix/game installer: detects Steam libraries and `compatdata/<appid>`, Lutris, Heroic, and the native WT install | Linux | One click, "Install to game" |
| UDP (opentrack format) | both | X-Plane plugins, remote PCs, interop |
| Virtual joystick | both | Any game with axis binding |
| Mouse emulation | both | Mouse-look-only games |
| X-Plane / FlightGear native | both | Native sims |

**War Thunder test matrix:** native Linux client, Steam (Proton), and Windows native. All three must pass in Sim mode before v1.0.

## 6. Features

**MVP (0.1)**
- DelanClip with PS3 Eye and generic UVC on Linux.
- Accela and One-Euro filters, curves, center/toggle/freeze hotkeys.
- Outputs: liblinuxtrack (WT native), Proton bridge (WT Steam), UDP, joystick.
- egui GUI and CLI, TOML profiles.

**0.2:** Windows build with native NPClient/FreeTrack, Media Foundation capture, ViGEm, and an MSI installer.
**0.3:** TrackIR 4/5 driver (Linux and Windows), firmware extractor, TrackIR-software input on Windows.
**1.0:**
- Game installer for Steam, Lutris, and Heroic.
- Profiles that switch automatically when a game process starts.
- Calibration wizards, tray icon, Flatpak/AUR/MSI packages.
- Import of opentrack `.ini` profiles.

**Later:** face tracking, IMU fusion, PipeWire camera portal, macOS.

## 7. Engineering
- Rust stable, edition 2024, MSRV pinned. Keep dependencies small.
- The tracking thread is pinned and allocates nothing per frame. It runs at real-time priority via rtkit on Linux and MMCSS on Windows.
- Tests: a synthetic renderer (known pose → points) for exact solver tests, recorded frame and USB captures as golden fixtures, and fuzzing of the blob detector and USB parsers.
- CI (GitHub Actions): Linux and Windows runners plus a mingw cross-build of the shims. Gates are fmt, clippy `-D warnings`, and tests. Releases are built from tags.
- Hardware-in-the-loop tests are manual checklists per release (DelanClip, PS3 Eye, TrackIR 5, War Thunder ×3).

## 8. License recommendation
**`MIT OR Apache-2.0` (dual), the Rust ecosystem standard.**
- Compatible with the projects we learn from: opentrack is ISC and linuxtrack is MIT. Either can be referenced, or code ported, with attribution.
- Apache-2.0 adds an explicit patent grant, which is useful in a hardware/protocol space.
- Permissive terms make it easy for distros, Flatpak, and game/sim vendors to bundle the shims (the `NPClient` and `liblinuxtrack` libraries get loaded into proprietary games).
- **Trade-off:** someone could make a closed fork. If you want to prevent that, use **GPL-3.0-or-later** instead. Keep the shims under MIT in that case, so they can still be loaded into games without license friction.
- The NaturalPoint firmware and the TrackIR SDK are never committed. Interoperability rests on reverse-engineered protocols, the same basis as linuxtrack and opentrack.

## 9. Work plan and agents

| Agent role | Model | Used for |
|------------|-------|----------|
| Lead / reviewer | `claude-opus-5.5` (this session) | Contracts, reviews, integration, hard debugging |
| Implementer | `github-copilot/claude-sonnet-5.6` | Math, USB drivers, the Wine bridge, platform code |
| Worker | `github-copilot/claude-haiku-5.5` | Well-specified crates, tests, GUI panels, packaging, docs, research |

| Phase | Task | Size | Agent |
|-------|------|------|-------|
| 0 | Workspace, `rt-core` traits, `rt-platform` trait skeleton, CI (Linux + Windows) | S | lead |
| 1 | `rt-filter` (Accela, One-Euro, EWMA) + tests | S | haiku |
| 1 | `rt-mapping` splines + config | S | haiku |
| 1 | `rt-point` blob detector + DelanClip models + synthetic tests | M | haiku |
| 1 | `rt-pnp` P3P + LM + synthetic pose tests | M | sonnet |
| 1 | `rt-camera` V4L2 | M | haiku |
| 1 | `rt-ps3eye` rusb driver | M | sonnet |
| 1 | Outputs: UDP, uinput joystick | S | haiku |
| 2 | Research: WT liblinuxtrack ABI + NPClient/FreeTrack shm layout | S | haiku (explore) |
| 2 | `liblinuxtrack` shim | M | sonnet |
| 2 | NPClient/FreeTrack DLLs + Proton bridge + prefix installer | L | sonnet, lead review |
| 3 | Daemon, IPC, CLI | M | haiku |
| 3 | GUI: preview + 3D view / curve editor / profiles + installer (3 tasks) | L | haiku ×3 |
| 3 | Hotkeys and joystick binds (portal, evdev) | M | haiku |
| 4 | Windows: Media Foundation, named pipes, ViGEm, hotkeys, MSI | L | sonnet + haiku |
| 5 | TrackIR USB driver + firmware extractor; Windows TrackIR-software input | L | sonnet |
| 6 | Packaging (AUR, Flatpak, udev rules, MSI), docs, opentrack import | M | haiku |
| 7 | Face tracking, IMU fusion | L | later |

Phase 1 tasks run in parallel once Phase 0 has fixed the traits.

## 10. Risks
- **WT native linuxtrack support** may change or be undocumented. Mitigate by verifying it early (Phase 2 research) and falling back to the Proton path.
- **Wine shm bridging** is version-sensitive (Proton/wine-staging). Mitigate with a CI test that runs the DLL under Wine.
- **TrackIR** needs non-redistributable firmware. Mitigate with the user-side extractor and the Windows TrackIR-software input.
- **Wayland global hotkeys** need portal support from the desktop. Mitigate with joystick binds through evdev.
