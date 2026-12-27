//! Native Linux install for linuxtrack-compatible games (War Thunder native).
//!
//! The shim goes to `~/.local/lib/rustytrack/liblinuxtrack.so.0`. linuxtrack's
//! loader searches `<Prefix>/../lib/linuxtrack/liblinuxtrack.so.0` (research
//! doc, linuxtrack-war-thunder.md §2.1), so a symlink is placed at
//! `~/.local/lib/linuxtrack/` and `Prefix` is set to `~/.local/share`. The
//! launch option `LINUXTRACK_LIBS=<path> %command%` is returned as well; it is
//! tried first by the loader and does not depend on the config file.

use std::path::{Path, PathBuf};

use rt_core::Result;

pub const LIB_FILE: &str = "liblinuxtrack.so.0";
pub const CONF_BACKUP: &str = "linuxtrack1.conf.rustytrack.bak";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeInstall {
    pub library: PathBuf,
    pub config: PathBuf,
    /// Steam launch option, e.g. `LINUXTRACK_LIBS='/…/liblinuxtrack.so.0' %command%`.
    pub launch_option: String,
}

pub fn library_path(home: &Path) -> PathBuf {
    home.join(".local/lib/rustytrack").join(LIB_FILE)
}

fn link_path(home: &Path) -> PathBuf {
    home.join(".local/lib/linuxtrack").join(LIB_FILE)
}

fn prefix_value(home: &Path) -> PathBuf {
    home.join(".local/share")
}

pub fn config_path(home: &Path) -> PathBuf {
    home.join(".config/linuxtrack/linuxtrack1.conf")
}

/// Installs the shim and points linuxtrack's config at it. Other config keys
/// are untouched; the previous file is saved to `linuxtrack1.conf.rustytrack.bak`.
#[cfg(unix)]
pub fn install_native_linuxtrack(home: &Path, liblinuxtrack: &Path) -> Result<NativeInstall> {
    use std::fs;

    let library = library_path(home);
    fs::create_dir_all(library.parent().unwrap_or(home))?;
    fs::copy(liblinuxtrack, &library)?;

    let link = link_path(home);
    fs::create_dir_all(link.parent().unwrap_or(home))?;
    if fs::symlink_metadata(&link).is_ok() {
        fs::remove_file(&link)?;
    }
    std::os::unix::fs::symlink(&library, &link)?;

    let config = config_path(home);
    let existing = match fs::read_to_string(&config) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let text = existing.clone().unwrap_or_default();
    if let Some(prev) = &existing {
        let backup = config.with_file_name(CONF_BACKUP);
        if !backup.exists() {
            fs::write(&backup, prev)?;
        }
    }
    let new = ini::set(
        &text,
        "Global",
        "Prefix",
        &prefix_value(home).display().to_string(),
    );
    if new != text || existing.is_none() {
        fs::create_dir_all(config.parent().unwrap_or(home))?;
        fs::write(&config, new)?;
    }

    Ok(NativeInstall {
        launch_option: crate::launch::native_linuxtrack(&library),
        library,
        config,
    })
}

#[cfg(not(unix))]
pub fn install_native_linuxtrack(_home: &Path, _liblinuxtrack: &Path) -> Result<NativeInstall> {
    Err(rt_core::Error::Unsupported(
        "native linuxtrack install is Linux only".into(),
    ))
}

/// Reverses [`install_native_linuxtrack`]: removes the shim and symlink and
/// restores the previous `Prefix` value (from the backup, if there was one).
#[cfg(unix)]
pub fn uninstall_native_linuxtrack(home: &Path) -> Result<()> {
    use std::fs;

    for p in [library_path(home), link_path(home)] {
        if fs::symlink_metadata(&p).is_ok() {
            fs::remove_file(&p)?;
        }
    }
    let _ = fs::remove_dir(home.join(".local/lib/rustytrack"));

    let config = config_path(home);
    let Ok(text) = fs::read_to_string(&config) else {
        return Ok(());
    };
    let ours = prefix_value(home).display().to_string();
    if ini::get(&text, "Global", "Prefix").as_deref() != Some(ours.as_str()) {
        return Ok(());
    }
    let backup = config.with_file_name(CONF_BACKUP);
    let new = match fs::read_to_string(&backup)
        .ok()
        .and_then(|b| ini::get(&b, "Global", "Prefix"))
    {
        Some(prev) => ini::set(&text, "Global", "Prefix", &prev),
        None => ini::remove(&text, "Global", "Prefix"),
    };
    if new != text {
        fs::write(&config, new)?;
    }
    Ok(())
}

