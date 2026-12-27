//! Open a camera, grab 120 frames and report the frame rate and mean luma.
//!
//! Usage: `cargo run -p rt-camera --example capture -- [/dev/videoN | name]`

use rt_core::{Error, FrameSource};
use std::time::{Duration, Instant};

const FRAMES: u32 = 120;

fn main() -> rt_core::Result<()> {
    let device = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "/dev/video0".to_owned());
    let config = rt_camera::CameraConfig {
        device,
        ..Default::default()
    };
    let mut cam = rt_camera::Camera::open(&config)?;
    println!("opened {}", cam.name());
    cam.start()?;

    let start = Instant::now();
    let mut grabbed = 0u32;
    let mut luma_sum = 0u64;
    let mut pixels = 0u64;
    while grabbed < FRAMES {
        match cam.next_frame(Duration::from_secs(5)) {
            Ok(frame) => {
                for y in 0..frame.height {
                    for x in 0..frame.width {
                        luma_sum += frame.luma(x, y) as u64;
                    }
                }
                pixels += frame.width as u64 * frame.height as u64;
                grabbed += 1;
            }
            Err(Error::Timeout) => {
                eprintln!("timed out after {grabbed} frames");
                break;
            }
            Err(e) => return Err(e),
        }
    }
    let secs = start.elapsed().as_secs_f64();
    cam.stop()?;

    if grabbed == 0 {
        println!("no frames captured");
        return Ok(());
    }
    println!(
        "{grabbed} frames in {secs:.2} s = {:.1} fps, mean luma {:.2}",
        grabbed as f64 / secs,
        luma_sum as f64 / pixels as f64
    );
    Ok(())
}
