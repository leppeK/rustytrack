//! Stand-in for the daemon: publishes a fixed pose at 100 Hz.
//!
//! Usage: `write_pose <pose file> [seconds]`

use std::path::PathBuf;
use std::time::{Duration, Instant};

use rt_core::Pose;
use rt_shm::{FLAG_TRACKING, Writer};

fn main() -> rt_core::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let path = PathBuf::from(args.next().unwrap_or_else(|| "pose.shm".into()));
    let seconds = args
        .next()
        .and_then(|s| s.to_str()?.parse().ok())
        .unwrap_or(30);
    let pose = Pose::new(90.0, -45.0, 18.0, 25.0, -5.0, 10.0);
    let mut writer = Writer::create(&path)?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(seconds) {
        writer.write(&pose, FLAG_TRACKING);
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}
