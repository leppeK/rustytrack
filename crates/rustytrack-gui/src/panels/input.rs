use eframe::egui::{self, DragValue, RichText, Slider};
use rt_camera::ControlInfo;
use rt_camera::{CameraConfig, DeviceInfo};
use rt_pipeline::profile::{InputConfig, ModelConfig, ModelKind};
use rt_tracker_pt::PointTrackerConfig;
use rt_udp::UdpInputConfig;

use crate::format::truncate;
use crate::theme::{self, label};

/// What the running tracker reports.
#[derive(Clone, Copy)]
pub struct Live<'a> {
    /// The input as the tracker has it; `None` while stopped.
    pub applied: Option<&'a InputConfig>,
    pub exposure: Option<i32>,
}

/// Marks a setting that needs a restart, highlighted while one is pending.
/// Always takes the same space.
fn restart_mark(ui: &mut egui::Ui, pending: bool) {
    let text = RichText::new("restart").small();
    let text = if pending {
        text.color(theme::WARN)
    } else {
        text.weak()
    };
    ui.label(text)
        .on_hover_text("Changes here take effect after restarting tracking");
}

#[derive(Default)]
pub struct InputState {
    /// Listed on first use.
    devices: Option<Result<Vec<DeviceInfo>, String>>,
    /// Settings of the input type not currently selected.
    other: Option<InputConfig>,
}

