# TrackIR 4/5 USB protocol (as reverse-engineered by linuxtrack)

Status: research, Phase 5 input (PLAN.md §4.2). Sources: uglyDwarf/linuxtrack `master`, `src/` (fetched 2026-12-27). Byte values below are quoted from source; **UNVERIFIED** marks anything I did not read end-to-end or could not compile/test. No NaturalPoint material is reproduced here, and no firmware is included.

## TL;DR

- Vendor ID `0x131d` (NaturalPoint). TrackIR 4 is PID `0x0156`, TrackIR 5 is `0x0157`, TrackIR 5 v2 is `0x0158`, TrackIR 5 v3 is `0x0159` (`src/libusb_ifc.c`).
- TrackIR 4, 5 and 5 v2 need a **firmware upload** before they stream blobs. The firmware files are `tir4.fw.gz`, `tir5.fw.gz`, `tir5v2.fw.gz` (`src/tir_hw.c` `ltr_int_find_firmware`). They are **not** in the repo. linuxtrack extracts them from the user's own NaturalPoint installer (`src/extract.c`, the `ltr_extractor` tool).
- TrackIR 5 v3 and TrackIR 2/3 need **no firmware** (`ltr_int_find_firmware` returns NULL for TIR2, TIR3, SMARTNAV3, TIR5V3).
- The camera does blob detection on the device. The host reads **stripe records** and computes blob centroids (`src/tir4_driver.c`, area and centroid accumulators around lines 1200-1260). Exact stripe byte layout: **UNVERIFIED** (not fully read).
- Licensing: linuxtrack code is MIT (`src/linuxtrack.h` header). Firmware and installer data belong to NaturalPoint. Do not ship them. Ship a user-side extractor only.

## 1. Sources

| Item | URL (raw, master) |
|------|-------------------|
| Device IDs / PID → device enum | https://raw.githubusercontent.com/uglyDwarf/linuxtrack/master/src/libusb_ifc.c (lines ~137-213) |
| Known command packets, firmware upload, status, LED/IR/threshold | https://raw.githubusercontent.com/uglyDwarf/linuxtrack/master/src/tir_hw.c |
| TrackIR 4 driver: bulk config, stripes, centroids | https://raw.githubusercontent.com/uglyDwarf/linuxtrack/master/src/tir4_driver.c |
| Firmware names, device table | `src/tir_hw.c` `ltr_int_find_firmware` (around line 1-60 and `find_firmware` block) |
| Firmware presence check | https://raw.githubusercontent.com/uglyDwarf/linuxtrack/master/src/tir_driver.c (`ltr_int_tir_found`, lines 135-170) |
| Extractor (blob builder / installer obfuscation) | https://raw.githubusercontent.com/uglyDwarf/linuxtrack/master/src/extract.c |
| udev rule | https://raw.githubusercontent.com/uglyDwarf/linuxtrack/master/src/99-TIR.rules |
| Pure-Python TrackIR 4 prototype | https://raw.githubusercontent.com/uglyDwarf/linuxtrack/master/python_prototype/tir4.py and `linux_tir4_prototype.py` (not read in detail) |

## 2. Devices and USB identity

From `src/libusb_ifc.c` (`is_tir(device, pid)` checks, lines ~137-213; the vendor check is `131d`):

| PID | Device enum | Firmware (`ltr_int_find_firmware`) | Notes |
|-----|-------------|------------------------------------|-------|
| `0x0159` | `TIR5V3` | none | TrackIR 5 v3; threshold via `set_threshold_tir5v3` |
| `0x0158` | `TIR5V2` | `tir5v2.fw.gz` | |
| `0x0157` | `TIR5` | `tir5.fw.gz` | |
| `0x0156` | `TIR4` | `tir4.fw.gz` | TIR4 driver in `tir4_driver.c` (the more complete one) |
| `0x0155` | `TIR3` | none | out-endpoint `0x02` (see §3) |
| `0x0150` | `TIR2` | none | |
| `0x0106`, `0x0105` | `SMARTNAV4` / `SMARTNAV3` (**UNVERIFIED** mapping) | `sn4.fw.gz` for SN4 | SmartNav variants; listed at lines ~202-213 without names in my read |

