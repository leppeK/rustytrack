//! Locating, extracting and loading the NaturalPoint firmware.
//!
//! No firmware ships with rustytrack. [`extract_firmware`] copies it out of
//! the user's own TrackIR installation by recognising each image through its
//! length and hashes. The method is linuxtrack's (`src/extract.c`,
//! `src/qt_gui/hashing.cpp`) and the table below is the firmware part of its
//! `src/qt_gui/spec.txt` (MIT, see the crate docs). It holds hashes only, no
//! NaturalPoint data.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use md5::{Digest, Md5};
use rt_core::{Error, Result};
use sha1::Sha1;

/// Bytes covered by the rolling checksum used to find candidates.
const WINDOW: usize = 32;
const MAX_FIRMWARE: u64 = 4 << 20;
const MAX_SCANNED: u64 = 512 << 20;

#[derive(Debug, Clone, Copy)]
struct Signature {
    name: &'static str,
    len: usize,
    /// [`window_checksum`] of the first [`WINDOW`] bytes.
    sum: u16,
    md5: &'static str,
    sha1: &'static str,
}

const SIGNATURES: [Signature; 3] = [
    Signature {
        name: "tir4.fw",
        len: 72743,
        sum: 33248,
        md5: "5aeebac5fd168abb71acd75fb89dc2b3",
        sha1: "bc4cbf49fa6d4e1c8006a5ce68193f0998ffe367",
    },
    Signature {
        name: "tir5.fw",
        len: 36076,
        sum: 50651,
        md5: "a140a72d76517a3904d07ec31c1389fc",
        sha1: "dd01a9508d4874340e585fa4e42499cfed1845f5",
    },
    Signature {
        name: "tir5v2.fw",
        len: 36145,
        sum: 63093,
        md5: "a2abd72e90decae4d3d4ba761b66e289",
        sha1: "de378aad436d0ff8d1affcfbd22ef530712c9237",
    },
];

/// Where firmware is looked for by default: `<data dir>/trackir`.
pub fn firmware_dir() -> Result<PathBuf> {
    Ok(rt_platform::data_dir()?.join("trackir"))
}

/// Reads `<dir>/<name>.gz`, or `<dir>/<name>` if there is no gzip file.
pub(crate) fn load(dir: &Path, name: &str) -> Result<Vec<u8>> {
    let gz = dir.join(format!("{name}.gz"));
    let mut out = Vec::new();
    if gz.is_file() {
        GzDecoder::new(fs::File::open(&gz)?)
            .take(MAX_FIRMWARE)
            .read_to_end(&mut out)?;
    } else if dir.join(name).is_file() {
        fs::File::open(dir.join(name))?
            .take(MAX_FIRMWARE)
            .read_to_end(&mut out)?;
    } else {
        return Err(Error::NotFound(format!(
            "TrackIR firmware {} (extract it from your TrackIR installation, see rt-trackir/README.md)",
            gz.display()
        )));
    }
    if out.is_empty() {
        return Err(Error::Config(format!("empty firmware file for {name}")));
    }
    Ok(out)
}

/// Searches a file, or a directory tree such as a `TrackIR5` installation,
/// for known firmware images and writes them gzipped to [`firmware_dir`].
/// Returns the files written; finding only some models' firmware is success.
///
/// The downloaded installer is compressed, so install it first (on Windows or
/// in a Wine prefix) and pass the installation directory.
pub fn extract_firmware(installer_or_dir: &Path) -> Result<Vec<PathBuf>> {
    extract_to(installer_or_dir, &firmware_dir()?, &SIGNATURES)
}

fn extract_to(source: &Path, dest: &Path, signatures: &[Signature]) -> Result<Vec<PathBuf>> {
    let mut wanted = signatures.to_vec();
    let mut written = Vec::new();
    if source.is_dir() {
        let mut dirs = vec![source.to_path_buf()];
        while let Some(dir) = dirs.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                // `file_type` does not follow symlinks, so this cannot loop.
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let path = entry.path();
                if kind.is_dir() {
                    // As linuxtrack: skip Wine's own `windows` directory.
                    if !entry.file_name().eq_ignore_ascii_case("windows") {
                        dirs.push(path);
                    }
                } else if kind.is_file() && !wanted.is_empty() && is_candidate(&path) {
                    scan(&path, dest, &mut wanted, &mut written)?;
                }
            }
        }
    } else {
        scan(source, dest, &mut wanted, &mut written)?;
    }
    if written.is_empty() {
        return Err(Error::NotFound(format!(
            "no known TrackIR firmware in {} (point at an installed TrackIR5 directory, not the downloaded installer)",
            source.display()
        )));
    }
    Ok(written)
}

