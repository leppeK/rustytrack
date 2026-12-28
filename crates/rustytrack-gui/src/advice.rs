//! The setup assistant: turns tracker diagnostics into one actionable message.

use rt_pipeline::Status;
use rt_tracker_pt::{AeState, GOOD_CONFIDENCE, Stats};

/// Blobs above this suggest reflections; matches the tracker's own hint.
const MANY_BLOBS: usize = 6;
/// Saturated fraction of the frame that LEDs alone never reach.
const FLOODED: f32 = 0.02;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Good,
    Warn,
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Advice {
    pub level: Level,
    pub title: String,
    pub detail: String,
}

fn advice(level: Level, title: &str, detail: &str) -> Advice {
    Advice {
        level,
        title: title.to_owned(),
        detail: detail.to_owned(),
    }
}

pub struct Context<'a> {
    pub running: bool,
    pub starting: bool,
    /// Already in plain language.
    pub error: Option<&'a str>,
    pub status: Status,
    /// Camera diagnostics; `None` without a camera or before its first frame.
    pub stats: Option<Stats>,
}

pub fn assess(c: &Context) -> Advice {
    use Level::{Error, Good, Info, Warn};
    if let Some(e) = c.error {
        return advice(Error, "Something went wrong", e);
    }
    if c.starting {
        return advice(Info, "Starting…", "Opening the camera and outputs.");
    }
    if !c.running {
        return advice(
            Info,
            "Ready when you are",
            "Put on your clip, face the camera and press Start.",
        );
    }
    if !c.status.enabled {
        return advice(Warn, "Output is off", "Games receive a neutral head pose.");
    }
    if c.status.frozen {
        return advice(
            Info,
            "View is frozen",
            "Unfreeze to follow your head again.",
        );
    }
    let good = c.status.tracking && c.status.confidence >= GOOD_CONFIDENCE;
    if let Some(s) = c.stats
        && let Some(a) = camera_advice(&s, good)
    {
        return a;
    }
    if !c.status.tracking {
        return advice(
            Warn,
            "Looking for your head",
            "Make sure the tracker can see you.",
        );
    }
    if c.status.centre_pending {
        return advice(
            Info,
            "Hold still to centre",
            "Look straight at your screen for a moment.",
        );
    }
    if !good {
        return advice(
            Warn,
            "Tracking is shaky",
            "Check for reflections and that all LEDs face the camera.",
        );
    }
    advice(Good, "All good", "Tracking your head. Enjoy the flight!")
}

fn camera_advice(s: &Stats, good: bool) -> Option<Advice> {
    use Level::{Info, Warn};
    if !good && (s.rejected_large > 0 || s.saturated > FLOODED) {
        return Some(match s.ae {
            AeState::Adjusting | AeState::Searching => advice(
                Info,
                "LEDs too bright",
                "Lowering the exposure automatically, one moment.",
            ),
            _ => advice(
                Warn,
                "LEDs or background too bright",
                "Lower the exposure under Camera & Model, or block direct light.",
            ),
        });
    }
    if s.points_seen > MANY_BLOBS {
        return Some(advice(
            Warn,
            "Too many bright spots",
            "Remove reflections, lamps or windows behind you.",
        ));
    }
    if s.points_seen < 3 {
        let title = match s.points_seen {
            0 => "No LEDs visible".to_owned(),
            1 => "Only 1 LED visible".to_owned(),
            n => format!("Only {n} LEDs visible"),
        };
        let detail = if s.ae == AeState::Searching {
            "Searching for the right exposure. Keep the clip facing the camera."
        } else {
            "Check that the clip is powered and faces the camera."
        };
        return Some(Advice {
            level: Warn,
            title,
            detail: detail.to_owned(),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracking() -> Context<'static> {
        Context {
            running: true,
            starting: false,
            error: None,
            status: Status {
                tracking: true,
                enabled: true,
                confidence: 1.0,
                ..Default::default()
            },
            stats: Some(Stats {
                points_seen: 3,
                ..Default::default()
            }),
        }
    }

    #[test]
    fn picks_the_most_useful_message() {
        let mut c = tracking();
        assert_eq!(assess(&c).level, Level::Good);
        c.status.tracking = false;
        c.stats = Some(Stats {
            points_seen: 2,
            ..Default::default()
        });
        assert_eq!(assess(&c).title, "Only 2 LEDs visible");
        c.stats = Some(Stats {
            rejected_large: 1,
            ae: AeState::Adjusting,
            ..Default::default()
        });
        assert_eq!(assess(&c).title, "LEDs too bright");
        c.error = Some("boom");
        assert_eq!(assess(&c).level, Level::Error);
    }

    #[test]
    fn idle_without_tracking() {
        let mut c = tracking();
        c.running = false;
        assert_eq!(assess(&c).title, "Ready when you are");
    }
}