`99-TIR.rules` (whole file, 2 lines):
```
SUBSYSTEM=="usb", ATTRS{idVendor}=="131d", MODE="0666"
```
That is world-writable access for any USB device with this vendor. For rustytrack's udev rules, prefer `TAG+="uaccess"` with the exact `idProduct` list. **Recommendation.**

## 3. Endpoints and interface

From `src/tir_hw.c` lines ~18-30:
```c
#define TIR_CONFIGURATION 1
#define TIR_INTERFACE 0
#define TIR_OUT_EP  0x01   // TIR4/5 command out
#define TIR3_OUT_EP 0x02   // TIR3 command out
#define TIR_IN_EP   0x82   // TIR4/5 in (status and data)
#define SN4_OUT_EP  0x02
#define SN4_DATA_EP 0x86
#define SN4_CFG_EP  0x84
#define FW_SIZE_INCREMENT 50000
```
Interface 0, configuration 1. `tir4_driver.c` uses libusb-0.1 (`#include <usb.h>`, `struct usb_device`). The rust port should use `rusb` (libusb 1.0), as PLAN §3 already does for PS3 Eye.

Command packets are sent to the out endpoint. Replies arrive on the in endpoint (`cfg_in_ep`, which is `0x82` for TIR4/5). Reply length is read with `ltr_int_receive_data(ep, buf, 16384, &t, timeout_ms)` (`TIR_PACKET_SIZE` = 16384, `tir_hw.h`).

## 4. Known command packets (`src/tir_hw.c`, "Known packets")

All arrays are exact bytes from source. `Video_on/off` and the first byte of the status-LED packet differ across models (`//Tir4/5 0x14, Tir3 0x09, SN4 0x15...` comment, `tir_hw.c` line ~294).

| Name | Bytes | Meaning (from naming and use) |
|------|-------|-------------------------------|
| `Video_on` | `14 00` | Camera video on (TIR4/5 form) |
| `Video_off` | `14 01` | Camera video off |
| `Fifo_flush` | `12` | Flush the data FIFO |
| `Camera_stop` | `13` | Stop the camera |
| `Fpga_init` | `1b` | Start FPGA init before firmware upload |
| `Cfg_reload` | `20` | Reload configuration (after upload) |
| `Get_status` | `1d` | Request status |
| `Get_conf` | `17` | Request configuration |
| `Precision_mode` | `19 03 10 00 05` | Precision mode |
| `Set_ir_brightness` | `10 00 02 00 A0` | IR brightness (TIR3 path) |
| `SN4_normal_mode` | `19 03 0F 00 00` | SmartNav4 normal |
| `SN4_grayscale_mode` | `19 03 0F 00 04` | SmartNav4 grayscale |
| `unk_1 … unk_d` | e.g. `17 01`, `12 01`, `13 01`, `19 15 10 40 00`, `23 40 1c 5e 00 00`, … | Unknown purpose; copied verbatim from the Windows driver traces. Do not rely on them without a hardware check. |

Exposure (from `tir_hw.c` / `tir4_driver.c`): `Set_exposure_h = 23 42 08 01 00 00`, `Set_exposure_l = 23 42 10 8F 00 00`. **UNVERIFIED** which register each byte pair writes; they are literal values from source.

### 4.1 Status reply (`tir_hw.c` lines ~196-229)

Request: `Get_status` (`1d`). The reply is accepted when `len > 2 && pkt[0]==0x07 && pkt[1]==0x20`. Layout as read by the code:

| Byte | Meaning |
|------|---------|
| 0 | `0x07` (message type) |
| 1 | `0x20` (sub-type) |
| 2 | (not used by the parser) |
| 3 | `fw_loaded` = `1` means firmware is running |
| 4 | `fw_cksum` high byte |
| 5 | `fw_cksum` low byte (16-bit big-endian, device-side checksum) |
| 6 | `cfg_flag` |

