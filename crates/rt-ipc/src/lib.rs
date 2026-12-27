//! Daemon ⇄ client protocol.
//!
//! Transport: a local socket (Unix domain socket on Linux, named pipe on
//! Windows via `interprocess`). Each connection carries newline-delimited JSON:
//! one [`Request`] line from the client, one [`Response`] line back, then the
//! connection is closed.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use interprocess::ConnectWaitMode;
use interprocess::local_socket::{ConnectOptions, ListenerOptions, Name, Stream, prelude::*};
#[cfg(unix)]
use interprocess::local_socket::{GenericFilePath, ToFsName};
#[cfg(not(unix))]
use interprocess::local_socket::{GenericNamespaced, ToNsName};
use rt_core::{Error, Result};
use serde::{Deserialize, Serialize};

/// Commands a client can send to the daemon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    Status,
    /// Use the next valid raw pose as the zero reference.
    Center,
    SetEnabled(bool),
    ToggleEnabled,
    ToggleFrozen,
    LoadProfile {
        /// Profile name (in the profiles dir) or path to a `.toml` file.
        name_or_path: String,
    },
    ReloadProfile,
    Stop,
}

/// Daemon answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Response {
    Ok,
    Status(StatusInfo),
    Error(String),
}

/// Serializable mirror of the pipeline status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatusInfo {
    /// Raw (unfiltered, uncentred) pose: yaw, pitch, roll, x, y, z.
    pub raw: [f64; 6],
    /// Pose written to outputs.
    pub output: [f64; 6],
    pub tracking: bool,
    pub enabled: bool,
    pub frozen: bool,
    pub rate_hz: f64,
    pub latency_ms: f64,
    /// Name or path of the active profile, if known.
    pub profile: Option<String>,
}

/// Socket endpoint used when none is given: `$XDG_RUNTIME_DIR/rustytrack.sock`,
/// falling back to `/tmp/rustytrack-$UID.sock` on Unix and `rustytrack` (i.e.
/// `\\.\pipe\rustytrack`) on Windows.
pub fn default_endpoint() -> String {
    #[cfg(unix)]
    {
        if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
            return PathBuf::from(dir)
                .join("rustytrack.sock")
                .to_string_lossy()
                .into_owned();
        }
        let uid = std::fs::metadata("/proc/self")
            .map(|m| std::os::unix::fs::MetadataExt::uid(&m))
            .unwrap_or(0);
        format!("/tmp/rustytrack-{uid}.sock")
    }
    #[cfg(not(unix))]
    {
        "rustytrack".to_string()
    }
}

fn to_name(endpoint: &str) -> Result<Name<'_>> {
    #[cfg(unix)]
    let name = endpoint.to_fs_name::<GenericFilePath>();
    #[cfg(not(unix))]
    let name = endpoint.to_ns_name::<GenericNamespaced>();
    name.map_err(Error::Io)
}

/// Serves requests on a local socket until dropped.
///
/// Each connection is handled on its own thread; the handler is shared.
pub struct Server {
    endpoint: String,
    stop: Arc<std::sync::atomic::AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// Bind `endpoint` and start the accept loop. A stale socket file left by a
    /// crashed daemon is replaced; a live one makes this fail with
    /// `AddrInUse`. Callers should check with [`Client::connect`] first.
    pub fn bind<H>(endpoint: &str, handler: H) -> Result<Self>
    where
        H: Fn(Request) -> Response + Send + Sync + 'static,
    {
        let listener = ListenerOptions::new()
            .name(to_name(endpoint)?)
            .try_overwrite(true)
            .create_sync()?;
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let handler = Arc::new(handler);
        let flag = stop.clone();
        let thread = std::thread::Builder::new()
            .name("rt-ipc-accept".into())
            .spawn(move || {
                for conn in listener.incoming() {
                    if flag.load(std::sync::atomic::Ordering::SeqCst) {
                        break;
                    }
                    match conn {
                        Ok(stream) => {
                            let h = handler.clone();
                            let _ = std::thread::Builder::new()
                                .name("rt-ipc-conn".into())
                                .spawn(move || serve_connection(stream, &*h));
                        }
                        Err(e) => log::warn!("ipc accept: {e}"),
                    }
                }
            })?;
        Ok(Self {
            endpoint: endpoint.to_string(),
            stop,
            thread: Some(thread),
        })
    }

    /// Stop accepting connections and join the accept thread.
    pub fn shutdown(mut self) {
        self.close();
    }

    fn close(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        // Wake the blocking accept() with a throwaway connection.
        if let Ok(name) = to_name(&self.endpoint) {
            let _ = ConnectOptions::new().name(name).connect_sync();
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.close();
    }
}

fn serve_connection<H: Fn(Request) -> Response>(stream: Stream, handler: &H) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let response = match reader.read_line(&mut line) {
        Ok(0) => return,
        Ok(_) => match serde_json::from_str::<Request>(line.trim_end()) {
            Ok(req) => handler(req),
            Err(e) => Response::Error(format!("bad request: {e}")),
        },
        Err(e) => {
            log::debug!("ipc read: {e}");
            return;
        }
    };
    let mut text = serde_json::to_string(&response)
        .unwrap_or_else(|e| format!("{{\"error\":\"encode: {e}\"}}"));
    text.push('\n');
    let stream = reader.get_mut();
    if let Err(e) = stream
        .write_all(text.as_bytes())
        .and_then(|()| stream.flush())
    {
        log::debug!("ipc write: {e}");
    }
}

