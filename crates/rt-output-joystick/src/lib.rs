//! Virtual 6-axis joystick output.
//!
//! Linux: a uinput device created with the `evdev` crate. Axis mapping:
//! X = yaw, Y = pitch, Z = roll, RX = x, RY = y, RZ = z. Rotations are scaled by
//! `rot_range_deg` and translations by `pos_range_cm`; values beyond the range
//! are clamped. The device also exposes one button (`BTN_TRIGGER`) so games and
//! SDL recognise it as a joystick.
//!
//! Other platforms: stub returning `Error::Unsupported` (ViGEm/vJoy pending).

use rt_core::Pose;
use serde::{Deserialize, Serialize};

/// Full-scale absolute axis value; the device range is `-AXIS_MAX..=AXIS_MAX`.
pub const AXIS_MAX: i32 = 32767;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct JoystickConfig {
    /// Rotation (degrees) that maps to full axis deflection.
    pub rot_range_deg: f64,
    /// Translation (centimetres) that maps to full axis deflection.
    pub pos_range_cm: f64,
}

impl Default for JoystickConfig {
    fn default() -> Self {
        Self {
            rot_range_deg: 180.0,
            pos_range_cm: 50.0,
        }
    }
}

/// Scale `value` so that `±range` maps to `±AXIS_MAX`, clamping at the limits.
/// A non-positive or non-finite `range` yields 0.
pub fn scale_axis(value: f64, range: f64) -> i32 {
    if range.is_nan() || range <= 0.0 || !value.is_finite() {
        return 0;
    }
    let scaled = (value / range).clamp(-1.0, 1.0) * AXIS_MAX as f64;
    scaled.round() as i32
}

