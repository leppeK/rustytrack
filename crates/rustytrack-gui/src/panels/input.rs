use eframe::egui::{self, DragValue};
use rt_camera::ControlInfo;
use rt_camera::{CameraConfig, DeviceInfo};
use rt_pipeline::profile::{InputConfig, ModelConfig, ModelKind};
use rt_tracker_pt::PointTrackerConfig;
use rt_udp::UdpInputConfig;

#[derive(Default)]
pub struct InputState {
    /// Listed on first use.
    devices: Option<Result<Vec<DeviceInfo>, String>>,
    /// Settings of the input type not currently selected.
    other: Option<InputConfig>,
}

impl InputState {
    pub fn show(&mut self, ui: &mut egui::Ui, input: &mut InputConfig) {
        let is_udp = matches!(input, InputConfig::Udp(_));
        let mut udp = is_udp;
        ui.horizontal(|ui| {
            ui.label("Type:");
            ui.radio_value(&mut udp, false, "Point camera");
            ui.radio_value(&mut udp, true, "UDP");
        });
        if udp != is_udp {
            let next = self
                .other
                .take()
                .filter(|o| matches!(o, InputConfig::Udp(_)) == udp)
                .unwrap_or_else(|| {
                    if udp {
                        InputConfig::Udp(UdpInputConfig::default())
                    } else {
                        InputConfig::default()
                    }
                });
            self.other = Some(std::mem::replace(input, next));
        }
        ui.separator();
        match input {
            InputConfig::Udp(c) => {
                ui.horizontal(|ui| {
                    ui.label("Listen on:");
                    ui.text_edit_singleline(&mut c.bind);
                });
                ui.weak("opentrack UDP format (phone apps, other trackers).");
            }
            InputConfig::Point {
                camera,
                tracker,
                model,
            } => {
                self.camera(ui, camera);
                ui.separator();
                model_ui(ui, model);
                ui.separator();
                tracker_ui(ui, tracker);
            }
        }
    }

    fn camera(&mut self, ui: &mut egui::Ui, c: &mut CameraConfig) {
        ui.heading("Camera");
        let devices = self
            .devices
            .get_or_insert_with(|| rt_camera::list_devices().map_err(|e| e.to_string()));
        let mut refresh = false;
        egui::Grid::new("camera").num_columns(2).show(ui, |ui| {
            let list = devices.as_deref().unwrap_or_default();
            ui.label("Device");
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("device")
                    .selected_text(
                        list.iter()
                            .find(|d| d.path == c.device)
                            .map_or(c.device.clone(), |d| format!("{} ({})", d.name, d.path)),
                    )
                    .show_ui(ui, |ui| {
                        for d in list {
                            let label = format!("{} ({})", d.name, d.path);
                            ui.selectable_value(&mut c.device, d.path.clone(), label);
                        }
                    });
                refresh = ui.button("Refresh").clicked();
            });
            ui.end_row();
            ui.label("Path or name");
            ui.text_edit_singleline(&mut c.device);
            ui.end_row();

            let modes = modes(list, &c.device);
            ui.label("Mode");
            ui.horizontal(|ui| {
                ui.add(DragValue::new(&mut c.width).range(1..=4096));
                ui.label("×");
                ui.add(DragValue::new(&mut c.height).range(1..=4096));
                ui.label("@");
                ui.add(DragValue::new(&mut c.fps).range(1..=500).suffix(" fps"));
                if !modes.is_empty() {
                    egui::ComboBox::from_id_salt("mode")
                        .selected_text("Presets")
                        .show_ui(ui, |ui| {
                            for &(w, h, fps) in &modes {
                                let on = (c.width, c.height, c.fps) == (w, h, fps);
                                if ui
                                    .selectable_label(on, format!("{w}×{h} @ {fps}"))
                                    .clicked()
                                {
                                    (c.width, c.height, c.fps) = (w, h, fps);
                                }
                            }
                        });
                }
            });
            ui.end_row();

            ui.label("Camera auto exposure");
            ui.checkbox(&mut c.auto_exposure, "");
            ui.end_row();
            ui.label("Exposure");
            let dev = list.iter().find(|d| d.path == c.device);
            let ctl = |id| dev.and_then(|d| d.control(id));
            let exposure = ctl(rt_camera::types::cid::EXPOSURE_ABSOLUTE);
            let gain = ctl(rt_camera::types::cid::GAIN);
            ui.add_enabled_ui(!c.auto_exposure, |ui| {
                optional(ui, &mut c.exposure, exposure)
            });
            ui.end_row();
            ui.label("Gain");
            optional(ui, &mut c.gain, gain);
            ui.end_row();
        });
        if let Err(e) = devices {
            ui.colored_label(ui.visuals().error_fg_color, e.as_str());
        }
        if refresh {
            self.devices = None;
        }
    }
}

