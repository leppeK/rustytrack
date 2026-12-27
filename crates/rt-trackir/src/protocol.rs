//! Wire protocol: command bytes, firmware checksum/upload, TrackIR 5 v3
//! command scrambling and the per-model init/start/stop sequences.
//!
//! Ported from linuxtrack `src/tir_hw.c` (MIT, see the crate docs). Sequences,
//! delays and constants follow the original; the meaning of the `UNK_*`
//! packets is unknown.

use std::time::{Duration, Instant};

use rt_core::{Error, Result};

use crate::Model;

const VIDEO_ON: &[u8] = &[0x14, 0x00];
const VIDEO_OFF: &[u8] = &[0x14, 0x01];
const FIFO_FLUSH: &[u8] = &[0x12];
const CAMERA_STOP: &[u8] = &[0x13];
const FPGA_INIT: &[u8] = &[0x1b];
const CFG_RELOAD: &[u8] = &[0x20];
const GET_STATUS: &[u8] = &[0x1d];
const GET_CONF: &[u8] = &[0x17];
const PRECISION_MODE: &[u8] = &[0x19, 0x03, 0x10, 0x00, 0x05];
const UNK_2: &[u8] = &[0x12, 0x01];
const UNK_3: &[u8] = &[0x13, 0x01];
const UNK_7: &[u8] = &[0x19, 0x05, 0x10, 0x10, 0x00];
const UPLOAD: u8 = 0x1c;

const LED_RED: u8 = 0x10;
const LED_GREEN: u8 = 0x20;
const LED_BLUE: u8 = 0x40;
const LED_IR: u8 = 0x80;

const fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Byte pipe to the camera, so the sequences can be tested without hardware.
pub(crate) trait Transport {
    fn send(&mut self, data: &[u8]) -> Result<()>;
    /// Returns 0 on timeout. `timeout` is never zero.
    fn recv(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize>;
    fn sleep(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Settings {
    pub threshold: u8,
    pub ir_led: bool,
    pub ir_brightness: u8,
    pub status_led: bool,
    pub status_brightness: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Status {
    pub fw_loaded: bool,
    pub fw_cksum: u16,
    pub cfg_flag: u8,
}

/// Parses a status reply (`07 20 ..`).
pub(crate) fn parse_status(p: &[u8]) -> Option<Status> {
    if p.len() < 7 || p[0] != 0x07 || p[1] != 0x20 {
        return None;
    }
    Some(Status {
        fw_loaded: p[3] == 1,
        fw_cksum: u16::from_be_bytes([p[4], p[5]]),
        cfg_flag: p[6],
    })
}

/// Checksum the device reports for an uploaded firmware image.
pub fn firmware_checksum(firmware: &[u8]) -> u16 {
    let sum = firmware.iter().fold(0u32, |sum, &b| {
        sum.wrapping_add(u32::from(b)) ^ (u32::from(b) << 4)
    });
    sum as u16
}

/// Scrambles a 24-byte TrackIR 5 v3 command. `nibbles` supplies the two
/// random indices (each 1..=15) stored in byte 17.
pub(crate) fn scramble(packet: &mut [u8; 24], nibbles: (u8, u8)) {
    let r = (nibbles.0 << 4) | nibbles.1;
    packet[0] ^= 0x69 ^ packet[usize::from(r >> 4)] ^ packet[usize::from(r & 0x0F)];
    packet[17] = r;
}

/// Small xorshift generator; v3 commands are padded with arbitrary bytes.
pub(crate) struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Self {
        Self(seed | 1)
    }

    fn next(&mut self) -> u8 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as u8
    }

    fn range(&mut self, lo: u8, hi: u8) -> u8 {
        lo + self.next() % (hi - lo + 1)
    }

    fn packet(&mut self, first: u8) -> [u8; 24] {
        let mut p = [0; 24];
        p.fill_with(|| self.next());
        p[0] = first;
        p
    }
}

fn tag_index(p: &mut [u8; 24], r: u8) {
    for (byte, mask) in p[1..5].iter_mut().zip([8, 4, 2, 1]) {
        *byte ^= (*byte ^ r) & mask;
    }
}

pub(crate) fn v3_packet4(rng: &mut Rng, v: [u8; 4]) -> [u8; 24] {
    let mut p = rng.packet(v[0]);
    let r = rng.range(6, 14);
    tag_index(&mut p, r);
    let r = usize::from(r);
    p[r] = p[16] ^ v[1];
    p[r - 1] = p[19] ^ v[2];
    p[r + 1] = p[18] ^ v[3];
    scramble(&mut p, (rng.range(1, 15), rng.range(1, 15)));
    p
}

pub(crate) fn v3_packet2(rng: &mut Rng, v1: u8, v2: u8) -> [u8; 24] {
    let mut p = rng.packet(v1);
    let r = rng.range(2, 14);
    let r2 = rng.range(0, 3);
    tag_index(&mut p, r);
    let r = usize::from(r);
    p[r] = ((v2 << 4) | (p[r] & 0x0F)) ^ (p[16] & 0xF0);
    p[r + 1] = (r2 << 6) | (p[r + 1] & 0x3F);
    scramble(&mut p, (rng.range(1, 15), rng.range(1, 15)));
    p
}

fn v3_packet1(rng: &mut Rng, v1: u8) -> [u8; 24] {
    let mut p = rng.packet(v1);
    scramble(&mut p, (rng.range(1, 15), rng.range(1, 15)));
    p
}

/// Command side of an opened camera.
pub(crate) struct Camera<T> {
    pub io: T,
    pub model: Model,
    pub settings: Settings,
    pub fw_checksum_ok: bool,
    rng: Rng,
    scratch: Box<[u8]>,
}

impl<T: Transport> Camera<T> {
    pub fn new(io: T, model: Model, settings: Settings, seed: u32) -> Self {
        Self {
            io,
            model,
            settings,
            fw_checksum_ok: true,
            rng: Rng::new(seed),
            scratch: vec![0; crate::PACKET_SIZE].into_boxed_slice(),
        }
    }

    fn send(&mut self, data: &[u8]) -> Result<()> {
        self.io.send(data)
    }

    /// Discards pending input.
    fn drain(&mut self) -> Result<()> {
        for _ in 0..100 {
            if self.io.recv(&mut self.scratch, ms(100))? == 0 {
                break;
            }
        }
        Ok(())
    }

    /// Waits about 100 ms for a reply accepted by `accept`.
    fn reply<R>(&mut self, accept: impl Fn(&[u8]) -> Option<R>) -> Result<Option<R>> {
        let start = Instant::now();
        loop {
            let n = self.io.recv(&mut self.scratch, ms(500))?;
            if let Some(r) = accept(&self.scratch[..n]) {
                return Ok(Some(r));
            }
            if n == 0 || start.elapsed() > ms(100) {
                return Ok(None);
            }
        }
    }

    fn status(&mut self) -> Result<Status> {
        for _ in 0..20 {
            self.send(GET_STATUS)?;
            if let Some(s) = self.reply(parse_status)? {
                return Ok(s);
            }
        }
        Err(Error::Device("TrackIR does not answer status".into()))
    }

    /// Reads the device information block; its content is not used.
    fn read_config(&mut self) -> Result<()> {
        self.drain()?;
        for _ in 0..10 {
            self.send(GET_CONF)?;
            if self
                .reply(|p| (p.len() > 2 && p[1] == 0x40).then_some(()))?
                .is_some()
            {
                break;
            }
        }
        Ok(())
    }

    fn upload(&mut self, firmware: &[u8]) -> Result<()> {
        self.send(FPGA_INIT)?;
        let mut buf = [0u8; 62];
        buf[0] = UPLOAD;
        for chunk in firmware.chunks(60) {
            buf[1] = chunk.len() as u8;
            buf[2..2 + chunk.len()].copy_from_slice(chunk);
            self.send(&buf[..2 + chunk.len()])?;
        }
        Ok(())
    }

    fn leds(&mut self, value: u8, mask: u8) -> Result<()> {
        self.send(&[0x10, value, mask])?;
        self.io.sleep(ms(2));
        Ok(())
    }

    fn led(&mut self, led: u8, on: bool) -> Result<()> {
        self.leds(if on { led } else { 0 }, led)
    }

    pub fn set_threshold(&mut self, value: u8) -> Result<()> {
        if self.model == Model::Tir5V3 {
            let v = u16::from(value) << 1;
            return self.v3_4([0x19, 0x05, (v >> 8) as u8, v as u8]);
        }
        self.send(&[0x15, value.clamp(30, 253), 0x01, 0x00])
    }

    fn set_exposure(&mut self, exposure: u16) -> Result<()> {
        let [hi, lo] = exposure.to_be_bytes();
        self.send(&[0x23, 0x42, 0x08, hi, 0x00, 0x00])?;
        self.send(&[0x23, 0x42, 0x10, lo, 0x00, 0x00])
    }

    fn ir_led_tir5(&mut self, on: bool) -> Result<()> {
        let brightness = if on { self.settings.ir_brightness } else { 0 };
        self.send(&[0x19, 0x09, 0x10, brightness, u8::from(on)])
    }

    fn status_off_tir5(&mut self) -> Result<()> {
        self.send(&[0x19, 0x04, 0x10, 0x00, 0x00])
    }

    /// linuxtrack's `control_status_led_tir(false, false)`.
    fn status_blank_tir5(&mut self) -> Result<()> {
        self.send(&[0x19, 0x04, 0x10, self.settings.status_brightness, 0x00])
    }

    fn v3(&mut self, packet: [u8; 24]) -> Result<()> {
        self.send(&packet)?;
        self.io.sleep(ms(50));
        Ok(())
    }

    fn v3_4(&mut self, v: [u8; 4]) -> Result<()> {
        let p = v3_packet4(&mut self.rng, v);
        self.v3(p)
    }

    fn v3_2(&mut self, a: u8, b: u8) -> Result<()> {
        let p = v3_packet2(&mut self.rng, a, b);
        self.v3(p)
    }

    fn v3_1(&mut self, a: u8) -> Result<()> {
        let p = v3_packet1(&mut self.rng, a);
        self.v3(p)
    }

    fn v3_ir_led(&mut self, on: bool) -> Result<()> {
        self.v3_4([0x19, 0x09, 0x00, u8::from(on)])
    }

    fn v3_ir_brightness_raw(&mut self, b: u16) -> Result<()> {
        self.v3_4([0x23, 0x35, 0x02, b as u8])?;
        self.v3_4([0x23, 0x35, 0x01, (b >> 8) as u8])?;
        self.v3_4([0x23, 0x35, 0x00, 0x00])?;
        self.v3_4([0x23, 0x3B, 0x8F, (b >> 4) as u8])?;
        self.v3_4([0x23, 0x3B, 0x8E, (b >> 12) as u8])
    }

    /// Returns the `fw_loaded` flag, the only field linuxtrack uses on v3.
    fn v3_status(&mut self) -> Result<bool> {
        for _ in 0..20 {
            self.v3_2(0x1A, 0x07)?;
            let reply =
                self.reply(|p| (p.len() > 3 && p[0] >= 0x07 && p[1] == 0x20).then(|| p[3] == 1))?;
            if let Some(loaded) = reply {
                return Ok(loaded);
            }
        }
        Err(Error::Device("TrackIR does not answer status".into()))
    }

    /// Full initialization followed by [`Camera::start`]. `firmware` is
    /// required for every model but the TrackIR 5 v3.
    pub fn init(&mut self, firmware: Option<&[u8]>) -> Result<()> {
        match self.model {
            Model::Tir4 => self.init_tir4(required(firmware)?)?,
            Model::Tir5 | Model::Tir5V2 => self.init_tir5(required(firmware)?)?,
            Model::Tir5V3 => self.init_tir5v3()?,
        }
        self.start()?;
        self.set_threshold(self.settings.threshold)
    }

    fn init_tir4(&mut self, firmware: &[u8]) -> Result<()> {
        let cksum = firmware_checksum(firmware);
        self.stop()?;
        self.drain()?;
        self.read_config()?;
        let status = self.status()?;
        if !status.fw_loaded || status.fw_cksum != cksum {
            self.upload(firmware)?;
        }
        let mut status = self.status()?;
        if status.fw_cksum != cksum {
            return Err(Error::Device(format!(
                "firmware checksum mismatch: device {:04x}, file {cksum:04x}",
                status.fw_cksum
            )));
        }
        if status.cfg_flag == 1 {
            self.send(CFG_RELOAD)?;
            for _ in 0..50 {
                status = self.status()?;
                if status.cfg_flag == 2 {
                    break;
                }
            }
            self.set_threshold(0x82)?;
        }
        if status.cfg_flag != 2 {
            return Err(Error::Device(format!(
                "TrackIR configuration failed (flag {})",
                status.cfg_flag
            )));
        }
        Ok(())
    }

    fn init_tir5(&mut self, firmware: &[u8]) -> Result<()> {
        self.stop()?;
        self.read_config()?;
        self.ir_led_tir5(true)?;
        self.flush_fifo()?;
        self.set_exposure(0x18F)?;
        self.status()?;
        self.upload(firmware)?;
        self.send(UNK_7)?;
        self.flush_fifo()?;
        self.send(CAMERA_STOP)?;
        // linuxtrack does not check the checksum here, so only record it.
        self.fw_checksum_ok = self.status()?.fw_cksum == firmware_checksum(firmware);
        self.send(CFG_RELOAD)?;
        self.set_threshold(0x96)?;
        self.set_exposure(0x18F)?;
        self.ir_led_tir5(true)?;
        self.status_blank_tir5()?;
        self.status_blank_tir5()?;
        self.send(PRECISION_MODE)?;
        self.status_blank_tir5()?;
        self.ir_led_tir5(true)?;
        self.set_threshold(0x76)?;
        self.set_exposure(0x15E)?;
        self.status_blank_tir5()?;
        self.send(PRECISION_MODE)?;
        self.flush_fifo()?;
        self.send(CAMERA_STOP)?;
        self.ir_led_tir5(true)?;
        self.send(VIDEO_ON)
    }

    fn init_tir5v3(&mut self) -> Result<()> {
        self.v3_2(0x1A, 0x00)?;
        self.v3_2(0x1A, 0x00)?;
        self.v3_1(0x13)?;
        self.v3_status()?;
        self.v3_2(0x1A, 0x01)?;
        self.v3_status()?;
        self.v3_2(0x1A, 0x02)?;
        self.v3_status()?;
        for _ in 0..3 {
            self.v3_2(0x1A, 0x03)?;
            if self.v3_status()? {
                break;
            }
        }
        self.drain()?;
        for _ in 0..10 {
            self.v3_1(GET_CONF[0])?;
            if self
                .reply(|p| (p.len() > 2 && p[1] == 0x40).then_some(()))?
                .is_some()
            {
                break;
            }
        }
        self.set_threshold(0x96)?;
        self.v3_ir_brightness_raw(0x780)?;
        self.v3_ir_led(true)?;
        self.v3_4([0x19, 0x03, 0x00, 0x05])?;
        self.v3_4([0x19, 0x04, 0x00, 0x00])
    }

    fn flush_fifo(&mut self) -> Result<()> {
        if matches!(self.model, Model::Tir5 | Model::Tir5V2) {
            self.io.sleep(ms(100));
        }
        self.send(FIFO_FLUSH)
    }

    /// Starts streaming with the configured LEDs.
    pub fn start(&mut self) -> Result<()> {
        let s = self.settings;
        match self.model {
            Model::Tir4 => {
                self.stop()?;
                self.send(VIDEO_ON)?;
                if s.ir_led {
                    self.led(LED_IR, true)?;
                }
                self.flush_fifo()?;
                if s.status_led {
                    self.led(LED_RED, false)?;
                    self.led(LED_GREEN, true)?;
                }
            }
            Model::Tir5 | Model::Tir5V2 => {
                self.stop()?;
                self.send(VIDEO_ON)?;
                self.ir_led_tir5(s.ir_led)?;
                if s.status_led {
                    self.send(&[0x19, 0x04, 0x10, s.status_brightness, 0x22])?;
                }
            }
            Model::Tir5V3 => {
                self.v3_ir_led(s.ir_led)?;
                let level = [150u16, 250, 350][usize::from(s.ir_brightness.clamp(5, 7) - 5)];
                self.v3_ir_brightness_raw(level << 4)?;
                self.set_threshold(s.threshold)?;
                self.set_threshold(s.threshold)?;
                self.v3_4([0x19, 0x04, 0x00, 0x00])?;
                self.v3_4([0x19, 0x03, 0x00, 0x05])?;
                self.v3_2(0x1A, 0x04)?;
                self.v3_ir_led(s.ir_led)?;
                if s.status_led {
                    self.v3_4([0x19, 0x04, s.status_brightness, 0x22])?;
                }
            }
        }
        Ok(())
    }

    /// Stops streaming and switches the LEDs off.
    pub fn stop(&mut self) -> Result<()> {
        match self.model {
            Model::Tir4 => {
                self.send(VIDEO_OFF)?;
                self.flush_fifo()?;
                for led in [LED_IR, LED_RED, LED_GREEN, LED_BLUE] {
                    self.led(led, false)?;
                }
                self.send(CAMERA_STOP)?;
                self.io.sleep(ms(50));
            }
            Model::Tir5 | Model::Tir5V2 => {
                self.status_off_tir5()?;
                self.ir_led_tir5(false)?;
                self.io.sleep(ms(50));
                for _ in 0..5 {
                    self.send(VIDEO_OFF)?;
                    self.io.sleep(ms(50));
                }
                self.send(UNK_2)?;
                self.send(UNK_3)?;
                for _ in 0..5 {
                    self.send(VIDEO_OFF)?;
                    self.io.sleep(ms(50));
                }
                self.flush_fifo()?;
                self.send(CAMERA_STOP)?;
                self.status_off_tir5()?;
                self.io.sleep(ms(50));
                self.status_off_tir5()?;
                self.ir_led_tir5(false)?;
                self.led(LED_IR, false)?;
            }
            Model::Tir5V3 => {
                self.v3_2(0x1A, 0x05)?;
                self.v3_ir_led(false)?;
                self.v3_2(0x1A, 0x06)?;
                self.v3_1(0x13)?;
            }
        }
        Ok(())
    }

    /// Leaves the camera in the state linuxtrack leaves it in on exit.
    pub fn close(&mut self) -> Result<()> {
        self.stop()?;
        match self.model {
            Model::Tir4 => {}
            Model::Tir5 | Model::Tir5V2 => {
                self.set_threshold(0x96)?;
                self.set_exposure(0x18F)?;
                self.ir_led_tir5(true)?;
                self.status_blank_tir5()?;
                self.status_blank_tir5()?;
                self.send(PRECISION_MODE)?;
                self.led(LED_IR, false)?;
                self.send(FPGA_INIT)?;
            }
            Model::Tir5V3 => {
                self.set_threshold(0x96)?;
                self.v3_ir_brightness_raw(0x780)?;
                self.v3_ir_led(true)?;
                self.v3_4([0x19, 0x03, 0x00, 0x05])?;
                self.v3_ir_led(false)?;
                self.v3_2(0x1A, 0x06)?;
                self.v3_1(0x13)?;
                self.v3_2(0x1A, 0x00)?;
            }
        }
        Ok(())
    }
}

fn required(firmware: Option<&[u8]>) -> Result<&[u8]> {
    firmware.ok_or_else(|| Error::Config("this TrackIR needs a firmware file".into()))
}

#[cfg(test)]
mod tests;