/// Scaled axis values in device order: X, Y, Z, RX, RY, RZ.
fn scale_pose(pose: &Pose, config: &JoystickConfig) -> [i32; 6] {
    [
        scale_axis(pose.yaw(), config.rot_range_deg),
        scale_axis(pose.pitch(), config.rot_range_deg),
        scale_axis(pose.roll(), config.rot_range_deg),
        scale_axis(pose.x(), config.pos_range_cm),
        scale_axis(pose.y(), config.pos_range_cm),
        scale_axis(pose.z(), config.pos_range_cm),
    ]
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{AXIS_MAX, JoystickConfig, scale_pose};
    use evdev::uinput::VirtualDevice;
    use evdev::{
        AbsInfo, AbsoluteAxisCode, AttributeSet, EventType, InputEvent, KeyCode, UinputAbsSetup,
    };
    use rt_core::{Error, Output, Pose, Result};

    const DEVICE_NAME: &str = "rustytrack virtual joystick";
    const AXES: [AbsoluteAxisCode; 6] = [
        AbsoluteAxisCode::ABS_X,
        AbsoluteAxisCode::ABS_Y,
        AbsoluteAxisCode::ABS_Z,
        AbsoluteAxisCode::ABS_RX,
        AbsoluteAxisCode::ABS_RY,
        AbsoluteAxisCode::ABS_RZ,
    ];

    pub struct JoystickOutput {
        device: VirtualDevice,
        config: JoystickConfig,
        last: Option<[i32; 6]>,
    }

    impl JoystickOutput {
        /// Create the uinput device. Requires write access to `/dev/uinput`.
        pub fn new(config: JoystickConfig) -> Result<Self> {
            let mut keys = AttributeSet::<KeyCode>::new();
            keys.insert(KeyCode::BTN_TRIGGER);

            let mut builder = VirtualDevice::builder()?
                .name(DEVICE_NAME)
                .with_keys(&keys)?;
            for axis in AXES {
                let info = AbsInfo::new(0, -AXIS_MAX, AXIS_MAX, 0, 0, 0);
                builder = builder.with_absolute_axis(&UinputAbsSetup::new(axis, info))?;
            }
            let device = builder
                .build()
                .map_err(|e| Error::Device(format!("cannot create uinput device: {e}")))?;
            Ok(Self {
                device,
                config,
                last: None,
            })
        }
    }

    impl Output for JoystickOutput {
        fn name(&self) -> &str {
            DEVICE_NAME
        }

        fn write(&mut self, pose: &Pose) -> Result<()> {
            let values = scale_pose(pose, &self.config);
            if self.last == Some(values) {
                return Ok(());
            }
            let mut events = [InputEvent::new(EventType::ABSOLUTE.0, 0, 0); 6];
            let mut n = 0;
            for (i, (axis, value)) in AXES.iter().zip(values).enumerate() {
                if self.last.is_some_and(|l| l[i] == value) {
                    continue;
                }
                events[n] = InputEvent::new(EventType::ABSOLUTE.0, axis.0, value);
                n += 1;
            }
            // `emit` appends the SYN_REPORT terminating the batch.
            self.device.emit(&events[..n])?;
            self.last = Some(values);
            Ok(())
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Needs `/dev/uinput` access (e.g. udev rule, or run as root).
        #[test]
        #[ignore = "requires /dev/uinput"]
        fn creates_device_and_writes_pose() {
            let mut joy = JoystickOutput::new(JoystickConfig::default()).unwrap();
            joy.write(&Pose::new(10.0, -5.0, 2.0, 1.0, 0.0, -3.0))
                .unwrap();
            joy.write(&Pose::new(10.0, -5.0, 2.0, 1.0, 0.0, -3.0))
                .unwrap();
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux::JoystickOutput;

#[cfg(not(target_os = "linux"))]
mod stub {
    use super::JoystickConfig;
    use rt_core::{Error, Output, Pose, Result};

    pub struct JoystickOutput;

    impl JoystickOutput {
        pub fn new(_config: JoystickConfig) -> Result<Self> {
            Err(Error::Unsupported(
                "ViGEm/vJoy backend not yet implemented".to_string(),
            ))
        }
    }

    impl Output for JoystickOutput {
        fn name(&self) -> &str {
            "virtual joystick (unsupported)"
        }

        fn write(&mut self, _pose: &Pose) -> Result<()> {
            Err(Error::Unsupported(
                "ViGEm/vJoy backend not yet implemented".to_string(),
            ))
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub use stub::JoystickOutput;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_axis_maps_range_to_full_scale() {
        assert_eq!(scale_axis(0.0, 180.0), 0);
        assert_eq!(scale_axis(180.0, 180.0), AXIS_MAX);
        assert_eq!(scale_axis(-180.0, 180.0), -AXIS_MAX);
        assert_eq!(scale_axis(90.0, 180.0), AXIS_MAX / 2 + 1);
    }

    #[test]
    fn scale_axis_clamps_out_of_range() {
        assert_eq!(scale_axis(1000.0, 50.0), AXIS_MAX);
        assert_eq!(scale_axis(-1000.0, 50.0), -AXIS_MAX);
    }

    #[test]
    fn scale_axis_rejects_bad_input() {
        assert_eq!(scale_axis(10.0, 0.0), 0);
        assert_eq!(scale_axis(10.0, -5.0), 0);
        assert_eq!(scale_axis(f64::NAN, 50.0), 0);
    }

    #[test]
    fn scale_pose_uses_device_order() {
        let cfg = JoystickConfig {
            rot_range_deg: 100.0,
            pos_range_cm: 10.0,
        };
        let v = scale_pose(&Pose::new(100.0, 0.0, -100.0, 10.0, 0.0, -10.0), &cfg);
        assert_eq!(v, [AXIS_MAX, 0, -AXIS_MAX, AXIS_MAX, 0, -AXIS_MAX]);
        let v = scale_pose(&Pose::new(0.0, 100.0, 0.0, 0.0, 0.0, 0.0), &cfg);
        assert_eq!(v[1], AXIS_MAX);
    }
}
