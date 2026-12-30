<p align="center"><img src="docs/logo.svg" alt="rustytrack" width="480"></p>

# rustytrack

Lightweight, cross-platform 6DoF head tracking in Rust — a modern alternative to
opentrack, Linux-first.

- Inputs: DelanClip / TrackClip IR point models (PS3 Eye, UVC cams), TrackIR 4/5, more planned
- Outputs: War Thunder native Linux (linuxtrack), Wine/Proton & Windows (NPClient/FreeTrack),
  UDP (opentrack), virtual joystick, and more

**Status:** early development. See [PLAN.md](PLAN.md).

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT) at your option.

## Running as a service

On Linux, `rustytrack daemon` runs tracking headless and serves a local control
socket at `$XDG_RUNTIME_DIR/rustytrack.sock`. The other subcommands talk to that
socket:

```sh
rustytrack daemon --profile default   # or let it use the default profile
rustytrack status [--follow]          # pose, rate and latency
rustytrack center                     # re-centre
rustytrack toggle                     # output on/off
rustytrack freeze                     # hold the output pose
rustytrack load other_game            # switch profile without restarting
rustytrack stop
```

To start it at login, install the user unit from `contrib/systemd/`:

```sh
mkdir -p ~/.config/systemd/user
cp contrib/systemd/rustytrack.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now rustytrack
journalctl --user -u rustytrack -f    # logs
```

The unit runs `%h/.cargo/bin/rustytrack`; edit `ExecStart` if your binary lives
elsewhere. Only one daemon can run per user: a second `rustytrack daemon` exits
with an error if the socket already answers.
