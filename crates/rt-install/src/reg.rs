//! Minimal editor for Wine's text registry format (`user.reg`, `system.reg`).
//!
//! Only the lines belonging to the value being changed are touched. Every
//! other byte of the file is preserved. Key headers look like
//! `[Software\\Foo] 1700000000`, values like `"Name"="C:\\path\\"`, and
//! backslashes and quotes are escaped inside both.

use std::time::{SystemTime, UNIX_EPOCH};

pub fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(e) = chars.next() {
                out.push(e);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Current Unix time in seconds, as written in key headers.
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn content(line: &str) -> &str {
    line.trim_end_matches(['\r', '\n'])
}

fn is_header(line: &str) -> bool {
    content(line).starts_with('[')
}

fn find_section(lines: &[&str], key: &str) -> Option<usize> {
    let want = format!("[{}]", escape(key));
    lines
        .iter()
        .position(|l| content(l).starts_with(&want) && is_header_end(&content(l)[want.len()..]))
}

fn is_header_end(rest: &str) -> bool {
    rest.is_empty() || rest.starts_with(' ')
}

fn section_end(lines: &[&str], header: usize) -> usize {
    (header + 1..lines.len())
        .find(|&i| is_header(lines[i]))
        .unwrap_or(lines.len())
}

fn value_prefix(name: &str) -> String {
    format!("\"{}\"=", escape(name))
}

fn find_value(lines: &[&str], start: usize, end: usize, name: &str) -> Option<usize> {
    let prefix = value_prefix(name);
    (start..end).find(|&i| content(lines[i]).starts_with(&prefix))
}

/// Reads a `REG_SZ` value. `None` if the key or value is missing or not a string.
pub fn get_string(text: &str, key: &str, name: &str) -> Option<String> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let h = find_section(&lines, key)?;
    let end = section_end(&lines, h);
    let v = find_value(&lines, h + 1, end, name)?;
    let raw = content(lines[v]).strip_prefix(&value_prefix(name))?;
    let inner = raw.strip_prefix('"')?.strip_suffix('"')?;
    Some(unescape(inner))
}

/// Sets a `REG_SZ` value, creating the key (with a `timestamp` header) and the
/// value if needed. Returns the text unchanged if the value already matches.
pub fn set_string(text: &str, key: &str, name: &str, value: &str, timestamp: u64) -> String {
    let value_line = format!("{}\"{}\"\n", value_prefix(name), escape(value));
    let mut lines: Vec<String> = text.split_inclusive('\n').map(String::from).collect();
    let refs: Vec<&str> = text.split_inclusive('\n').collect();

    let Some(h) = find_section(&refs, key) else {
        let mut out = text.to_string();
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&format!(
            "[{}] {}\n{}\n",
            escape(key),
            timestamp,
            value_line
        ));
        return out;
    };

    let end = section_end(&refs, h);
    if let Some(v) = find_value(&refs, h + 1, end, name) {
        if refs[v] == value_line {
            return text.to_string();
        }
        lines[v] = value_line;
    } else {
        if !lines[h].ends_with('\n') {
            lines[h].push('\n');
        }
        lines.insert(h + 1, value_line);
    }
    lines.concat()
}

