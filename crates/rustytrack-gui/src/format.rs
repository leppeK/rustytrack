//! Text formatting that never changes the size of what it is shown in.

/// `v` right-aligned in exactly `width` characters, for monospace readouts.
pub fn fixed(v: f64, width: usize, precision: usize) -> String {
    let text = if v.is_finite() {
        // Avoid a flickering "-0.0".
        let half_step = 0.5 / 10f64.powi(precision as i32);
        let v = if v.abs() < half_step { 0.0 } else { v };
        format!("{v:.precision$}")
    } else {
        "–".to_owned()
    };
    if text.len() > width && v.is_finite() {
        return "#".repeat(width);
    }
    format!("{text:>width$}")
}

/// At most `max` characters, ending in "…" when something was cut.
pub fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// A plain-language version of an error message; unknown ones pass through.
pub fn friendly_error(raw: &str) -> String {
    let has = |s: &str| raw.contains(s);
    let text = if has("os error 16)") || has("Device or resource busy") {
        "Camera is in use by another program. Close it (or another rustytrack) and press Start."
    } else if has("os error 98)") || has("Address already in use") {
        "The network port is already in use. Is another tracker running?"
    } else if has("os error 19)") || has("No such device") {
        "The camera was disconnected. Plug it in again and press Start."
    } else if has("device not found") || has("no camera matching") {
        "Camera not found. Plug it in, or pick another one under Camera & Model."
    } else if has("os error 13)") {
        "Permission denied. Check that your user may access the device."
    } else {
        return raw.to_owned();
    };
    text.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_keeps_its_width() {
        for v in [0.0, -0.01, 3.25, -179.9, 1e12, f64::NAN, f64::INFINITY] {
            assert_eq!(fixed(v, 7, 1).chars().count(), 7, "{v}");
        }
        assert_eq!(fixed(-0.01, 6, 1), "   0.0");
        assert_eq!(fixed(-12.34, 7, 1), "  -12.3");
        assert_eq!(fixed(123456.0, 4, 0), "####");
    }

    #[test]
    fn truncate_counts_characters() {
        assert_eq!(truncate("héllo", 5), "héllo");
        assert_eq!(truncate("héllo world", 5), "héll…");
        assert_eq!(truncate("abc", 0), "…");
    }

    #[test]
    fn friendly_errors() {
        let busy = rt_core::Error::Io(std::io::Error::from_raw_os_error(16)).to_string();
        if cfg!(target_os = "linux") {
            assert!(friendly_error(&busy).starts_with("Camera is in use"));
        }
        assert!(friendly_error("input: Device or resource busy").starts_with("Camera is in use"));
        assert_eq!(friendly_error("something odd"), "something odd");
    }
}
