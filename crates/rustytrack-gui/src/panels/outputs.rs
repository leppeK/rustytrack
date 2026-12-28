use eframe::egui::{self, DragValue, Ui};
use rt_pipeline::Profile;
use rt_pipeline::profile::OutputConfig;
use rt_udp::UdpOutputConfig;

use crate::theme::{self, label};

fn title(o: &OutputConfig) -> &'static str {
    match o {
        OutputConfig::Shm { .. } => "Games (shared memory)",
        OutputConfig::Udp(_) => "Network (opentrack UDP)",
        OutputConfig::Joystick(_) => "Virtual joystick",
    }
}

fn describe(o: &OutputConfig) -> &'static str {
    match o {
        OutputConfig::Shm { .. } => {
            "For TrackIR / FreeTrack / linuxtrack games. Set up under Games."
        }
        OutputConfig::Udp(_) => "Sends the pose to another program or PC, e.g. an X-Plane plugin.",
        OutputConfig::Joystick(_) => "A joystick with six axes, for games with axis bindings.",
    }
}

pub fn show(ui: &mut Ui, outputs: &mut Vec<OutputConfig>) {
    if outputs.is_empty() {
        theme::hint(ui, "⚠ No outputs: games will not receive anything.");
    }
    let mut remove = None;
    for (i, o) in outputs.iter_mut().enumerate() {
        ui.push_id(i, |ui| {
            let mut reset = false;
            theme::card_with(
                ui,
                title(o),
                |ui| {
                    if ui.small_button("🗑 Remove").clicked() {
                        remove = Some(i);
                    }
                    reset = ui.small_button("↺ Reset").clicked();
                },
                |ui| {
                    theme::hint(ui, describe(o));
                    theme::form(ui, "output", |ui| fields(ui, o));
                },
            );
            if reset {
                *o = match o {
                    OutputConfig::Shm { .. } => OutputConfig::Shm { path: None },
                    OutputConfig::Udp(_) => OutputConfig::Udp(Default::default()),
                    OutputConfig::Joystick(_) => OutputConfig::Joystick(Default::default()),
                };
            }
        });
    }
    if let Some(i) = remove {
        outputs.remove(i);
    }
    ui.horizontal(|ui| {
        ui.menu_button("➕ Add output", |ui| {
            for o in [
                OutputConfig::Shm { path: None },
                OutputConfig::Udp(UdpOutputConfig::default()),
                OutputConfig::Joystick(Default::default()),
            ] {
                if ui.button(title(&o)).on_hover_text(describe(&o)).clicked() {
                    outputs.push(o);
                    ui.close();
                }
            }
        });
        if ui
            .button("↺ Default outputs")
            .on_hover_text("Only the shared memory output")
            .clicked()
        {
            *outputs = Profile::default().outputs;
        }
    });
}

fn fields(ui: &mut Ui, o: &mut OutputConfig) {
    match o {
        OutputConfig::Shm { path } => shm(ui, path),
        OutputConfig::Udp(c) => {
            label(ui, "Send to", "IP address and port");
            ui.text_edit_singleline(&mut c.address);
            ui.end_row();
        }
        OutputConfig::Joystick(c) => {
            label(
                ui,
                "Full rotation at",
                "Head angle that moves the axis fully",
            );
            ui.add(
                DragValue::new(&mut c.rot_range_deg)
                    .range(1.0..=360.0)
                    .suffix("°"),
            );
            ui.end_row();
            label(
                ui,
                "Full position at",
                "Head movement that moves the axis fully",
            );
            ui.add(
                DragValue::new(&mut c.pos_range_cm)
                    .range(1.0..=500.0)
                    .suffix(" cm"),
            );
            ui.end_row();
        }
    }
}

fn shm(ui: &mut Ui, path: &mut Option<std::path::PathBuf>) {
    label(ui, "File", "Where games read the pose from");
    let mut custom = path.is_some();
    if ui.checkbox(&mut custom, "Use a custom path").changed() {
        *path = custom.then(|| rt_shm::default_path().unwrap_or_default());
    }
    ui.end_row();
    label(ui, "Path", "");
    let mut text = path
        .clone()
        .or_else(|| rt_shm::default_path().ok())
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let edit = egui::TextEdit::singleline(&mut text).desired_width(360.0);
    if ui.add_enabled(path.is_some(), edit).changed()
        && let Some(p) = path
    {
        *p = text.into();
    }
    ui.end_row();
}