fn is_candidate(path: &Path) -> bool {
    path.extension().is_some_and(|e| {
        ["dll", "exe", "dat"]
            .iter()
            .any(|x| e.eq_ignore_ascii_case(x))
    })
}

fn scan(
    path: &Path,
    dest: &Path,
    wanted: &mut Vec<Signature>,
    written: &mut Vec<PathBuf>,
) -> Result<()> {
    if fs::metadata(path)?.len() > MAX_SCANNED {
        return Ok(());
    }
    let data = fs::read(path)?;
    for (start, window) in data.windows(WINDOW).enumerate() {
        if wanted.is_empty() {
            break;
        }
        let sum = window_checksum(window);
        let found = wanted.iter().position(|s| {
            s.sum == sum
                && data
                    .get(start..start + s.len)
                    .is_some_and(|image| matches(s, image))
        });
        if let Some(i) = found {
            let s = wanted.swap_remove(i);
            fs::create_dir_all(dest)?;
            let out = dest.join(format!("{}.gz", s.name));
            let mut gz = GzEncoder::new(fs::File::create(&out)?, Compression::best());
            gz.write_all(&data[start..start + s.len])?;
            gz.finish()?;
            written.push(out);
        }
    }
    Ok(())
}

fn window_checksum(window: &[u8]) -> u16 {
    window.iter().fold(0u16, |mut sum, &b| {
        if sum & 0x8000 != 0 {
            sum ^= 3;
        }
        (sum << 2) ^ u16::from(b)
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn matches(s: &Signature, image: &[u8]) -> bool {
    hex(&Md5::digest(image)) == s.md5 && hex(&Sha1::digest(image)) == s.sha1
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!("rt-trackir-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn noise(len: usize, mut x: u32) -> Vec<u8> {
        (0..len)
            .map(|_| {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                (x >> 16) as u8
            })
            .collect()
    }

    fn fake(name: &'static str, image: &[u8]) -> Signature {
        let leak = |d: &[u8]| -> &'static str { hex(d).leak() };
        Signature {
            name,
            len: image.len(),
            sum: window_checksum(&image[..WINDOW]),
            md5: leak(&Md5::digest(image)),
            sha1: leak(&Sha1::digest(image)),
        }
    }

    #[test]
    fn finds_embedded_images_in_a_tree_and_loads_them() {
        let tmp = TempDir::new("extract");
        let (a, b) = (noise(500, 1), noise(300, 2));
        let install = tmp.0.join("TrackIR5");
        fs::create_dir_all(install.join("sub")).unwrap();
        let mut file = noise(1000, 3);
        file.extend(&a);
        file.extend(noise(77, 4));
        fs::write(install.join("one.dll"), &file).unwrap();
        fs::write(install.join("sub/two.dat"), &b).unwrap();

        let sigs = [
            fake("a.fw", &a),
            fake("b.fw", &b),
            fake("c.fw", &noise(64, 9)),
        ];
        let dest = tmp.0.join("out");
        let written = extract_to(&install, &dest, &sigs).unwrap();
        assert_eq!(written.len(), 2);
        assert_eq!(load(&dest, "a.fw").unwrap(), a);
        assert_eq!(load(&dest, "b.fw").unwrap(), b);
        assert!(matches!(load(&dest, "c.fw"), Err(Error::NotFound(_))));
    }

    #[test]
    fn truncated_or_altered_images_are_not_extracted() {
        let tmp = TempDir::new("reject");
        let a = noise(500, 1);
        let sigs = [fake("a.fw", &a)];
        let mut altered = a.clone();
        altered[400] ^= 1;
        for (name, data) in [("alt.exe", altered), ("cut.exe", a[..499].to_vec())] {
            let path = tmp.0.join(name);
            fs::write(&path, data).unwrap();
            assert!(extract_to(&path, &tmp.0.join("out"), &sigs).is_err());
        }
    }

    #[test]
    fn builtin_table_is_well_formed() {
        for s in SIGNATURES {
            assert_eq!((s.md5.len(), s.sha1.len()), (32, 40), "{}", s.name);
        }
    }
}