Retries: poll with 500 ms timeout and retry the request after 100 ms (`tir_hw.c` lines ~204-222). The loop gives up on repeated failure (`counter`).

### 4.2 Firmware upload (`tir_hw.c` `upload_firmware`, lines ~363-390)

1. Send `Fpga_init` (`1b`).
2. For each chunk of at most 60 bytes of the gzip-decompressed firmware: send `[0x1c, len, data[0..len]]`, total `len + 2` bytes, to the out endpoint. No per-chunk reply is checked in this code.
3. Then the status request (§4.1) must show `fw_loaded == 1` and `fw_cksum` equal to the host-side checksum.

Host-side checksum (`tir_hw.c` `cksum_firmware`, lines ~157-175), exact code:
```c
unsigned int cksum = 0;
for each byte b of firmware:
    cksum += b;
    cksum ^= (b << 4);      // b << 4 is computed on the unsigned int, not masked
fw->cksum = cksum & 0xffff;
```
The firmware is loaded with `gzopen` in `FW_SIZE_INCREMENT` (50000-byte) pieces (`load_firmware`, `tir_hw.c` lines ~316-360). The gzip file is `tir4.fw.gz` etc., located by `ltr_int_get_resource_path("tir_firmware", name)`:
1. `$HOME/.config/linuxtrack/tir_firmware/<name>` (via `ltr_int_get_default_file_name("/tir_firmware/<name>")`, `utils.c`), then
2. `<PREFIX>/../share/linuxtrack/<name>` (`ltr_int_get_data_path`, `utils.c` `DATA_PATH "/../share/linuxtrack/"`).

Note: the second location is directly under `share/linuxtrack/`, not in a `tir_firmware/` subfolder.

### 4.3 Bulk configuration (TIR4, `tir4_driver.c` lines ~48-49, 505-583)

- File `bulk_config_data.bin` (`bulk_config_data_filename`). Read as 64-byte packets (`MAX_BULK_CONFIG_PACKETSIZE` = 64), sleep `BULK_CONFIG_INTERPACKET_SLEEP_TIME` = 800 µs between packets.
- The first four bytes of the file are a 32-bit little-endian checksum over the remaining bytes (`filechecksum |= fgetc << (8*i)`, then compared against the computed checksum; mismatch logs "failed checksum"). **UNVERIFIED** whether the checksum sits at the start or the end of the file; read the code before implementing.
- Where the file comes from is not stated in the driver. The extractor (§5) is the likely source. **UNVERIFIED.**

## 5. Firmware extraction (`src/extract.c`, `ltr_extractor`)

What linuxtrack does (from the code paths read, `extract.c` lines ~23-410):
- `obfuscate(buf, size, installer)` XORs data with bytes from the **user's installer file** (line 23).
- `create_blob(name, sources[], inst)` (line ~379): opens the installer and the output blob. Writes a checksum header computed from the installer: `SHA_DIGEST_LENGTH + MD5_DIGEST_LENGTH` = 20 + 16 = 36 bytes (`sums[]`, `sums_len`). Then appends each source file with `append_file`, then `finish_blob`.
- `find_blob` (line ~284) looks for `blob_*.bin` in `ltr_int_get_data_path` and matches the installer's checksums, so a blob only works with the matching installer.
- `process_buffer` (line ~178) extracts each record: name length, name, data length, data, verifies checksums, writes the file (`fwrite`).

**UNVERIFIED:** the exact field order and integer widths of each record, and the `sources[]` file list passed from the `ltr_extractor` main (not read). Before writing a Rust extractor, read `extract.c` lines 23-140 and 178-260 and the `main` in `ltr_extractor` (`src/ltr_extractor.1` documents the CLI).

Design implication: our firmware helper should (a) take the user's NaturalPoint installer path, (b) find the firmware gzip inside it, (c) write `tir4.fw.gz` etc. to `$HOME/.config/rustytrack/tir_firmware/`. It must not ship any of those files.

