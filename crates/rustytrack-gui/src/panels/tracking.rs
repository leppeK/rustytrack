use eframe::egui::{self, Color32, Sense, Stroke, pos2, vec2};
use rt_core::{Axis, Pose, Vec3};
use rt_pipeline::{Command, Status};

use crate::backend::Backend;
use crate::projection::{project, transform};

pub enum Action {
    Start,
    Stop,
}

pub fn show(ui: &mut egui::Ui, backend: &dyn Backend) -> Option<Action> {
    let running = backend.is_running();
    let starting = backend.is_starting();
    let st = backend.status();
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        let (label, a) = if running {
            ("■ Stop", Action::Stop)
        } else {
            ("▶ Start", Action::Start)
        };
        if starting {
            ui.spinner();
            ui.label("Starting…");
        } else if ui.button(label).clicked() {
            action = Some(a);
        }
        ui.add_enabled_ui(running, |ui| {
            if ui.button("Center").clicked() {
                backend.send(Command::Center);
            }
            let mut enabled = st.enabled;
            if ui.toggle_value(&mut enabled, "Enabled").changed() {
                backend.send(Command::SetEnabled(enabled));
            }
            let mut frozen = st.frozen;
            if ui.toggle_value(&mut frozen, "Freeze").changed() {
                backend.send(Command::SetFrozen(frozen));
            }
        });
    });
    indicator(ui, running, &st);
    ui.separator();
    axes(ui, &st);
    ui.separator();
    head(ui, &st.output);
    action
}

fn indicator(ui: &mut egui::Ui, running: bool, st: &Status) {
    ui.horizontal(|ui| {
        let (color, text) = match (running, st.tracking) {
            (false, _) => (Color32::GRAY, "Stopped"),
            (true, false) => (Color32::from_rgb(220, 160, 0), "Searching"),
            (true, true) => (Color32::from_rgb(60, 180, 75), "Tracking"),
        };
        ui.colored_label(color, "●");
        ui.label(text);
        if running && st.centre_pending {
            ui.label("· waiting for a steady view to centre");
        }
        if running && st.tracking {
            ui.label(format!(
                "confidence {:.0}% · {:.0} Hz · {:.1} ms",
                st.confidence * 100.0,
                st.rate_hz,
                st.latency.as_secs_f64() * 1e3
            ));
        }
    });
}

fn axes(ui: &mut egui::Ui, st: &Status) {
    egui::Grid::new("axes").num_columns(5).show(ui, |ui| {
        ui.strong("Axis");
        ui.strong("Raw");
        ui.label("");
        ui.strong("Output");
        ui.label("");
        ui.end_row();
        let width = ((ui.available_width() - 200.0) / 2.0).clamp(80.0, 300.0);
        for axis in Axis::ALL {
            let (range, unit) = if axis.is_rotation() {
                (90.0, "°")
            } else {
                (50.0, "cm")
            };
            ui.label(format!("{axis:?}"));
            for pose in [&st.raw, &st.output] {
                bar(ui, pose[axis] / range, width);
                ui.monospace(format!("{:7.1} {unit:2}", pose[axis]));
            }
            ui.end_row();
        }
    });
}

/// A bar growing from the centre; `frac` in -1..1.
fn bar(ui: &mut egui::Ui, frac: f64, width: f32) {
    let (r, p) = ui.allocate_painter(vec2(width, 14.0), Sense::hover());
    let rect = r.rect;
    p.rect_filled(rect, 2.0, ui.visuals().extreme_bg_color);
    let mid = rect.center().x;
    let end = mid + frac.clamp(-1.0, 1.0) as f32 * rect.width() / 2.0;
    p.rect_filled(
        egui::Rect::from_x_y_ranges(mid.min(end)..=mid.max(end), rect.y_range()),
        0.0,
        ui.visuals().selection.bg_fill,
    );
    p.vline(mid, rect.y_range(), ui.visuals().window_stroke);
}

/// Wireframe head with a nose, moved by `pose`.
fn head(ui: &mut egui::Ui, pose: &Pose) {
    const W: f64 = 7.5;
    const H: f64 = 10.0;
    const D: f64 = 9.0;
    let size = vec2(ui.available_width().min(420.0), 260.0);
    let (r, p) = ui.allocate_painter(size, Sense::hover());
    p.rect_filled(r.rect, 4.0, ui.visuals().extreme_bg_color);
    let p = p.with_clip_rect(r.rect);
    let scale = f64::from(r.rect.height()) / 40.0;
    let c = r.rect.center();
    let screen = |pose: &Pose, v: Vec3| {
        let q = project(transform(pose, v));
        pos2(c.x + (q[0] * scale) as f32, c.y + (q[1] * scale) as f32)
    };
    let line = |pose: &Pose, a: Vec3, b: Vec3, s: Stroke| {
        p.line_segment([screen(pose, a), screen(pose, b)], s);
    };
    let corner = |i: usize| {
        let sign = |bit| if i & bit == 0 { -1.0 } else { 1.0 };
        [W * sign(1), H * sign(2), D * sign(4)]
    };
    let text = ui.visuals().text_color();
    let ghost = Stroke::new(1.0_f32, ui.visuals().weak_text_color().gamma_multiply(0.4));
    for i in 0..8 {
        for bit in [1, 2, 4] {
            if i & bit == 0 {
                line(&Pose::ZERO, corner(i), corner(i | bit), ghost);
                // The face is drawn thicker than the rest.
                let front = bit != 4 && i & 4 != 0;
                let stroke = Stroke::new(if front { 2.5_f32 } else { 1.0 }, text);
                line(pose, corner(i), corner(i | bit), stroke);
            }
        }
    }
    let nose = Stroke::new(3.0_f32, Color32::from_rgb(230, 80, 60));
    let tip = [0.0, -1.0, D + 5.0];
    for base in [[0.0, 2.0, D], [-2.0, -2.5, D], [2.0, -2.5, D]] {
        line(pose, base, tip, nose);
    }
    for x in [-3.5, 3.5] {
        p.circle_filled(screen(pose, [x, 3.5, D]), 3.0, text);
    }
}
