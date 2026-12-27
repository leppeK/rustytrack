use eframe::egui::{self, DragValue};
use rt_pipeline::profile::OutputConfig;
use rt_udp::UdpOutputConfig;

pub fn show(ui: &mut egui::Ui, outputs: &mut Vec<OutputConfig>) {
    if outputs.is_empty() {
        ui.label("No outputs: games will not receive anything.");
    }
    let mut remove = None;
    for (i, o) in outputs.iter_mut().enumerate() {
        ui.push_id(i, |ui| {
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.strong(match o {
                        OutputConfig::Shm { .. } => "Shared memory (games)",
                        OutputConfig::Udp(_) => "UDP (opentrack)",
                        OutputConfig::Joystick(_) => "Virtual joystick",
                    });
                    if ui.button("Remove").clicked() {
                        remove = Some(i);
                    }
                });
                match o {
                    OutputConfig::Shm { path } => shm(ui, path),
                    OutputConfig::Udp(c) => {
                        ui.horizontal(|ui| {
                            ui.label("Address:");
                            ui.text_edit_singleline(&mut c.address);
                        });
                    }
                    OutputConfig::Joystick(c) => {
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Full deflection at");
                            ui.add(
                                DragValue::new(&mut c.rot_range_deg)
                                    .range(1.0..=360.0)
                                    .suffix("°"),
                            );
                            ui.add(
                                DragValue::new(&mut c.pos_range_cm)
                                    .range(1.0..=500.0)
                                    .suffix(" cm"),
                            );
                        });
                    }
                }
            });
        });
    }
    if let Some(i) = remove {
        outputs.remove(i);
    }
    ui.menu_button("Add output", |ui| {
        for (label, o) in [
            ("Shared memory", OutputConfig::Shm { path: None }),
            ("UDP", OutputConfig::Udp(UdpOutputConfig::default())),
            ("Joystick", OutputConfig::Joystick(Default::default())),
        ] {
            if ui.button(label).clicked() {
                outputs.push(o);
                ui.close();
            }
        }
    });
    ui.weak("Outputs that fail to open are skipped; details are printed to the log.");
}

fn shm(ui: &mut egui::Ui, path: &mut Option<std::path::PathBuf>) {
    ui.horizontal(|ui| {
        let mut custom = path.is_some();
        if ui.checkbox(&mut custom, "Custom path").changed() {
            *path = custom.then(|| rt_shm::default_path().unwrap_or_default());
        }
        match path {
            Some(p) => {
                let mut text = p.display().to_string();
                if ui.text_edit_singleline(&mut text).changed() {
                    *p = text.into();
                }
            }
            None => {
                if let Ok(p) = rt_shm::default_path() {
                    ui.weak(p.display().to_string());
                }
            }
        }
    });
}
