//! `rustytrack daemon`: headless pipeline plus the IPC server that the client
//! subcommands talk to.

use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};

use rt_core::{Error, Result};
use rt_ipc::{Client, Request, Response, Server, StatusInfo};
use rt_pipeline::{Command, Pipeline, PipelineHandle, Profile, Status};

use crate::{load_profile, profile_path};

struct Active {
    /// Name or path as given by the client (reused by `reload`).
    name: String,
    profile: Profile,
    handle: PipelineHandle,
}

struct State {
    active: Option<Active>,
    stop: mpsc::Sender<()>,
}

pub fn run(profile: Option<&str>) -> Result<()> {
    let endpoint = rt_ipc::default_endpoint();
    if Client::connect().is_ok() {
        return Err(Error::Other(format!(
            "a daemon is already running on {endpoint}"
        )));
    }

    let name = profile.unwrap_or("default").to_string();
    let profile = load_profile(profile)?;
    let handle = start(&profile)?;
    let (stop_tx, stop_rx) = mpsc::channel();
    let state = Arc::new(Mutex::new(State {
        active: Some(Active {
            name,
            profile,
            handle,
        }),
        stop: stop_tx.clone(),
    }));

    let shared = state.clone();
    let server = Server::bind(&endpoint, move |req| {
        handle_request(&mut lock(&shared), req)
    })?;

    let tx = stop_tx;
    ctrlc::set_handler(move || {
        let _ = tx.send(());
    })
    .map_err(|e| Error::Other(e.to_string()))?;

    log::info!("daemon listening on {endpoint}");
    let _ = stop_rx.recv();
    log::info!("shutting down");
    server.shutdown();
    let active = lock(&state).active.take();
    match active {
        Some(a) => a.handle.stop(),
        None => Ok(()),
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|p| p.into_inner())
}

fn start(profile: &Profile) -> Result<PipelineHandle> {
    Pipeline::from_profile(profile)?.spawn()
}

fn read_profile(name_or_path: &str) -> Result<Profile> {
    let path = profile_path(name_or_path)?;
    if !path.exists() {
        return Err(Error::Other(format!(
            "profile not found: {}",
            path.display()
        )));
    }
    log::info!("profile: {}", path.display());
    Profile::load(&path)
}

/// Replace the running pipeline with one built from `profile`. The old
/// pipeline is stopped first so devices and sockets are released. If the new
/// profile fails to start, the previous one is restarted.
fn switch(state: &mut State, name: String, profile: Profile) -> Result<()> {
    let previous = state.active.take().map(|a| {
        let old = (a.name.clone(), a.profile.clone());
        if let Err(e) = a.handle.stop() {
            log::warn!("previous pipeline: {e}");
        }
        old
    });
    match start(&profile) {
        Ok(handle) => {
            state.active = Some(Active {
                name,
                profile,
                handle,
            });
            Ok(())
        }
        Err(e) => {
            log::error!("profile {name}: {e}");
            if let Some((old_name, old_profile)) = previous {
                if let Ok(handle) = start(&old_profile) {
                    state.active = Some(Active {
                        name: old_name,
                        profile: old_profile,
                        handle,
                    });
                }
            }
            Err(e)
        }
    }
}

fn handle_request(state: &mut State, req: Request) -> Response {
    let result = match req {
        Request::Stop => {
            let _ = state.stop.send(());
            Ok(Response::Ok)
        }
        Request::LoadProfile { name_or_path } => read_profile(&name_or_path)
            .and_then(|p| switch(state, name_or_path, p))
            .map(|()| Response::Ok),
        Request::ReloadProfile => match state.active.as_ref().map(|a| a.name.clone()) {
            Some(name) => read_profile(&name)
                .and_then(|p| switch(state, name, p))
                .map(|()| Response::Ok),
            None => Err(Error::Other("no profile loaded".into())),
        },
        other => match state.active.as_ref() {
            Some(a) => pipeline_request(a, other),
            None => Err(Error::Other("no active pipeline".into())),
        },
    };
    result.unwrap_or_else(|e| Response::Error(e.to_string()))
}

fn pipeline_request(active: &Active, req: Request) -> Result<Response> {
    let h = &active.handle;
    if !h.is_running() {
        return Err(Error::Other("pipeline is not running".into()));
    }
    let cmd = match req {
        Request::Status => return Ok(Response::Status(status_info(h.status(), &active.name))),
        Request::Center => Command::Center,
        Request::SetEnabled(on) => Command::SetEnabled(on),
        Request::ToggleEnabled => Command::ToggleEnabled,
        Request::ToggleFrozen => Command::ToggleFrozen,
        _ => return Err(Error::Other("unsupported request".into())),
    };
    h.send(cmd);
    Ok(Response::Ok)
}

fn status_info(st: Status, profile: &str) -> StatusInfo {
    StatusInfo {
        raw: st.raw.0,
        output: st.output.0,
        tracking: st.tracking,
        enabled: st.enabled,
        frozen: st.frozen,
        rate_hz: st.rate_hz,
        latency_ms: st.latency.as_secs_f64() * 1e3,
        profile: Some(profile.to_string()),
    }
}
