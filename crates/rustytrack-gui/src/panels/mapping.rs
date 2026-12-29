use eframe::egui::{self, Color32, DragValue, PointerButton, Sense, Stroke, pos2, vec2};
use rt_core::Axis;
use rt_mapping::{AxisConfig, Curve, MappingConfig, RearView};

use crate::curve_edit;
use crate::theme::{self, label};

const HIT_RADIUS: f32 = 10.0;

pub struct MappingState {
    axis: Axis,
    negative: bool,
    /// Plot extent `[input, output]` for rotation and translation axes.
    view: [[f64; 2]; 2],
    dragging: Option<usize>,
}

impl Default for MappingState {
    fn default() -> Self {
        Self {
            axis: Axis::Yaw,
            negative: false,
            view: [[60.0, 180.0], [30.0, 50.0]],
            dragging: None,
        }
    }
}

fn axis_mut(m: &mut MappingConfig, axis: Axis) -> &mut AxisConfig {
    match axis {
        Axis::Yaw => &mut m.yaw,
        Axis::Pitch => &mut m.pitch,
        Axis::Roll => &mut m.roll,
        Axis::X => &mut m.x,
        Axis::Y => &mut m.y,
        Axis::Z => &mut m.z,
    }
}

impl MappingState {
    /// `height` is the visible height of the page.
    pub fn show(&mut self, ui: &mut egui::Ui, mapping: &mut MappingConfig, height: f32) {
        ui.horizontal(|ui| {
            for a in Axis::ALL {
                let on = self.axis == a;
                if ui
                    .add_sized(
                        vec2(70.0, 30.0),
                        egui::Button::selectable(on, format!("{a:?}")),
                    )
                    .clicked()
                {
                    self.axis = a;
                    self.dragging = None;
                }
            }
            ui.add_space(16.0);
            ui.checkbox(&mut mapping.relative_translation, "Relative translation")
                .on_hover_text("Move in the direction the head is facing");
            ui.add_space(16.0);
            let name = |r: RearView| match r {
                RearView::Off => "Off",
                RearView::Flip => "Flip past ±90°",
                RearView::Smooth => "Smooth",
            };
            ui.label("Sideways when looking back").on_hover_text(
                "When the view sent to the game is turned past ±90°, leaning left \
                     would move the view to your right. Flip inverts sideways movement \
                     past ±90°; Smooth fades it out towards 90° and inverts it behind \
                     you, with no jump.",
            );
            egui::ComboBox::from_id_salt("rear_view_x")
                .width(130.0)
                .selected_text(name(mapping.rear_view_x))
                .show_ui(ui, |ui| {
                    for r in [RearView::Off, RearView::Flip, RearView::Smooth] {
                        ui.selectable_value(&mut mapping.rear_view_x, r, name(r));
                    }
                });
        });
        let rotation = self.axis.is_rotation();
        let unit = if rotation { "°" } else { " cm" };
        let c = axis_mut(mapping, self.axis);
        let reset = theme::card_reset(ui, "Axis settings", |ui| {
            theme::form(ui, "axis", |ui| {
                label(
                    ui,
                    "Axis",
                    "Disabled axes send zero; inverted ones flip direction",
                );
                ui.horizontal(|ui| {
                    ui.checkbox(&mut c.enabled, "Enabled");
                    ui.checkbox(&mut c.invert, "Invert");
                });
                ui.end_row();
                label(ui, "Output limit", "Largest value sent to the game");
                ui.horizontal(|ui| {
                    let mut limited = c.limit.is_some();
                    let fallback = if rotation { 180.0 } else { 30.0 };
                    if ui.checkbox(&mut limited, "Limit to").changed() {
                        c.limit = limited.then_some(fallback);
                    }
                    let mut l = c.limit.unwrap_or(fallback);
                    let drag = DragValue::new(&mut l).range(0.0..=360.0).suffix(unit);
                    if ui.add_enabled(limited, drag).changed() {
                        c.limit = Some(l);
                    }
                });
                ui.end_row();
                label(ui, "Offset", "Added after the curve");
                ui.add(DragValue::new(&mut c.offset).speed(0.1).suffix(unit));
                ui.end_row();
                label(ui, "Sides", "Use a different curve for negative movement");
                ui.horizontal(|ui| {
                    let mut separate = c.curve_neg.is_some();
                    if ui
                        .checkbox(&mut separate, "Separate negative curve")
                        .changed()
                    {
                        c.curve_neg = separate.then(|| c.curve.clone());
                    }
                    ui.add_enabled_ui(separate, |ui| {
                        ui.selectable_value(&mut self.negative, false, "Positive");
                        ui.selectable_value(&mut self.negative, true, "Negative");
                    });
                });
                ui.end_row();
            });
        });
        if reset {
            *c = AxisConfig::default();
        }

        let index = usize::from(!rotation);
        let mut view = self.view[index];
        let curve = match &mut c.curve_neg {
            Some(neg) if self.negative => neg,
            _ => &mut c.curve,
        };
        let mut linear = false;
        theme::card_with(
            ui,
            "Response curve",
            |ui| linear = ui.small_button("↺ Reset to linear").clicked(),
            |ui| {
                ui.horizontal(|ui| {
                    ui.label("Plot range: head");
                    ui.add(DragValue::new(&mut view[0]).range(5.0..=180.0).suffix(unit));
                    ui.label("game");
                    ui.add(DragValue::new(&mut view[1]).range(5.0..=360.0).suffix(unit));
                });
                // Never hide existing points.
                let mut max = view;
                for p in &curve.points {
                    max = [max[0].max(p[0]), max[1].max(p[1])];
                }
                self.plot(ui, curve, max, (height - 400.0).clamp(220.0, 460.0));
                theme::hint(
                    ui,
                    "Drag points. Double-click adds one, right-click removes it.",
                );
            },
        );
        self.view[index] = view;
        if linear {
            let curve = match &mut c.curve_neg {
                Some(neg) if self.negative => neg,
                _ => &mut c.curve,
            };
            curve.points.clear();
        }
    }

