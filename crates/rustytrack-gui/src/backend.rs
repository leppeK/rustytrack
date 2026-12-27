//! How the GUI talks to the tracker. Only the in-process pipeline exists for
//! now; a daemon client over IPC will be a second implementation.

use std::sync::mpsc::{self, Receiver, TryRecvError};

use rt_core::{Error, Result};
use rt_hotkeys::Binding;
use rt_pipeline::{
    Command, HotkeyBinding, Pipeline, PipelineHandle, PreviewHandle, Profile, Status,
};

pub enum Event {
    /// Tracking runs with this profile.
    Started(Box<Profile>),
    StartFailed(Error),
    /// Tracking ended without [`Backend::stop`].
    Exited(Result<()>),
}

pub trait Backend {
    /// Begins starting and returns at once; the outcome arrives as an [`Event`].
    /// Ignored while already starting.
    fn start(&mut self, profile: &Profile) -> Result<()>;
    /// Ignored while starting.
    fn stop(&mut self) -> Result<()>;
    /// Ignored while not running.
    fn send(&self, cmd: Command);
    fn status(&self) -> Status;
    fn is_starting(&self) -> bool;
    fn is_running(&self) -> bool;
    fn poll_event(&mut self) -> Option<Event>;
    /// Non-fatal problems of the running tracker.
    fn diagnostics(&self) -> Vec<String>;
    fn preview(&self) -> Option<PreviewHandle>;
    /// Replaces the global hotkeys. Ignored while not running.
    fn bind_hotkeys(&mut self, bindings: &[Binding]) -> Result<()>;
}

struct Running {
    // Declared first so hotkeys unbind before the pipeline stops.
    hotkeys: Option<HotkeyBinding>,
    hotkey_error: Option<String>,
    handle: PipelineHandle,
}

impl Running {
    fn bind(&mut self, bindings: &[Binding]) -> Result<()> {
        self.hotkeys = None;
        self.hotkey_error = None;
        match self.handle.bind_hotkeys(bindings) {
            Ok(h) => self.hotkeys = h,
            Err(e) => {
                self.hotkey_error = Some(format!("hotkeys disabled: {e}"));
                return Err(e);
            }
        }
        Ok(())
    }
}

type Started = Result<(Running, Box<Profile>)>;

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Starting(Receiver<Started>),
    Running(Box<Running>),
}

#[derive(Default)]
pub struct LocalBackend {
    state: State,
}

/// Opening a camera can take a while, so this runs off the UI thread.
fn launch(profile: Box<Profile>) -> Started {
    let handle = Pipeline::from_profile(&profile)?.spawn()?;
    let mut running = Running {
        hotkeys: None,
        hotkey_error: None,
        handle,
    };
    // A failure is kept in `hotkey_error`; tracking works without hotkeys.
    let _ = running.bind(&profile.hotkeys);
    Ok((running, profile))
}

impl LocalBackend {
    fn running(&self) -> Option<&Running> {
        match &self.state {
            State::Running(r) => Some(r),
            _ => None,
        }
    }
}

impl Backend for LocalBackend {
    fn start(&mut self, profile: &Profile) -> Result<()> {
        if self.is_starting() {
            return Ok(());
        }
        self.stop()?;
        let (tx, rx) = mpsc::channel();
        let profile = Box::new(profile.clone());
        std::thread::Builder::new()
            .name("rustytrack-start".into())
            .spawn(move || {
                // If the GUI is gone, dropping the result stops the pipeline.
                let _ = tx.send(launch(profile));
            })?;
        self.state = State::Starting(rx);
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        if self.is_starting() {
            return Ok(());
        }
        match std::mem::take(&mut self.state) {
            State::Running(r) => {
                drop(r.hotkeys);
                r.handle.stop()
            }
            _ => Ok(()),
        }
    }

    fn send(&self, cmd: Command) {
        if let Some(r) = self.running() {
            r.handle.send(cmd);
        }
    }

    fn status(&self) -> Status {
        self.running()
            .map(|r| r.handle.status())
            .unwrap_or_default()
    }

    fn is_starting(&self) -> bool {
        matches!(self.state, State::Starting(_))
    }

    fn is_running(&self) -> bool {
        self.running().is_some()
    }

    fn poll_event(&mut self) -> Option<Event> {
        match &self.state {
            State::Idle => None,
            State::Starting(rx) => {
                let result = match rx.try_recv() {
                    Ok(r) => r,
                    Err(TryRecvError::Empty) => return None,
                    Err(TryRecvError::Disconnected) => {
                        Err(Error::Other("start thread panicked".into()))
                    }
                };
                Some(match result {
                    Ok((running, profile)) => {
                        self.state = State::Running(Box::new(running));
                        Event::Started(profile)
                    }
                    Err(e) => {
                        self.state = State::Idle;
                        Event::StartFailed(e)
                    }
                })
            }
            State::Running(r) if r.handle.is_running() => None,
            State::Running(_) => Some(Event::Exited(self.stop())),
        }
    }

    fn diagnostics(&self) -> Vec<String> {
        let Some(r) = self.running() else {
            return Vec::new();
        };
        let mut out = r.handle.diagnostics();
        out.extend(r.hotkey_error.clone());
        out
    }

    fn preview(&self) -> Option<PreviewHandle> {
        self.running()?.handle.preview()
    }

    fn bind_hotkeys(&mut self, bindings: &[Binding]) -> Result<()> {
        match &mut self.state {
            State::Running(r) => r.bind(bindings),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rt_pipeline::profile::InputConfig;
    use std::time::{Duration, Instant};

    fn wait(b: &mut LocalBackend) -> Event {
        let start = Instant::now();
        loop {
            if let Some(e) = b.poll_event() {
                return e;
            }
            assert!(start.elapsed() < Duration::from_secs(5), "timed out");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn udp(bind: &str) -> Profile {
        Profile {
            input: InputConfig::Udp(rt_udp::UdpInputConfig { bind: bind.into() }),
            outputs: Vec::new(),
            ..Default::default()
        }
    }

    #[test]
    fn starts_in_the_background_and_reports_failure() {
        let mut b = LocalBackend::default();
        b.start(&udp("127.0.0.1:0")).unwrap();
        assert!(b.is_starting() && !b.is_running());
        assert!(matches!(wait(&mut b), Event::Started(_)));
        assert!(b.is_running());
        b.stop().unwrap();
        b.start(&udp("nonsense")).unwrap();
        assert!(matches!(wait(&mut b), Event::StartFailed(_)));
        assert!(!b.is_running() && !b.is_starting());
    }
}
