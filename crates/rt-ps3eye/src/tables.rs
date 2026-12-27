//! Shape of the register tables, and the frame rates the driver offers.

use crate::Resolution;

/// `(register, value)`.
pub(crate) type RegWrite = (u8, u8);

/// `(fps, sensor 0x11, sensor 0x0d, bridge 0xe5)`.
#[cfg_attr(not(feature = "gpl-init-tables"), allow(dead_code))]
pub(crate) struct Rate(pub u32, pub u8, pub u8, pub u8);

#[cfg_attr(not(feature = "gpl-init-tables"), allow(dead_code))]
pub(crate) struct ModeTables {
    pub bridge: &'static [RegWrite],
    pub sensor: &'static [RegWrite],
    pub rates: &'static [Rate],
}

#[cfg_attr(not(feature = "gpl-init-tables"), allow(dead_code))]
pub(crate) struct Tables {
    pub bridge_init: &'static [RegWrite],
    pub sensor_init: &'static [RegWrite],
    pub vga: ModeTables,
    pub qvga: ModeTables,
}

impl Tables {
    pub(crate) fn mode(&self, resolution: Resolution) -> &ModeTables {
        match resolution {
            Resolution::Vga => &self.vga,
            Resolution::Qvga => &self.qvga,
        }
    }
}

pub(crate) fn get() -> rt_core::Result<&'static Tables> {
    #[cfg(feature = "gpl-init-tables")]
    {
        Ok(&crate::tables_gpl::TABLES)
    }
    #[cfg(not(feature = "gpl-init-tables"))]
    {
        Err(rt_core::Error::Unsupported(
            "PS3 Eye support needs the `gpl-init-tables` feature of rt-ps3eye".into(),
        ))
    }
}

const VGA_FPS: &[u32] = &[75, 60, 50, 40, 30, 25, 20, 15, 10, 8, 5, 3, 2];
const QVGA_FPS: &[u32] = &[
    187, 150, 137, 125, 100, 90, 75, 60, 50, 40, 37, 30, 17, 15, 12, 10, 7, 5, 3, 2,
];

impl Resolution {
    /// Supported frame rates, fastest first.
    pub fn supported_fps(self) -> &'static [u32] {
        match self {
            Resolution::Vga => VGA_FPS,
            Resolution::Qvga => QVGA_FPS,
        }
    }

    /// The supported frame rate closest to `fps`; ties go to the faster one.
    pub fn nearest_fps(self, fps: u32) -> u32 {
        let mut best = self.supported_fps()[0];
        for &candidate in self.supported_fps() {
            if candidate.abs_diff(fps) < best.abs_diff(fps) {
                best = candidate;
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fps_rounds_to_nearest() {
        assert_eq!(Resolution::Qvga.nearest_fps(1000), 187);
        assert_eq!(Resolution::Qvga.nearest_fps(120), 125);
        assert_eq!(Resolution::Vga.nearest_fps(187), 75);
        assert_eq!(Resolution::Vga.nearest_fps(0), 2);
        assert_eq!(Resolution::Vga.nearest_fps(55), 60);
    }

    #[cfg(feature = "gpl-init-tables")]
    #[test]
    fn rate_tables_match_advertised_fps() {
        let tables = get().unwrap();
        for res in [Resolution::Vga, Resolution::Qvga] {
            let fps: Vec<u32> = tables.mode(res).rates.iter().map(|r| r.0).collect();
            assert_eq!(fps, res.supported_fps());
        }
    }
}
