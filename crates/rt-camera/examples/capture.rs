//! Open a camera, grab frames and report frame rate, mean luma and the
//! kernel-timestamp to dequeue latency.
//!
//! Usage: `cargo run --release -p rt-camera --example capture -- [/dev/videoN | name]
//! [--backend native|v4l] [--frames N] [--delay-ms N] [--exposure N]`
//!
//! `--delay-ms` simulates a consumer that needs that long per frame. Without
//! `--backend`, every compiled-in backend is measured.

use rt_camera::{Backend, CameraConfig};
use rt_core::{Error, FrameSource};
use std::time::{Duration, Instant};

fn main() -> rt_core::Result<()> {
    let mut config = CameraConfig::default();
    let mut backends = vec![Backend::Native];
    if cfg!(feature = "v4l-fallback") {
        backends.push(Backend::V4lCrate);
    }
    let mut frames = 120u32;
    let mut delay = Duration::ZERO;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if !arg.starts_with("--") {
            config.device = arg;
            continue;
        }
        let bad = || Error::Config(format!("bad or missing value for {arg}"));
        let value = args.next().ok_or_else(bad)?;
        match arg.as_str() {
            "--backend" => {
                backends = vec![match value.as_str() {
                    "native" => Backend::Native,
                    "v4l" => Backend::V4lCrate,
                    _ => return Err(bad()),
                }]
            }
            "--frames" => frames = value.parse().map_err(|_| bad())?,
            "--delay-ms" => delay = Duration::from_millis(value.parse().map_err(|_| bad())?),
            "--exposure" => config.exposure = Some(value.parse().map_err(|_| bad())?),
            _ => return Err(Error::Config(format!("unknown option {arg}"))),
        }
    }

    for backend in backends {
        config.backend = backend;
        run(&config, frames, delay)?;
    }
    Ok(())
}

fn run(config: &CameraConfig, frames: u32, delay: Duration) -> rt_core::Result<()> {
    let mut cam = rt_camera::Camera::open(config)?;
    println!("{:?}: opened {}", config.backend, cam.name());
    cam.start()?;

    let start = Instant::now();
    let mut grabbed = 0u32;
    let mut luma_sum = 0u64;
    let mut pixels = 0u64;
    let mut age = Duration::ZERO;
    while grabbed < frames {
        match cam.next_frame(Duration::from_secs(5)) {
            Ok(frame) => {
                age += frame.timestamp.elapsed();
                for y in 0..frame.height {
                    for x in 0..frame.width {
                        luma_sum += frame.luma(x, y) as u64;
                    }
                }
                pixels += frame.width as u64 * frame.height as u64;
                grabbed += 1;
                std::thread::sleep(delay);
            }
            Err(Error::Timeout) => {
                eprintln!("timed out after {grabbed} frames");
                break;
            }
            Err(e) => return Err(e),
        }
    }
    let secs = start.elapsed().as_secs_f64();
    let latency = cam.latency_stats();
    cam.stop()?;

    if grabbed == 0 {
        println!("no frames captured");
        return Ok(());
    }
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    println!(
        "  {grabbed} frames in {secs:.2} s = {:.1} fps, mean luma {:.2}",
        grabbed as f64 / secs,
        luma_sum as f64 / pixels as f64
    );
    println!(
        "  dequeue latency avg {:.2} ms, max {:.2} ms; frame age at delivery avg {:.2} ms; {} stale skipped",
        ms(latency.avg()),
        ms(latency.max),
        ms(age / grabbed),
        latency.stale
    );
    Ok(())
}
