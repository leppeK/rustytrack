use super::*;

#[derive(Default)]
struct Fake {
    sent: Vec<Vec<u8>>,
    loaded: bool,
    cksum: u16,
    cfg_flag: u8,
    pending: Option<Vec<u8>>,
    upload: Vec<u8>,
}

impl Transport for Fake {
    fn send(&mut self, data: &[u8]) -> Result<()> {
        self.sent.push(data.to_vec());
        match data[0] {
            0x1d => {
                let [hi, lo] = self.cksum.to_be_bytes();
                let loaded = u8::from(self.loaded);
                self.pending = Some(vec![7, 0x20, 0, loaded, hi, lo, self.cfg_flag]);
            }
            0x17 => self.pending = Some(vec![0x14, 0x40, 0]),
            0x1c => {
                assert_eq!(usize::from(data[1]), data.len() - 2);
                assert!(data.len() <= 62);
                self.upload.extend_from_slice(&data[2..]);
                self.loaded = true;
                self.cksum = firmware_checksum(&self.upload);
                self.cfg_flag = 1;
            }
            0x20 => self.cfg_flag = 2,
            _ => {}
        }
        Ok(())
    }

    fn recv(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize> {
        assert!(!timeout.is_zero());
        Ok(self.pending.take().map_or(0, |p| {
            buf[..p.len()].copy_from_slice(&p);
            p.len()
        }))
    }

    fn sleep(&mut self, _: Duration) {}
}

const SETTINGS: Settings = Settings {
    threshold: 140,
    ir_led: true,
    ir_brightness: 7,
    status_led: true,
    status_brightness: 0,
};

fn camera(model: Model) -> Camera<Fake> {
    Camera::new(Fake::default(), model, SETTINGS, 7)
}

#[test]
fn checksum_matches_reference_algorithm() {
    assert_eq!(firmware_checksum(&[]), 0);
    // (0 + 1) ^ 0x10 = 0x11; (0x11 + 0xff) ^ 0xff0 = 0x110 ^ 0xff0.
    assert_eq!(firmware_checksum(&[0x01]), 0x11);
    assert_eq!(firmware_checksum(&[0x01, 0xff]), 0x0ee0);
}

#[test]
fn status_parsing() {
    let s = parse_status(&[7, 0x20, 0, 1, 0x12, 0x34, 2]).unwrap();
    assert_eq!((s.fw_loaded, s.fw_cksum, s.cfg_flag), (true, 0x1234, 2));
    assert!(parse_status(&[7, 0x40, 0, 1, 0, 0, 2]).is_none());
    assert!(parse_status(&[7, 0x20]).is_none());
}

#[test]
fn tir4_uploads_once_and_starts() {
    let firmware: Vec<u8> = (0..150).collect();
    let mut cam = camera(Model::Tir4);
    cam.init(Some(&firmware)).unwrap();
    assert_eq!(cam.io.upload, firmware);
    assert!(cam.io.sent.contains(&vec![0x14, 0x00]));
    assert_eq!(cam.io.sent.last().unwrap(), &[0x15, 140, 0x01, 0x00]);

    // Already loaded with a matching checksum: no second upload.
    cam.io.sent.clear();
    cam.init(Some(&firmware)).unwrap();
    assert!(cam.io.sent.iter().all(|p| p[0] != 0x1c));
}

#[test]
fn tir5_uploads_and_verifies_checksum() {
    let mut cam = camera(Model::Tir5);
    cam.init(Some(&[1, 2, 3])).unwrap();
    assert!(cam.fw_checksum_ok);
    assert!(cam.io.sent.contains(&vec![0x1c, 3, 1, 2, 3]));
    assert!(cam.io.sent.contains(&vec![0x19, 0x04, 0x10, 0, 0x22]));
}

#[test]
fn missing_firmware_is_an_error() {
    assert!(matches!(
        camera(Model::Tir5).init(None),
        Err(Error::Config(_))
    ));
}

fn unscramble(mut p: [u8; 24]) -> [u8; 24] {
    let r = p[17];
    p[0] ^= 0x69 ^ p[usize::from(r >> 4)] ^ p[usize::from(r & 0x0F)];
    p
}

#[test]
fn v3_commands_round_trip() {
    for seed in 1..200 {
        let mut rng = Rng::new(seed);
        let p = v3_packet4(&mut rng, [0x19, 0x05, 0x01, 0x2c]);
        let r = p[17];
        assert!(r >> 4 != 0 && r & 0x0F != 0);
        let q = unscramble(p);
        let i = usize::from((q[1] & 8) | (q[2] & 4) | (q[3] & 2) | (q[4] & 1));
        // Byte 17 is rewritten after scrambling and never carries payload.
        assert_eq!(q[0], 0x19);
        assert_eq!(
            [q[i] ^ q[16], q[i - 1] ^ q[19], q[i + 1] ^ q[18]],
            [0x05, 0x01, 0x2c]
        );

        let q = unscramble(v3_packet2(&mut rng, 0x1A, 0x07));
        let i = usize::from((q[1] & 8) | (q[2] & 4) | (q[3] & 2) | (q[4] & 1));
        assert_eq!(q[0], 0x1A);
        assert_eq!((q[i] ^ q[16]) >> 4, 0x07);
    }
}