#[cfg(not(unix))]
pub fn uninstall_native_linuxtrack(_home: &Path) -> Result<()> {
    Err(rt_core::Error::Unsupported(
        "native linuxtrack install is Linux only".into(),
    ))
}

/// Minimal `key = "value"` INI editing for `linuxtrack1.conf`. Keys are matched
/// case-insensitively. Lines outside the edited key are preserved.
#[cfg_attr(not(unix), allow(dead_code))]
pub mod ini {
    fn content(line: &str) -> &str {
        line.trim_end_matches(['\r', '\n'])
    }

    fn header_name(line: &str) -> Option<&str> {
        let t = content(line).trim();
        t.strip_prefix('[')?.strip_suffix(']').map(str::trim)
    }

    fn key_value(line: &str) -> Option<(&str, &str)> {
        let t = content(line).trim();
        if t.starts_with(';') || t.starts_with('#') {
            return None;
        }
        let (k, v) = t.split_once('=')?;
        Some((k.trim(), v.trim()))
    }

    fn unquote(v: &str) -> &str {
        v.strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(v)
    }

    fn section_range(lines: &[&str], section: &str) -> Option<(usize, usize)> {
        let h = lines
            .iter()
            .position(|l| header_name(l).is_some_and(|n| n.eq_ignore_ascii_case(section)))?;
        let end = (h + 1..lines.len())
            .find(|&i| header_name(lines[i]).is_some())
            .unwrap_or(lines.len());
        Some((h, end))
    }

    fn key_index(lines: &[&str], start: usize, end: usize, key: &str) -> Option<usize> {
        (start..end)
            .find(|&i| key_value(lines[i]).is_some_and(|(k, _)| k.eq_ignore_ascii_case(key)))
    }

    pub fn get(text: &str, section: &str, key: &str) -> Option<String> {
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let (h, end) = section_range(&lines, section)?;
        let i = key_index(&lines, h + 1, end, key)?;
        key_value(lines[i]).map(|(_, v)| unquote(v).to_string())
    }

    pub fn set(text: &str, section: &str, key: &str, value: &str) -> String {
        let refs: Vec<&str> = text.split_inclusive('\n').collect();
        let mut lines: Vec<String> = refs.iter().map(|s| s.to_string()).collect();
        match section_range(&refs, section) {
            Some((h, end)) => match key_index(&refs, h + 1, end, key) {
                Some(i) => {
                    let spelled = key_value(refs[i]).map_or(key, |(k, _)| k);
                    let line = format!("{spelled} = \"{value}\"\n");
                    if refs[i] == line {
                        return text.to_string();
                    }
                    lines[i] = line;
                }
                None => {
                    let line = format!("{key} = \"{value}\"\n");
                    if !lines[h].ends_with('\n') {
                        lines[h].push('\n');
                    }
                    lines.insert(h + 1, line);
                }
            },
            None => {
                let mut out = text.to_string();
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str(&format!("\n[{section}]\n{key} = \"{value}\"\n"));
                return out;
            }
        }
        lines.concat()
    }

