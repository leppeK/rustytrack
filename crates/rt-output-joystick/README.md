# rt-output-joystick

Virtual 6-axis joystick output for rustytrack.

On Linux it creates a uinput device named `rustytrack virtual joystick` with
axes ABS_X, ABS_Y, ABS_Z, ABS_RX, ABS_RY, ABS_RZ (range -32767..32767) and one
button (BTN_TRIGGER).

Mapping: X = yaw, Y = pitch, Z = roll, RX = x, RY = y, RZ = z.
Rotations are scaled by `rot_range_deg` (default 180°) and translations by
`pos_range_cm` (default 50 cm); values are clamped to full deflection.

Windows: not implemented yet (returns `Error::Unsupported`). ViGEm/vJoy is planned.

## /dev/uinput permissions

The process needs write access to `/dev/uinput`. Install this udev rule
(`/etc/udev/rules.d/60-rustytrack-uinput.rules`) and reload with
`sudo udevadm control --reload && sudo udevadm trigger`:

```
KERNEL=="uinput", MODE="0660", GROUP="input", OPTIONS+="static_node=uinput"
```

Then add your user to the `input` group (log out and back in). Alternatively,
use `TAG+="uaccess"` instead of `MODE`/`GROUP` to grant access to the active
local session user:

```
KERNEL=="uinput", TAG+="uaccess", OPTIONS+="static_node=uinput"
```

Tests that create the device are `#[ignore]`d; run them with
`cargo test -p rt-output-joystick -- --ignored` once permissions are set.
