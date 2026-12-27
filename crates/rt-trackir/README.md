# rt-trackir

Userspace driver for TrackIR 4 and TrackIR 5 (all three revisions), ported from
[linuxtrack](https://github.com/uglyDwarf/linuxtrack) (MIT). **Not yet tested
on hardware.** TrackIR 2/3 and SmartNav are not supported.

| Model | USB ID | Firmware file |
|-------|--------|---------------|
| TrackIR 4 | `131d:0156` | `tir4.fw.gz` |
| TrackIR 5 | `131d:0157` | `tir5.fw.gz` |
| TrackIR 5 rev 2 | `131d:0158` | `tir5v2.fw.gz` |
| TrackIR 5 rev 3 | `131d:0159` | none |

## Firmware

The firmware belongs to NaturalPoint and is not included. Get it from your own
copy of the TrackIR software:

1. Install the TrackIR software from NaturalPoint, on Windows or in a Wine
   prefix (the downloaded installer is compressed and cannot be scanned).
2. Call `rt_trackir::extract_firmware(path)` with the installation directory or
   the whole Wine prefix.

The files go to `rt_trackir::firmware_dir()`
(`~/.local/share/rustytrack/trackir` on Linux). Files already extracted by
linuxtrack (`~/.config/linuxtrack/tir_firmware/*.fw.gz`) can be copied there.

Images are recognised by the hashes in linuxtrack's `spec.txt`; a TrackIR
software version with different firmware will not be matched.

## Linux

`/etc/udev/rules.d/60-rustytrack-trackir.rules`:

```
SUBSYSTEM=="usb", ATTRS{idVendor}=="131d", ATTRS{idProduct}=="0156", TAG+="uaccess"
SUBSYSTEM=="usb", ATTRS{idVendor}=="131d", ATTRS{idProduct}=="0157", TAG+="uaccess"
SUBSYSTEM=="usb", ATTRS{idVendor}=="131d", ATTRS{idProduct}=="0158", TAG+="uaccess"
SUBSYSTEM=="usb", ATTRS{idVendor}=="131d", ATTRS{idProduct}=="0159", TAG+="uaccess"
```

Then `sudo udevadm control --reload` and replug the camera.

## Windows

The device needs the WinUSB driver: run [Zadig](https://zadig.akeo.ie/),
*Options → List All Devices*, pick the TrackIR (check vendor ID `131D`), and
install WinUSB. NaturalPoint's software cannot use the camera afterwards; undo
it in Device Manager by uninstalling the device (with its driver) and
reinstalling TrackIR.

## Hardware test

```sh
cargo test -p rt-trackir -- --ignored --nocapture
```