/// Removes a value. If that leaves the key with no other entries, the key
/// header and its trailing blank lines are removed too.
pub fn remove_value(text: &str, key: &str, name: &str) -> String {
    let refs: Vec<&str> = text.split_inclusive('\n').collect();
    let Some(h) = find_section(&refs, key) else {
        return text.to_string();
    };
    let end = section_end(&refs, h);
    let Some(v) = find_value(&refs, h + 1, end, name) else {
        return text.to_string();
    };

    let mut drop = vec![false; refs.len()];
    drop[v] = true;
    let has_other = (h + 1..end).any(|i| i != v && !content(refs[i]).trim().is_empty());
    if !has_other {
        drop[h] = true;
        for (i, flag) in drop.iter_mut().enumerate().take(end).skip(h + 1) {
            if content(refs[i]).trim().is_empty() {
                *flag = true;
            }
        }
    }
    refs.iter()
        .zip(&drop)
        .filter(|(_, d)| !**d)
        .map(|(l, _)| *l)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "WINE REGISTRY Version 2\n;; All keys share a common root.\n#arch=win64\n\n[Software\\\\Other] 1700000000\n#time=1d9\n\"Name\"=\"x\"\n\n[Software\\\\Other\\\\Sub] 1700000001\n\"Num\"=dword:00000001\n\n";
    const KEY: &str = r"Software\NaturalPoint\NATURALPOINT\NPClient Location";
    const DIR: &str = r"C:\Program Files\rustytrack\";

    #[test]
    fn escape_roundtrip() {
        let s = r#"C:\a "b" \\"#;
        assert_eq!(unescape(&escape(s)), s);
        assert_eq!(escape(DIR), r"C:\\Program Files\\rustytrack\\");
    }

    #[test]
    fn inserts_new_key_at_end_and_preserves_rest() {
        let out = set_string(BASE, KEY, "Path", DIR, 42);
        assert!(out.starts_with(BASE));
        assert_eq!(
            &out[BASE.len()..],
            "[Software\\\\NaturalPoint\\\\NATURALPOINT\\\\NPClient Location] 42\n\"Path\"=\"C:\\\\Program Files\\\\rustytrack\\\\\"\n\n"
        );
        assert_eq!(get_string(&out, KEY, "Path").as_deref(), Some(DIR));
    }

    #[test]
    fn is_idempotent() {
        let once = set_string(BASE, KEY, "Path", DIR, 42);
        let twice = set_string(&once, KEY, "Path", DIR, 99);
        assert_eq!(once, twice);
    }

    #[test]
    fn updates_existing_value() {
        let once = set_string(BASE, KEY, "Path", DIR, 42);
        let out = set_string(&once, KEY, "Path", r"C:\other\", 42);
        assert_eq!(get_string(&out, KEY, "Path").as_deref(), Some(r"C:\other\"));
        assert_eq!(out.matches("\"Path\"=").count(), 1);
        assert_eq!(out.matches(&format!("[{}]", escape(KEY))).count(), 1);
    }

    #[test]
    fn inserts_value_into_existing_key() {
        let text = "[Software\\\\Freetrack\\\\FreeTrackClient] 5\n\"Other\"=\"y\"\n\n";
        let out = set_string(text, r"Software\Freetrack\FreeTrackClient", "Path", DIR, 9);
        assert_eq!(
            out,
            "[Software\\\\Freetrack\\\\FreeTrackClient] 5\n\"Path\"=\"C:\\\\Program Files\\\\rustytrack\\\\\"\n\"Other\"=\"y\"\n\n"
        );
    }

    #[test]
    fn does_not_match_prefix_of_other_key() {
        let text = "[Software\\\\NaturalPoint\\\\NATURALPOINT\\\\NPClient Location2] 1\n\"Path\"=\"no\"\n\n";
        assert_eq!(get_string(text, KEY, "Path"), None);
        let out = set_string(text, KEY, "Path", DIR, 2);
        assert!(out.contains(
            "[Software\\\\NaturalPoint\\\\NATURALPOINT\\\\NPClient Location2] 1\n\"Path\"=\"no\""
        ));
    }

    #[test]
    fn remove_restores_original_bytes() {
        let installed = set_string(BASE, KEY, "Path", DIR, 42);
        assert_eq!(remove_value(&installed, KEY, "Path"), BASE);
    }

    #[test]
    fn remove_restores_file_without_trailing_blank_line() {
        let base = "WINE REGISTRY Version 2\n[Software\\\\A] 1\n\"v\"=\"1\"\n";
        let installed = set_string(base, KEY, "Path", DIR, 42);
        assert_eq!(remove_value(&installed, KEY, "Path"), base);
    }

    #[test]
    fn remove_keeps_key_with_other_values() {
        let text = "[Software\\\\Freetrack\\\\FreeTrackClient] 5\n\"Other\"=\"y\"\n\"Path\"=\"C:\\\\x\\\\\"\n\n";
        let out = remove_value(text, r"Software\Freetrack\FreeTrackClient", "Path");
        assert_eq!(
            out,
            "[Software\\\\Freetrack\\\\FreeTrackClient] 5\n\"Other\"=\"y\"\n\n"
        );
    }

    #[test]
    fn get_string_reads_escaped_value() {
        let text = "[K\\\\Sub] 1\n\"Path\"=\"C:\\\\a\\\\\"\n";
        assert_eq!(
            get_string(text, "K\\Sub", "Path").as_deref(),
            Some("C:\\a\\")
        );
        assert_eq!(get_string(text, "K\\Sub", "Missing"), None);
    }

    #[test]
    fn remove_missing_is_noop() {
        assert_eq!(remove_value(BASE, KEY, "Path"), BASE);
    }
}