/// Distinct usable `(width, height, fps)` modes of the selected device.
fn modes(devices: &[DeviceInfo], path: &str) -> Vec<(u32, u32, u32)> {
    let mut out: Vec<(u32, u32, u32)> = devices
        .iter()
        .filter(|d| d.path == path)
        .flat_map(|d| &d.formats)
        .filter(|f| matches!(&f.fourcc, b"GREY" | b"YUYV"))
        .flat_map(|f| &f.sizes)
        .flat_map(|s| {
            s.intervals
                .iter()
                .map(|i| (s.width, s.height, i.fps().round() as u32))
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// A checkbox-guarded driver value; unchecked keeps the camera's setting.
/// Optional camera control. With a known range it is a slider limited to
/// that range; unsupported controls are shown as such.
fn optional(ui: &mut egui::Ui, value: &mut Option<i32>, info: Option<&ControlInfo>) {
    ui.horizontal(|ui| {
        let Some(info) = info else {
            ui.weak("not supported by this camera");
            return;
        };
        let (min, max) = (clamp_i32(info.min), clamp_i32(info.max));
        let mut set = value.is_some();
        if ui.checkbox(&mut set, "set").changed() {
            *value = set.then_some(clamp_i32(info.value).clamp(min, max));
        }
        if let Some(v) = value {
            *v = (*v).clamp(min, max);
            ui.add(egui::Slider::new(v, min..=max).logarithmic(max > 1000));
            ui.weak(format!("default {}", info.default));
        }
    });
}

fn clamp_i32(v: i64) -> i32 {
    v.clamp(i32::MIN.into(), i32::MAX.into()) as i32
}

fn model_ui(ui: &mut egui::Ui, m: &mut ModelConfig) {
    ui.heading("Model");
    let name = |k: &ModelKind| match k {
        ModelKind::Delanclip => "DelanClip",
        ModelKind::Trackclip => "TrackClip",
        ModelKind::Clip { .. } => "Custom clip",
        ModelKind::Cap { .. } => "Cap",
    };
    let presets = [
        ModelKind::Delanclip,
        ModelKind::Trackclip,
        ModelKind::Clip {
            top_y: 4.0,
            top_z: 3.0,
            bottom_y: 7.0,
            bottom_z: 8.0,
        },
        ModelKind::Cap {
            x: 4.0,
            y: 6.0,
            z: 10.0,
        },
    ];
    egui::ComboBox::from_id_salt("model")
        .selected_text(name(&m.kind))
        .show_ui(ui, |ui| {
            for p in presets {
                let on = name(&p) == name(&m.kind);
                if ui.selectable_label(on, name(&p)).clicked() && !on {
                    m.kind = p;
                }
            }
        });
    let dim = |ui: &mut egui::Ui, label: &str, v: &mut f64| {
        ui.label(label);
        ui.add(DragValue::new(v).speed(0.1).suffix(" cm"));
    };
    ui.horizontal_wrapped(|ui| match &mut m.kind {
        ModelKind::Clip {
            top_y,
            top_z,
            bottom_y,
            bottom_z,
        } => {
            dim(ui, "top Y", top_y);
            dim(ui, "top Z", top_z);
            dim(ui, "bottom Y", bottom_y);
            dim(ui, "bottom Z", bottom_z);
        }
        ModelKind::Cap { x, y, z } => {
            dim(ui, "X", x);
            dim(ui, "Y", y);
            dim(ui, "Z", z);
        }
        ModelKind::Delanclip | ModelKind::Trackclip => {}
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("Head offset:");
        for (label, v) in ["x", "y", "z"].into_iter().zip(&mut m.head_offset) {
            dim(ui, label, v);
        }
    });
}

fn tracker_ui(ui: &mut egui::Ui, t: &mut PointTrackerConfig) {
    ui.heading("Detection");
    egui::Grid::new("tracker").num_columns(2).show(ui, |ui| {
        ui.label("Horizontal FOV");
        ui.add(
            DragValue::new(&mut t.hfov_deg)
                .range(10.0..=170.0)
                .speed(0.5)
                .suffix("°"),
        );
        ui.end_row();
        ui.label("Blob threshold");
        ui.add(egui::Slider::new(&mut t.blob.threshold, 1..=254));
        ui.end_row();
        ui.label("Min blob area");
        ui.add(
            DragValue::new(&mut t.blob.min_area)
                .range(1..=1000)
                .suffix(" px"),
        );
        ui.end_row();
        ui.label("Max blob area");
        ui.add(
            DragValue::from_get_set(|v| {
                if let Some(v) = v {
                    t.blob.max_area_frac = v / 100.0;
                }
                t.blob.max_area_frac * 100.0
            })
            .range(0.1..=100.0)
            .speed(0.1)
            .suffix(" % of frame"),
        );
        ui.end_row();
        ui.label("LED auto exposure");
        ui.checkbox(&mut t.auto_exposure, "")
            .on_hover_text("Off while an exposure is set or camera auto exposure is on.");
        ui.end_row();
        ui.label("Target LED brightness");
        ui.add_enabled(
            t.auto_exposure,
            egui::Slider::new(&mut t.ae_target_peak, 180..=230),
        );
        ui.end_row();
    });
}
