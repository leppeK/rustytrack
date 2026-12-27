use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

mod term;

use clap::{Parser, Subcommand};
use rt_core::{Error, Pose, Result};
use rt_ipc::{Client, Request, Response, StatusInfo};
use rt_pipeline::profile::{InputConfig, OutputConfig};
use rt_pipeline::{Command, Pipeline, Profile};

mod daemon;

#[derive(Parser)]
#[command(name = "rustytrack", version, about)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List cameras.
    Cams,
    /// Run tracking in the foreground.
    ///
    /// Type `c` (centre), `t` (toggle), `f` (freeze) or `q` (quit) + Enter.
    Run {
        /// Profile name (in the profiles dir) or path to a .toml file.
        #[arg(short, long)]
        profile: Option<String>,
        /// Override the camera device (e.g. /dev/video2).
        #[arg(long)]
        camera: Option<String>,
        /// Read poses from opentrack UDP instead of a camera (e.g. 0.0.0.0:4242).
        #[arg(long, conflicts_with = "camera")]
        udp_in: Option<String>,
        /// Add an opentrack UDP output (e.g. 127.0.0.1:4242).
        #[arg(long)]
        udp: Vec<String>,
        /// Add a virtual joystick output.
        #[arg(long)]
        joystick: bool,
        /// Print the pose continuously.
        #[arg(long)]
        print: bool,
    },
    /// Manage profiles.
    Profile {
        #[command(subcommand)]
        cmd: ProfileCmd,
    },
    /// Show what games see in the shared pose file.
    Watch,
    /// Run headless with an IPC server for the client commands below.
    Daemon {
        /// Profile name (in the profiles dir) or path to a .toml file.
        #[arg(short, long)]
        profile: Option<String>,
    },
    /// Re-centre the head on the next valid pose (daemon).
    Center,
    /// Toggle output on/off (daemon).
    Toggle,
    /// Freeze or unfreeze the output pose (daemon).
    Freeze,
    /// Print the daemon's pose and rate (daemon).
    Status {
        /// Keep printing until interrupted.
        #[arg(short, long)]
        follow: bool,
    },
    /// Switch the daemon to another profile (daemon).
    Load {
        /// Profile name or path to a .toml file.
        profile: String,
    },
    /// Stop the daemon.
    Stop,
}

