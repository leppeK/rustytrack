//! Print every V4L2 capture device with its formats, sizes and frame rates.

fn main() -> rt_core::Result<()> {
    let devices = rt_camera::list_devices()?;
    if devices.is_empty() {
        println!("no capture devices found");
    }
    for dev in devices {
        println!(
            "{}  {}  (driver {}, bus {})",
            dev.path, dev.name, dev.driver, dev.bus
        );
        for fmt in &dev.formats {
            println!(
                "  {}  {}",
                String::from_utf8_lossy(&fmt.fourcc),
                fmt.description
            );
            for size in &fmt.sizes {
                let fps: Vec<String> = size
                    .intervals
                    .iter()
                    .map(|i| format!("{:.1}", i.fps()))
                    .collect();
                println!(
                    "    {}x{}  fps: {}",
                    size.width,
                    size.height,
                    fps.join(", ")
                );
            }
        }
    }
    Ok(())
}
