//! Print the controls of a camera: `cargo run -p rt-camera --example controls -- /dev/video0`

fn main() {
    let device = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "/dev/video0".into());
    for d in rt_camera::list_devices().expect("list devices") {
        if d.path != device {
            continue;
        }
        println!("{} ({})", d.path, d.name);
        if d.controls.is_empty() {
            println!("  (no controls reported)");
        }
        for c in &d.controls {
            println!(
                "  {:#010x} {:<32} {:>6}..={:<6} step {:<3} default {:<6} value {}",
                c.id, c.name, c.min, c.max, c.step, c.default, c.value
            );
        }
    }
    // What the tracker's auto-exposure sees through the FrameSource interface.
    use rt_core::FrameSource;
    let config = rt_camera::CameraConfig {
        device,
        ..Default::default()
    };
    match rt_camera::Camera::open(&config) {
        Ok(cam) => println!(
            "FrameSource: exposure {:?}, auto-exposure range {:?}",
            cam.exposure(),
            cam.exposure_range()
        ),
        Err(e) => println!("open failed: {e}"),
    }
}