    pub fn remove(text: &str, section: &str, key: &str) -> String {
        let refs: Vec<&str> = text.split_inclusive('\n').collect();
        let Some((h, end)) = section_range(&refs, section) else {
            return text.to_string();
        };
        let Some(i) = key_index(&refs, h + 1, end, key) else {
            return text.to_string();
        };
        refs.iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .map(|(_, l)| *l)
            .collect()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn set_get_remove() {
            let base = "[TrackIR]\nModel = NP TrackClip\n\n[Global]\nlog = 1\n";
            let out = set(base, "Global", "Prefix", "/home/u/.local/share");
            assert_eq!(
                out,
                "[TrackIR]\nModel = NP TrackClip\n\n[Global]\nPrefix = \"/home/u/.local/share\"\nlog = 1\n"
            );
            assert_eq!(
                get(&out, "global", "prefix").as_deref(),
                Some("/home/u/.local/share")
            );
            assert_eq!(set(&out, "Global", "PREFIX", "/home/u/.local/share"), out);
            assert_eq!(remove(&out, "Global", "Prefix"), base);
        }

        #[test]
        fn existing_value_is_replaced_in_place() {
            let base = "[Global]\nPrefix = \"/usr\"\n; keep me\n[Default]\nx = 1\n";
            let out = set(base, "Global", "Prefix", "/new");
            assert_eq!(
                out,
                "[Global]\nPrefix = \"/new\"\n; keep me\n[Default]\nx = 1\n"
            );
        }

        #[test]
        fn appends_missing_section() {
            let out = set("[Default]\nx = 1", "Global", "Prefix", "/p");
            assert_eq!(out, "[Default]\nx = 1\n\n[Global]\nPrefix = \"/p\"\n");
        }

        #[test]
        fn remove_missing_is_noop() {
            let base = "[Global]\nlog = 1\n";
            assert_eq!(remove(base, "Global", "Prefix"), base);
            assert_eq!(remove(base, "Nope", "log"), base);
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn install_and_uninstall_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let src = home.join("build/liblinuxtrack.so.0");
        fs::create_dir_all(src.parent().unwrap()).unwrap();
        std::fs::write(&src, b"ELF").unwrap();

        let conf = config_path(home);
        std::fs::create_dir_all(conf.parent().unwrap()).unwrap();
        let original = "[Global]\nlog = 1\n\n[TrackIR]\nModel = NP TrackClip\n";
        std::fs::write(&conf, original).unwrap();

        let inst = install_native_linuxtrack(home, &src).unwrap();
        assert_eq!(
            inst.library,
            home.join(".local/lib/rustytrack/liblinuxtrack.so.0")
        );
        assert_eq!(std::fs::read(&inst.library).unwrap(), b"ELF");
        assert_eq!(
            std::fs::read(home.join(".local/lib/linuxtrack/liblinuxtrack.so.0")).unwrap(),
            b"ELF"
        );
        assert_eq!(
            inst.launch_option,
            format!("LINUXTRACK_LIBS='{}' %command%", inst.library.display())
        );
        let written = std::fs::read_to_string(&conf).unwrap();
        assert!(written.contains("Prefix = \""));
        assert!(written.contains("log = 1"));
        assert!(written.contains("Model = NP TrackClip"));
        assert_eq!(
            std::fs::read_to_string(conf.with_file_name(CONF_BACKUP)).unwrap(),
            original
        );

        install_native_linuxtrack(home, &src).unwrap();
        assert_eq!(std::fs::read_to_string(&conf).unwrap(), written);

        uninstall_native_linuxtrack(home).unwrap();
        assert_eq!(std::fs::read_to_string(&conf).unwrap(), original);
        assert!(!inst.library.exists());
        assert!(
            !home
                .join(".local/lib/linuxtrack/liblinuxtrack.so.0")
                .exists()
        );
    }

    #[test]
    fn fresh_home_creates_config_and_uninstall_removes_prefix() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let src = home.join("liblinuxtrack.so.0");
        std::fs::write(&src, b"ELF").unwrap();
        install_native_linuxtrack(home, &src).unwrap();
        let conf = config_path(home);
        assert_eq!(
            std::fs::read_to_string(&conf).unwrap(),
            format!(
                "\n[Global]\nPrefix = \"{}\"\n",
                home.join(".local/share").display()
            )
        );
        uninstall_native_linuxtrack(home).unwrap();
        assert_eq!(std::fs::read_to_string(&conf).unwrap(), "\n[Global]\n");
    }
}