/// Client side of the protocol. Each [`Client::request`] uses a fresh
/// connection, so a `Client` can be kept around and reused.
#[derive(Debug, Clone)]
pub struct Client {
    endpoint: String,
    timeout: Duration,
}

impl Client {
    /// Default timeout for connecting and for a full request/response.
    pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(2);

    /// Client for the default endpoint. Fails if no daemon answers.
    pub fn connect() -> Result<Self> {
        Self::connect_to(&default_endpoint(), Self::DEFAULT_TIMEOUT)
    }

    /// Client for `endpoint`. Fails if no daemon answers within `timeout`.
    pub fn connect_to(endpoint: &str, timeout: Duration) -> Result<Self> {
        let client = Self {
            endpoint: endpoint.to_string(),
            timeout,
        };
        drop(client.open()?);
        Ok(client)
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    fn open(&self) -> Result<Stream> {
        let name = to_name(&self.endpoint)?;
        ConnectOptions::new()
            .name(name)
            .wait_mode(ConnectWaitMode::Timeout(self.timeout))
            .connect_sync()
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::TimedOut => Error::Timeout,
                _ => Error::Io(e),
            })
    }

    /// Send one request and wait for the response (bounded by the timeout).
    pub fn request(&self, req: &Request) -> Result<Response> {
        let mut text = serde_json::to_string(req).map_err(|e| Error::Other(e.to_string()))?;
        text.push('\n');
        let (tx, rx) = mpsc::channel();
        let stream = self.open()?;
        // Reads have no timeout in `interprocess`, so do the exchange on a
        // helper thread and give up after `self.timeout`.
        std::thread::Builder::new()
            .name("rt-ipc-request".into())
            .spawn(move || {
                let _ = tx.send(exchange(stream, text.as_bytes()));
            })?;
        match rx.recv_timeout(self.timeout) {
            Ok(r) => r,
            Err(_) => Err(Error::Timeout),
        }
    }
}

fn exchange(mut stream: Stream, request: &[u8]) -> Result<Response> {
    stream.write_all(request)?;
    stream.flush()?;
    let mut line = String::new();
    let n = BufReader::new(stream).read_line(&mut line)?;
    if n == 0 {
        return Err(Error::Other("connection closed without a response".into()));
    }
    serde_json::from_str(line.trim_end()).map_err(|e| Error::Other(format!("bad response: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_golden_json() {
        let cases = [
            (Request::Status, r#""status""#),
            (Request::Center, r#""center""#),
            (Request::SetEnabled(false), r#"{"set_enabled":false}"#),
            (Request::ToggleEnabled, r#""toggle_enabled""#),
            (Request::ToggleFrozen, r#""toggle_frozen""#),
            (
                Request::LoadProfile {
                    name_or_path: "war_thunder".into(),
                },
                r#"{"load_profile":{"name_or_path":"war_thunder"}}"#,
            ),
            (Request::ReloadProfile, r#""reload_profile""#),
            (Request::Stop, r#""stop""#),
        ];
        for (req, json) in cases {
            assert_eq!(serde_json::to_string(&req).unwrap(), json);
            assert_eq!(serde_json::from_str::<Request>(json).unwrap(), req);
        }
    }

    #[test]
    fn response_golden_json() {
        let status = Response::Status(StatusInfo {
            raw: [1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
            output: [0.0; 6],
            tracking: true,
            enabled: true,
            frozen: false,
            rate_hz: 60.0,
            latency_ms: 1.5,
            profile: Some("default".into()),
        });
        let json = r#"{"status":{"raw":[1.0,2.0,3.0,4.0,5.0,6.0],"output":[0.0,0.0,0.0,0.0,0.0,0.0],"tracking":true,"enabled":true,"frozen":false,"rate_hz":60.0,"latency_ms":1.5,"profile":"default"}}"#;
        assert_eq!(serde_json::to_string(&status).unwrap(), json);
        assert_eq!(serde_json::from_str::<Response>(json).unwrap(), status);

        assert_eq!(serde_json::to_string(&Response::Ok).unwrap(), r#""ok""#);
        let err = Response::Error("nope".into());
        assert_eq!(serde_json::to_string(&err).unwrap(), r#"{"error":"nope"}"#);
    }

    fn temp_endpoint(dir: &tempfile::TempDir) -> String {
        #[cfg(unix)]
        {
            dir.path().join("test.sock").to_string_lossy().into_owned()
        }
        #[cfg(not(unix))]
        {
            format!("rt-ipc-test-{}", std::process::id())
        }
    }

    #[test]
    fn roundtrip_over_socket() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = temp_endpoint(&dir);
        let server = Server::bind(&endpoint, |req| match req {
            Request::SetEnabled(on) => Response::Error(format!("enabled={on}")),
            Request::Status => Response::Ok,
            _ => Response::Error("unsupported".into()),
        })
        .unwrap();

        let client = Client::connect_to(&endpoint, Duration::from_secs(2)).unwrap();
        assert_eq!(client.request(&Request::Status).unwrap(), Response::Ok);
        assert_eq!(
            client.request(&Request::SetEnabled(true)).unwrap(),
            Response::Error("enabled=true".into())
        );
        assert_eq!(
            client.request(&Request::Stop).unwrap(),
            Response::Error("unsupported".into())
        );
        server.shutdown();
        assert!(Client::connect_to(&endpoint, Duration::from_millis(200)).is_err());
    }

    #[test]
    fn connect_fails_without_server() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = temp_endpoint(&dir);
        assert!(Client::connect_to(&endpoint, Duration::from_millis(200)).is_err());
    }
}