impl InputState {
    pub fn show(&mut self, ui: &mut egui::Ui, input: &mut InputConfig, live: Live) {
        let is_udp = matches!(input, InputConfig::Udp(_));
        let mut udp = is_udp;
        theme::card(ui, "Source", |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut udp, false, "📷 IR point camera")
                    .on_hover_text("DelanClip, TrackClip or a cap with IR LEDs");
                ui.selectable_value(&mut udp, true, "📶 Network (UDP)")
                    .on_hover_text("opentrack UDP format: phone apps and other trackers");
                let changed = live
                    .applied
                    .is_some_and(|a| matches!(a, InputConfig::Udp(_)) != udp);
                restart_mark(ui, changed);
            });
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
        match input {
            InputConfig::Udp(c) => {
                if theme::card_reset(ui, "Network", |ui| {
                    theme::form(ui, "udp", |ui| {
                        label(ui, "Listen address", "IP address and port to receive on");
                        ui.text_edit_singleline(&mut c.bind);
                        ui.end_row();
                    });
                }) {
                    *c = UdpInputConfig::default();
                }
            }
            InputConfig::Point {
                camera,
                tracker,
                model,
            } => {
                self.camera(ui, camera, tracker, live);
                model_card(ui, model);
                let led = !camera.auto_exposure && camera.exposure.is_none();
                tracker_card(ui, tracker, led && tracker.auto_exposure);
            }
        }
    }

    fn camera(
        &mut self,
        ui: &mut egui::Ui,
        c: &mut CameraConfig,
        tracker: &mut PointTrackerConfig,
        live: Live,
    ) {
        let applied = match live.applied {
            Some(InputConfig::Point { camera, .. }) => Some(camera),
            _ => None,
        };
        let devices = self
            .devices
            .get_or_insert_with(|| rt_camera::list_devices().map_err(|e| e.to_string()));
        let mut refresh = false;
        let reset = theme::card_reset(ui, "Camera", |ui| {
            let list = devices.as_deref().unwrap_or_default();
            theme::form(ui, "camera", |ui| {
                label(ui, "Device", "Detected cameras");
                ui.horizontal(|ui| {
                    restart_mark(ui, applied.is_some_and(|a| a.device != c.device));
                    let selected = list
                        .iter()
                        .find(|d| d.path == c.device)
                        .map_or(c.device.clone(), |d| format!("{} ({})", d.name, d.path));
                    egui::ComboBox::from_id_salt("device")
                        .width(230.0)
                        .selected_text(truncate(&selected, 30))
                        .show_ui(ui, |ui| {
                            for d in list {
                                let label = format!("{} ({})", d.name, d.path);
                                ui.selectable_value(&mut c.device, d.path.clone(), label);
                            }
                        })
                        .response
                        .on_hover_text(&selected);
                    refresh = ui.button("⟳").on_hover_text("Scan again").clicked();
                });
                ui.end_row();
                label(
                    ui,
                    "Path or name",
                    "A device path, or part of the camera name",
                );
                ui.text_edit_singleline(&mut c.device);
                ui.end_row();

                let modes = modes(list, &c.device);
                label(ui, "Video mode", "Width × height at frames per second");
                ui.horizontal(|ui| {
                    let changed = applied
                        .is_some_and(|a| (a.width, a.height, a.fps) != (c.width, c.height, c.fps));
                    restart_mark(ui, changed);
                    ui.add(DragValue::new(&mut c.width).range(1..=4096).suffix(" px"));
                    ui.label("×");
                    ui.add(DragValue::new(&mut c.height).range(1..=4096).suffix(" px"));
                    ui.label("@");
                    ui.add(DragValue::new(&mut c.fps).range(1..=500).suffix(" fps"));
                    ui.add_enabled_ui(!modes.is_empty(), |ui| {
                        egui::ComboBox::from_id_salt("mode")
                            .width(70.0)
                            .selected_text("Presets")
                            .show_ui(ui, |ui| {
                                for &(w, h, fps) in &modes {
                                    let on = (c.width, c.height, c.fps) == (w, h, fps);
                                    let text = format!("{w}×{h} @ {fps} fps");
                                    if ui.selectable_label(on, text).clicked() {
                                        (c.width, c.height, c.fps) = (w, h, fps);
                                    }
                                }
                            });
                    });
                });
                ui.end_row();

                let dev = list.iter().find(|d| d.path == c.device);
                let ctl = |id| dev.and_then(|d| d.control(id));
                exposure_rows(
                    ui,
                    c,
                    &mut tracker.auto_exposure,
                    ctl(rt_camera::types::cid::EXPOSURE_ABSOLUTE),
                    live.exposure,
                );
                label(ui, "Gain", "Fixed value in device units");
                optional(ui, &mut c.gain, ctl(rt_camera::types::cid::GAIN));
                ui.end_row();
            });
            let error = devices.as_ref().err();
            theme::hint(
                ui,
                error.map_or("Other settings apply immediately.", String::as_str),
            );
        });
        if reset {
            *c = CameraConfig::default();
            tracker.auto_exposure = true;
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

#[derive(Clone, Copy, PartialEq)]
enum Exposure {
    Led,
    Manual,
    Camera,
}

/// Who sets the exposure, and its value: editable in manual mode, otherwise
/// the live one.
fn exposure_rows(
    ui: &mut egui::Ui,
    c: &mut CameraConfig,
    led_auto: &mut bool,
    info: Option<&ControlInfo>,
    live: Option<i32>,
) {
    let mode = if c.auto_exposure {
        Exposure::Camera
    } else if c.exposure.is_none() && *led_auto {
        Exposure::Led
    } else {
        Exposure::Manual
    };
    let mut next = mode;
    label(
        ui,
        "Exposure",
        "LED auto adjusts to the LEDs and is best for IR tracking",
    );
    ui.horizontal(|ui| {
        ui.selectable_value(&mut next, Exposure::Led, "LED auto");
        ui.selectable_value(&mut next, Exposure::Manual, "Manual");
        ui.selectable_value(&mut next, Exposure::Camera, "Camera auto");
    });
    ui.end_row();

    let range = info.map(|i| (clamp_i32(i.min), clamp_i32(i.max), clamp_i32(i.value)));
    if next != mode {
        c.auto_exposure = next == Exposure::Camera;
        c.exposure = match next {
            // Start from what is in effect now.
            Exposure::Manual => live.or(range.map(|r| r.2)),
            Exposure::Led | Exposure::Camera => None,
        };
        *led_auto = next == Exposure::Led;
    }

    label(ui, "Exposure value", "In device units");
    match range {
        None => {
            ui.weak("not available for this camera");
        }
        Some((min, max, current)) => {
            let mut shown = match next {
                Exposure::Manual => c.exposure.or(live),
                _ => live,
            }
            .unwrap_or(current)
            .clamp(min, max);
            let slider = Slider::new(&mut shown, min..=max)
                .logarithmic(max > 1000)
                .clamping(egui::SliderClamping::Never);
            if ui.add_enabled(next == Exposure::Manual, slider).changed() {
                c.exposure = Some(shown);
            }
        }
    }
    ui.end_row();
}

/// Optional camera control; unchecked keeps the camera's setting. With a known
/// range it is a slider limited to that range.
fn optional(ui: &mut egui::Ui, value: &mut Option<i32>, info: Option<&ControlInfo>) {
    ui.horizontal(|ui| {
        let Some(info) = info else {
            ui.weak("not available for this camera");
            return;
        };
        let (min, max) = (clamp_i32(info.min), clamp_i32(info.max));
        let mut set = value.is_some();
        if ui.checkbox(&mut set, "Set").changed() {
            *value = set.then_some(clamp_i32(info.value).clamp(min, max));
        }
        let mut shown = value
            .unwrap_or_else(|| clamp_i32(info.default))
            .clamp(min, max);
        let changed = ui
            .add_enabled(
                value.is_some(),
                Slider::new(&mut shown, min..=max).logarithmic(max > 1000),
            )
            .on_hover_text(format!("Camera default: {}", info.default))
            .changed();
        if let Some(v) = value {
            *v = if changed { shown } else { (*v).clamp(min, max) };
        }
    });
}

fn clamp_i32(v: i64) -> i32 {
    v.clamp(i32::MIN.into(), i32::MAX.into()) as i32
}

fn model_name(k: &ModelKind) -> &'static str {
    match k {
        ModelKind::Delanclip => "DelanClip",
        ModelKind::Trackclip => "TrackClip",
        ModelKind::Clip { .. } => "Custom clip",
        ModelKind::Cap { .. } => "Cap",
    }
}

fn model_card(ui: &mut egui::Ui, m: &mut ModelConfig) {
    let dim = |ui: &mut egui::Ui, text: &str, v: &mut f64| {
        label(ui, text, "");
        ui.add(DragValue::new(v).speed(0.1).suffix(" cm"));
        ui.end_row();
    };
    let reset = theme::card_reset(ui, "LED model", |ui| {
        theme::form(ui, "model", |ui| {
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
            label(ui, "Type", "What you wear");
            egui::ComboBox::from_id_salt("model")
                .selected_text(model_name(&m.kind))
                .show_ui(ui, |ui| {
                    for p in presets {
                        let on = model_name(&p) == model_name(&m.kind);
                        if ui.selectable_label(on, model_name(&p)).clicked() && !on {
                            m.kind = p;
                        }
                    }
                });
            ui.end_row();
            match &mut m.kind {
                ModelKind::Clip {
                    top_y,
                    top_z,
                    bottom_y,
                    bottom_z,
                } => {
                    dim(ui, "Top LED, Y", top_y);
                    dim(ui, "Top LED, Z", top_z);
                    dim(ui, "Bottom LED, Y", bottom_y);
                    dim(ui, "Bottom LED, Z", bottom_z);
                }
                ModelKind::Cap { x, y, z } => {
                    dim(ui, "Width, X", x);
                    dim(ui, "Height, Y", y);
                    dim(ui, "Depth, Z", z);
                }
                ModelKind::Delanclip | ModelKind::Trackclip => {}
            }
            label(
                ui,
                "Head pivot offset",
                "From the reference LED to the centre of your head (x, y, z)",
            );
            ui.horizontal(|ui| {
                for (axis, v) in ["x ", "y ", "z "].into_iter().zip(&mut m.head_offset) {
                    ui.add(DragValue::new(v).speed(0.1).prefix(axis).suffix(" cm"));
                }
            });
            ui.end_row();
        });
    });
    if reset {
        *m = ModelConfig::default();
    }
}

fn tracker_card(ui: &mut egui::Ui, t: &mut PointTrackerConfig, led_auto: bool) {
    let auto_exposure = t.auto_exposure;
    let reset = theme::card_reset(ui, "LED detection", |ui| {
        theme::form(ui, "tracker", |ui| {
            label(
                ui,
                "Brightness threshold",
                "Pixels brighter than this count as LED",
            );
            ui.add(Slider::new(&mut t.blob.threshold, 1..=254));
            ui.end_row();
            label(
                ui,
                "Lens field of view",
                "Horizontal. PS3 Eye: 56° at the blue dot, 75° at the red dot",
            );
            ui.add(Slider::new(&mut t.hfov_deg, 10.0..=170.0).suffix("°"));
            ui.end_row();
        });
        egui::CollapsingHeader::new("Advanced")
            .id_salt("tracker-advanced")
            .show(ui, |ui| {
                theme::form(ui, "tracker-advanced", |ui| {
                    label(ui, "Smallest blob", "Smaller spots are ignored as noise");
                    ui.add(
                        DragValue::new(&mut t.blob.min_area)
                            .range(1..=1000)
                            .suffix(" px"),
                    );
                    ui.end_row();
                    label(ui, "Largest blob", "Larger spots are ignored as glare");
                    ui.add(
                        DragValue::from_get_set(|v| {
                            if let Some(v) = v {
                                t.blob.max_area_frac = v / 100.0;
                            }
                            t.blob.max_area_frac * 100.0
                        })
                        .range(0.1..=100.0)
                        .speed(0.1)
                        .suffix(" % of picture"),
                    );
                    ui.end_row();
                    label(
                        ui,
                        "Target LED brightness",
                        "Peak brightness auto exposure aims for (0–255)",
                    );
                    ui.add_enabled(led_auto, Slider::new(&mut t.ae_target_peak, 180..=230));
                    ui.end_row();
                });
            });
    });
    if reset {
        // The exposure mode belongs to the camera card.
        *t = PointTrackerConfig {
            auto_exposure,
            ..Default::default()
        };
    }
}
