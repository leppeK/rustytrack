# rt-ps3eye

Userspace driver for the Sony PS3 Eye (USB `1415:2000`) over libusb, which is
built from source and linked statically (needs only a C compiler).

| Resolution | Max fps | Output |
|------------|---------|--------|
| 320×240    | 187     | Gray8  |
| 640×480    | 75      | Gray8  |

## Licensing: the `gpl-init-tables` feature

The camera cannot be opened without register tables that derive from the Linux
`ov534` driver (GPL-2.0-or-later), via PS3EYEDriver. They are isolated in
`src/tables_gpl.rs` and only compiled with `--features gpl-init-tables`; without
it, `Ps3Eye::open` returns `Error::Unsupported`. A binary built with the feature
must be distributed under GPL terms.

## Linux

Create `/etc/udev/rules.d/60-ps3eye.rules`:

```
SUBSYSTEM=="usb", ATTRS{idVendor}=="1415", ATTRS{idProduct}=="2000", MODE="0660", TAG+="uaccess"
```

Then run `sudo udevadm control --reload` and replug the camera. The number must
sort before `73-seat-late.rules` for `uaccess` to take effect.

NixOS: put the rule in `services.udev.packages`, not `extraRules` (which sorts
too late for `uaccess`).

The driver detaches the kernel's `gspca_ov534` module from the camera while it
is open. If that fails, blacklist it (`blacklist gspca_ov534` in
`/etc/modprobe.d/`) and replug.

## Windows

Use [Zadig](https://zadig.akeo.ie/) to install the **WinUSB** driver for
"USB Camera-B4.09.24.1 (Interface 0)" (check the ID is `1415 2000`). Leave the
audio interface alone.

## Hardware test

```sh
cargo test -p rt-ps3eye --features gpl-init-tables -- --ignored --nocapture
```
