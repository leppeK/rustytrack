//! How the GUI talks to the tracker. Only the in-process pipeline exists for
//! now; a daemon client over IPC will be a second implementation.

use rt_core::Result;
use rt_pipeline::{Command, Pipeline, PipelineHandle, Profile, Status};

pub trait Backend {
    fn start(&mut self, profile: &Profile) -> Result<()>;
    fn stop(&mut self) -> Result<()>;
    /// Ignored while not running.
    fn send(&self, cmd: Command);
    fn status(&self) -> Status;
    fn is_running(&self) -> bool;
    /// `Some` once if tracking ended without [`Backend::stop`].
    fn poll_exit(&mut self) -> Option<Result<()>>;
}

#[derive(Default)]
pub struct LocalBackend {
    handle: Option<PipelineHandle>,
}

impl Backend for LocalBackend {
    fn start(&mut self, profile: &Profile) -> Result<()> {
        self.stop()?;
        self.handle = Some(Pipeline::from_profile(profile)?.spawn()?);
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        self.handle.take().map_or(Ok(()), PipelineHandle::stop)
    }

    fn send(&self, cmd: Command) {
        if let Some(h) = &self.handle {
            h.send(cmd);
        }
    }

    fn status(&self) -> Status {
        self.handle
            .as_ref()
            .map(PipelineHandle::status)
            .unwrap_or_default()
    }

    fn is_running(&self) -> bool {
        self.handle.is_some()
    }

    fn poll_exit(&mut self) -> Option<Result<()>> {
        if self.handle.as_ref()?.is_running() {
            return None;
        }
        self.handle.take().map(PipelineHandle::stop)
    }
}