## 6. Packet decoding: frames and stripes

- After firmware is running, the camera streams stripe records on the in endpoint. `tir4_driver.c` tracks a per-frame set of stripes with fields `vline` (scan line) and `area`, and the accumulators `cumulative_linenum_area_product` and `cumulative_2x_hcenter_area_product` (lines ~1200-1260). A blob's centroid is `x = cum_2x_hcenter / (2 * area_sum)`, `y = cum_linenum / area_sum` (**UNVERIFIED** normalisation; read `tir4_driver.c` ~1240-1260 before coding).
- Message framing: `msgproc_msglen` is read from the stream; "bad packet data" and "packet ended midstripe" are logged and the packet dropped (`tir4_driver.c` lines ~722-733). The exact header bytes are **UNVERIFIED**.
- The TIR4 driver logs `*` in its debug output. Use it to capture real streams before writing a decoder test.

Fixtures: PLAN.md §7 calls for recorded USB captures as golden fixtures. Capture them with `usbmon` on a real device, plus the Python prototype (`python_prototype/tir4.py`) for a second reference.

## 7. Threshold and LEDs (`tir_hw.c` lines ~424-530)

| Function | Packet | Bytes (exact) |
|----------|--------|---------------|
| Threshold (non-TIR5V3) | `{0x15, val, 0x01, 0x00}`; `val` clamped to 253; min 30 for devices > TIR2, min 40 otherwise (TIR2 sends 3 bytes) | `15 <val> 01 00` |
| Status LED (TIR5) | `{0x19, 0x04, 0x10, brightness, mode}`; `mode` = `0x22` running, `0x33` not | `19 04 10 <b> 22` or `… 33` |
| Status LEDs (generic) | `{0x19, 0x04, 0x10, brightness, flags}`; `flags` = `0x20` (status1) `\| 0x02` (status2) | `19 04 10 <b> <f>` |
| IR LED | `{0x19, 0x09, 0x10, ir_brightness_or_0, 0x01 if on else 0x00}` | `19 09 10 <b> <0|1>` |
| Video | `Video_on` / `Video_off` (§4) | |

Brightness comes from `ltr_int_tir_get_status_brightness()` and the IR brightness from prefs (`linuxtrack1.conf` `[TrackIR]`: `Status-led-brightness = 0`, `Ir-led-brightness = 7`, `Threshold = 140`, `Min-blob = 4`, `Max-blob = 2500`). Use these as defaults for the rustytrack TrackIR profile.

## 8. Licensing and legal

- linuxtrack: MIT, copyright 2009 Tulthix, uglyDwarf (`src/linuxtrack.h` header). Rustytrack may reimplement the protocol and cite the source. Per-file license headers were not checked for `tir4_driver.c` or `tir_hw.c` (the first 12 lines show includes only). **UNVERIFIED** file-level license; assume the project-wide MIT.
- NaturalPoint firmware (`tir4.fw.gz`, `tir5.fw.gz`, `tir5v2.fw.gz`, `sn4.fw.gz`) and installer blobs: proprietary. Do not commit or redistribute them. Provide an extractor that reads the user's own installer (PLAN §4.2). The `extract.c` design already does this.
- Use of USB PIDs, packet bytes, and interoperability are the basis of linuxtrack and opentrack; PLAN §8 covers this.

## 9. Open questions before implementation

1. Stripe record byte layout and blob centroid normalisation (read `tir4_driver.c` ~700-740 and ~1200-1260).
2. Bulk config file location and checksum position (`tir4_driver.c` ~505-583).
3. Extractor record format and the `ltr_extractor` source list.
4. Which PIDs `0x0106` / `0x0105` map to (SmartNav).
5. Does TIR5 v3 (no firmware) use the same stripe protocol as TIR4/5, or a different one? (`tir_hw.c` treats it as no-firmware, but the stream format is **UNVERIFIED**).