#[derive(Subcommand)]
enum ProfileCmd {
    /// Write a default profile.
    Init {
        #[arg(default_value = "default")]
        name: String,
        #[arg(long)]
        force: bool,
    },
    /// List profiles.
    List,
    /// Print the path of the profiles directory.
    Dir,
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    if let Err(e) = run(Cli::parse()) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<()> {
    match cli.cmd {
        Cmd::Cams => cams(),
        Cmd::Run {
            profile,
            camera,
            udp_in,
            udp,
            joystick,
            print,
        } => {
            let mut p = load_profile(profile.as_deref())?;
            if let Some(dev) = camera {
                if let InputConfig::Point { camera, .. } = &mut p.input {
                    camera.device = dev;
                }
            }
            if let Some(bind) = udp_in {
                p.input = InputConfig::Udp(rt_udp::UdpInputConfig { bind });
            }
            for address in udp {
                p.outputs
                    .push(OutputConfig::Udp(rt_udp::UdpOutputConfig { address }));
            }
            if joystick {
                p.outputs.push(OutputConfig::Joystick(Default::default()));
            }
            track(&p, print)
        }
        Cmd::Profile { cmd } => profile_cmd(cmd),
        Cmd::Watch => watch(),
        Cmd::Daemon { profile } => daemon::run(profile.as_deref()),
        Cmd::Center => send(Request::Center),
        Cmd::Toggle => send(Request::ToggleEnabled),
        Cmd::Freeze => send(Request::ToggleFrozen),
        Cmd::Status { follow } => status(follow),
        Cmd::Load { profile } => send(Request::LoadProfile {
            name_or_path: profile,
        }),
        Cmd::Stop => send(Request::Stop),
    }
}

fn request(req: &Request) -> Result<Response> {
    let client = Client::connect().map_err(|e| {
        Error::Other(format!(
            "no daemon at {} ({e}); start one with `rustytrack daemon`",
            rt_ipc::default_endpoint()
        ))
    })?;
    match client.request(req)? {
        Response::Error(msg) => Err(Error::Other(msg)),
        r => Ok(r),
    }
}

fn send(req: Request) -> Result<()> {
    request(&req).map(|_| ())
}

fn status(follow: bool) -> Result<()> {
    loop {
        match request(&Request::Status)? {
            Response::Status(s) => println!("{}", fmt_status(&s)),
            other => return Err(Error::Other(format!("unexpected response: {other:?}"))),
        }
        if !follow {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn fmt_status(s: &StatusInfo) -> String {
    format!(
        "{} {}  {:5.0} Hz  {:4.1} ms {}{}  profile {}",
        if s.tracking { "●" } else { "○" },
        fmt_pose(&Pose(s.output)),
        s.rate_hz,
        s.latency_ms,
        if s.enabled { "" } else { "[off]" },
        if s.frozen { "[frozen]" } else { "" },
        s.profile.as_deref().unwrap_or("-"),
    )
}

fn cams() -> Result<()> {
    for d in rt_camera::list_devices()? {
        println!("{}  {} ({})", d.path, d.name, d.driver);
        for f in &d.formats {
            let modes: Vec<String> = f
                .sizes
                .iter()
                .map(|s| {
                    let fps: Vec<String> = s
                        .intervals
                        .iter()
                        .map(|i| format!("{:.0}", i.fps()))
                        .collect();
                    format!("{}x{}@{}", s.width, s.height, fps.join("/"))
                })
                .collect();
            println!(
                "    {}: {}",
                String::from_utf8_lossy(&f.fourcc),
                modes.join(" ")
            );
        }
    }
    Ok(())
}

fn profile_path(name: &str) -> Result<PathBuf> {
    let p = PathBuf::from(name);
    if p.extension().is_some() || p.components().count() > 1 {
        return Ok(p);
    }
    Ok(rt_platform::profiles_dir()?.join(format!("{name}.toml")))
}

fn load_profile(name: Option<&str>) -> Result<Profile> {
    let path = profile_path(name.unwrap_or("default"))?;
    if path.exists() {
        log::info!("profile: {}", path.display());
        Profile::load(&path)
    } else if name.is_none() {
        log::info!("no default profile, using built-in defaults (`rustytrack profile init`)");
        Ok(Profile::default())
    } else {
        Err(Error::NotFound(path.display().to_string()))
    }
}

fn profile_cmd(cmd: ProfileCmd) -> Result<()> {
    match cmd {
        ProfileCmd::Init { name, force } => {
            let path = profile_path(&name)?;
            if path.exists() && !force {
                return Err(Error::Config(format!(
                    "{} exists (use --force)",
                    path.display()
                )));
            }
            Profile::default().save(&path)?;
            println!("{}", path.display());
        }
        ProfileCmd::List => {
            let dir = rt_platform::profiles_dir()?;
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for e in entries.flatten() {
                    let p = e.path();
                    if p.extension().is_some_and(|x| x == "toml") {
                        println!("{}", p.file_stem().unwrap_or_default().to_string_lossy());
                    }
                }
            }
        }
        ProfileCmd::Dir => println!("{}", rt_platform::profiles_dir()?.display()),
    }
    Ok(())
}

fn fmt_pose(p: &Pose) -> String {
    format!(
        "yaw {:7.1}  pitch {:7.1}  roll {:7.1}  x {:6.1}  y {:6.1}  z {:6.1}",
        p.yaw(),
        p.pitch(),
        p.roll(),
        p.x(),
        p.y(),
        p.z()
    )
}

fn track(profile: &Profile, print: bool) -> Result<()> {
    let handle = Pipeline::from_profile(profile)?.spawn()?;
    let _hotkeys = handle.bind_hotkeys(&profile.hotkeys).unwrap_or_else(|e| {
        log::warn!("hotkeys disabled: {e}");
        None
    });
    let quit = Arc::new(AtomicBool::new(false));
    {
        let q = quit.clone();
        ctrlc::set_handler(move || q.store(true, Ordering::SeqCst))
            .map_err(|e| Error::Other(e.to_string()))?;
    }

    let _raw = term::RawMode::enable();
    let (tx, rx) = std::sync::mpsc::channel::<u8>();
    std::thread::spawn(move || {
        for byte in std::io::stdin().lock().bytes().map_while(|b| b.ok()) {
            if tx.send(byte).is_err() {
                break;
            }
        }
    });
    eprintln!("tracking — keys: c = centre, t = toggle, f = freeze, q = quit");

    let mut stdout = std::io::stdout();
    let preview = handle.preview();
    let mut frame = rt_tracker_pt::PreviewFrame::default();
    while !quit.load(Ordering::SeqCst) && handle.is_running() {
        while let Ok(key) = rx.try_recv() {
            match key.to_ascii_lowercase() {
                b'c' => handle.send(Command::Center),
                b't' => handle.send(Command::ToggleEnabled),
                b'f' => handle.send(Command::ToggleFrozen),
                b'q' | 0x1b => quit.store(true, Ordering::SeqCst),
                _ => {}
            }
        }
        if print {
            let s = handle.status();
            let cam = match &preview {
                Some(p) if p.copy_into(&mut frame) || frame.counter > 0 => format!(
                    "  pts {}  peak {:3}  conf {:3.0}%  exp {} (AE {}){}{}",
                    frame.stats.points_seen,
                    frame.gray.iter().copied().max().unwrap_or(0),
                    s.confidence * 100.0,
                    frame.stats.exposure.map_or("-".into(), |e| e.to_string()),
                    frame.stats.ae.label(),
                    if s.centre_pending { " [centring]" } else { "" },
                    frame
                        .stats
                        .hints()
                        .map(|h| format!("  ! {h}"))
                        .collect::<String>()
                ),
                _ => String::new(),
            };
            let _ = write!(
                stdout,
                "\r{} {}  {:5.0} Hz  {:4.1} ms{} {}{}  ",
                if s.tracking { "●" } else { "○" },
                fmt_pose(&s.output),
                s.rate_hz,
                s.latency.as_secs_f64() * 1e3,
                cam,
                if s.enabled { "" } else { "[off]" },
                if s.frozen { "[frozen]" } else { "" },
            );
            let _ = stdout.flush();
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if print {
        println!();
    }
    handle.stop()
}

fn watch() -> Result<()> {
    let path = rt_shm::default_path()?;
    let reader = rt_shm::Reader::open(&path).map_err(|e| {
        Error::NotFound(format!("{} ({e}); is rustytrack running?", path.display()))
    })?;
    loop {
        match reader.read() {
            Some(s) => print!(
                "\r{} {}  age {:5.0} ms  ",
                if s.tracking() { "●" } else { "○" },
                fmt_pose(&s.pose),
                s.age().as_secs_f64() * 1e3
            ),
            None => print!("\rinvalid / no data                    "),
        }
        let _ = std::io::stdout().flush();
        std::thread::sleep(Duration::from_millis(50));
    }
}
