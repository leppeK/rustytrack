//! Register access: OV534 bridge registers over vendor control requests, and
//! OV7725 sensor registers over the bridge's SCCB master.

use std::time::Duration;

use rt_core::Result;
use rusb::{Context, DeviceHandle, Direction, Recipient, RequestType, request_type};

use crate::usb_error;

const SCCB_ADDRESS: u8 = 0xf1;
const SCCB_SUBADDR: u8 = 0xf2;
const SCCB_WRITE: u8 = 0xf3;
const SCCB_READ: u8 = 0xf4;
const SCCB_OPERATION: u8 = 0xf5;
const SCCB_STATUS: u8 = 0xf6;

const OP_WRITE_3: u8 = 0x37;
const OP_WRITE_2: u8 = 0x33;
const OP_READ_2: u8 = 0xf9;

const SENSOR_ADDRESS: u8 = 0x42;
const TIMEOUT: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy)]
pub(crate) struct Regs<'a>(pub &'a DeviceHandle<Context>);

impl Regs<'_> {
    pub(crate) fn write(self, reg: u8, value: u8) -> Result<()> {
        let kind = request_type(Direction::Out, RequestType::Vendor, Recipient::Device);
        self.0
            .write_control(kind, 0x01, 0, reg.into(), &[value], TIMEOUT)
            .map_err(usb_error)?;
        Ok(())
    }

    pub(crate) fn read(self, reg: u8) -> Result<u8> {
        let kind = request_type(Direction::In, RequestType::Vendor, Recipient::Device);
        let mut value = [0];
        self.0
            .read_control(kind, 0x01, 0, reg.into(), &mut value, TIMEOUT)
            .map_err(usb_error)?;
        Ok(value[0])
    }

    pub(crate) fn write_all(self, table: &[(u8, u8)]) -> Result<()> {
        table.iter().try_for_each(|&(r, v)| self.write(r, v))
    }

    pub(crate) fn select_sensor(self) -> Result<()> {
        self.write(SCCB_ADDRESS, SENSOR_ADDRESS)
    }

    /// Wait for the SCCB transaction. A failed one is not fatal (the camera
    /// NAKs occasionally); [`crate::Ps3Eye::open`] probes the sensor ID instead.
    fn wait_sccb(self) -> Result<()> {
        for _ in 0..5 {
            if matches!(self.read(SCCB_STATUS)?, 0x00 | 0x04) {
                break;
            }
        }
        Ok(())
    }

    pub(crate) fn sensor_write(self, reg: u8, value: u8) -> Result<()> {
        self.write(SCCB_SUBADDR, reg)?;
        self.write(SCCB_WRITE, value)?;
        self.write(SCCB_OPERATION, OP_WRITE_3)?;
        self.wait_sccb()
    }

    pub(crate) fn sensor_read(self, reg: u8) -> Result<u8> {
        self.write(SCCB_SUBADDR, reg)?;
        self.write(SCCB_OPERATION, OP_WRITE_2)?;
        self.wait_sccb()?;
        self.write(SCCB_OPERATION, OP_READ_2)?;
        self.wait_sccb()?;
        self.read(SCCB_READ)
    }

    pub(crate) fn sensor_write_all(self, table: &[(u8, u8)]) -> Result<()> {
        table.iter().try_for_each(|&(r, v)| self.sensor_write(r, v))
    }

    /// The LED is a GPIO: bit 7 of 0x21 is its direction, of 0x23 its level.
    pub(crate) fn set_led(self, on: bool) -> Result<()> {
        let direction = self.read(0x21)? | 0x80;
        self.write(0x21, direction)?;
        let level = self.read(0x23)?;
        self.write(0x23, if on { level | 0x80 } else { level & !0x80 })?;
        if !on {
            let direction = self.read(0x21)?;
            self.write(0x21, direction & !0x80)?;
        }
        Ok(())
    }
}

/// OV7725 GAIN register for a linear 0..=63 setting: the upper two bits of the
/// setting select the coarse multiplier (bits 4..8 of the register), the lower
/// four add sixteenths.
pub(crate) fn gain_register(gain: u8) -> u8 {
    let gain = gain.min(63);
    let coarse = [0x00, 0x30, 0x70, 0xf0][usize::from(gain >> 4)];
    coarse | (gain & 0x0f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gain_encoding() {
        assert_eq!(gain_register(0x05), 0x05);
        assert_eq!(gain_register(0x15), 0x35);
        assert_eq!(gain_register(0x25), 0x75);
        assert_eq!(gain_register(0x35), 0xf5);
        assert_eq!(gain_register(255), 0xff);
    }
}