    fn plot(&mut self, ui: &mut egui::Ui, curve: &mut Curve, max: [f64; 2], height: f32) {
        let size = vec2(ui.available_width(), height);
        let (r, p) = ui.allocate_painter(size, Sense::click_and_drag());
        let rect = r.rect.shrink(8.0);
        let to_screen = |q: [f64; 2]| {
            pos2(
                rect.left() + (q[0] / max[0]) as f32 * rect.width(),
                rect.bottom() - (q[1] / max[1]) as f32 * rect.height(),
            )
        };
        let from_screen = |s: egui::Pos2| {
            [
                f64::from((s.x - rect.left()) / rect.width()) * max[0],
                f64::from((rect.bottom() - s.y) / rect.height()) * max[1],
            ]
        };
        let hit = |points: &[[f64; 2]], at: egui::Pos2| {
            curve_edit::hit(points, [at.x, at.y], HIT_RADIUS, |q| {
                let s = to_screen(q);
                [s.x, s.y]
            })
        };

        // Points as shown (and as edited): the stored curve with its origin.
        let mut points = curve.points.clone();
        curve_edit::materialize(&mut points, max);
        let mut edited = false;

        if r.double_clicked_by(PointerButton::Primary) {
            if let Some(at) = r.interact_pointer_pos() {
                curve_edit::add(&mut points, from_screen(at), max);
                edited = true;
            }
        } else if r.secondary_clicked() {
            if let Some(i) = r.interact_pointer_pos().and_then(|at| hit(&points, at)) {
                curve_edit::remove(&mut points, i);
                edited = true;
            }
        } else if r.drag_started_by(PointerButton::Primary) {
            self.dragging = ui
                .input(|i| i.pointer.press_origin())
                .and_then(|at| hit(&points, at));
        }
        if let (true, Some(i), Some(at)) = (
            r.dragged_by(PointerButton::Primary),
            self.dragging,
            r.interact_pointer_pos(),
        ) {
            curve_edit::move_to(&mut points, i, from_screen(at), max);
            edited = true;
        }
        if r.drag_stopped() {
            self.dragging = None;
        }
        if edited {
            curve.points = points.clone();
        }

        let v = ui.visuals();
        p.rect_filled(r.rect, 4.0, v.extreme_bg_color);
        let grid = Stroke::new(1.0_f32, v.weak_text_color().gamma_multiply(0.3));
        for i in 0..=6 {
            let t = f64::from(i) / 6.0;
            p.vline(to_screen([t * max[0], 0.0]).x, rect.y_range(), grid);
            p.hline(rect.x_range(), to_screen([0.0, t * max[1]]).y, grid);
        }
        p.line_segment(
            [to_screen([0.0, 0.0]), to_screen([max[0].min(max[1]); 2])],
            Stroke::new(1.0_f32, v.weak_text_color()),
        );
        let compiled = curve.compile();
        let line = (0..=200)
            .map(|i| {
                let x = f64::from(i) / 200.0 * max[0];
                to_screen([x, compiled.eval(x).clamp(0.0, max[1])])
            })
            .collect();
        p.add(egui::Shape::line(
            line,
            Stroke::new(2.0_f32, v.selection.stroke.color),
        ));
        for &q in &points {
            p.circle(
                to_screen(q),
                5.0,
                v.selection.bg_fill,
                Stroke::new(1.0_f32, Color32::WHITE),
            );
        }
        if let Some(at) = r.hover_pos() {
            let q = from_screen(at);
            p.text(
                rect.left_top(),
                egui::Align2::LEFT_TOP,
                format!("in {:.1}  out {:.1}", q[0], q[1]),
                egui::FontId::monospace(12.0),
                v.text_color(),
            );
        }
    }
}
