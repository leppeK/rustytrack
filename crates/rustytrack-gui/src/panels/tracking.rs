//! The dashboard: camera, 3D head, assistant and axis readouts.

use eframe::egui::{self, Align2, Color32, FontId, Rect, Sense, Stroke, Ui, pos2, vec2};
use rt_core::{Axis, Pose, Vec3};
use rt_pipeline::Status;
use rt_pipeline::profile::InputConfig;
use rt_tracker_pt::GOOD_CONFIDENCE;

use super::preview::PreviewView;
use crate::advice::{Advice, Level};
use crate::format::fixed;
use crate::projection::{project, transform};
use crate::theme;

/// Width from which camera and head sit side by side.
const SIDE_BY_SIDE: f32 = 700.0;
/// Height taken by everything below the two pictures.
const BELOW_PICTURES: f32 = 388.0;
const ROW: f32 = 23.0;

pub struct View<'a> {
    pub running: bool,
    pub status: Status,
    pub advice: Advice,
    pub input: &'a InputConfig,
    /// Visible height of the page.
    pub height: f32,
}

pub fn show(ui: &mut Ui, preview: &mut PreviewView, view: &View) {
    let width = ui.available_width();
    if width >= SIDE_BY_SIDE {
        let column = (width - ui.spacing().item_spacing.x) / 2.0 - 30.0;
        let height = (column * 0.75)
            .min(view.height - BELOW_PICTURES)
            .max(140.0)
            .floor();
        ui.columns(2, |c| {
            preview.show(&mut c[0], view.running, view.input, height);
            head_card(&mut c[1], &view.status.output, height);
        });
    } else {
        let height = ((width - 30.0) * 0.6).min(340.0).floor();
        preview.show(ui, view.running, view.input, height);
        head_card(ui, &view.status.output, height);
    }
    assistant(ui, view);
    axes(ui, &view.status);
}

fn head_card(ui: &mut Ui, pose: &Pose, height: f32) {
    theme::card_with(
        ui,
        "Head",
        |ui| theme::hint(ui, "mirrored, after curves").surrender_focus(),
        |ui| head(ui, pose, height),
    );
}

/// The assistant message and the confidence meter, in a box of fixed height.
fn assistant(ui: &mut Ui, view: &View) {
    theme::plain_card(ui, |ui| {
        const HEIGHT: f32 = 40.0;
        const METER: f32 = 220.0;
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
        let a = &view.advice;
        let color = theme::level_color(a.level);
        let icon = match a.level {
            Level::Info => "ℹ",
            Level::Good => "✔",
            Level::Warn => "⚠",
            Level::Error => "✖",
        };
        let p = ui.painter();
        let centre = rect.left_center() + vec2(20.0, 0.0);
        p.circle_filled(centre, 18.0, color.gamma_multiply(0.18));
        p.text(
            centre,
            Align2::CENTER_CENTER,
            icon,
            FontId::proportional(18.0),
            color,
        );
        let text = Rect::from_min_max(
            rect.min + vec2(50.0, 0.0),
            rect.max - vec2(METER + 16.0, 0.0),
        );
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(text));
        child.spacing_mut().item_spacing.y = 2.0;
        child.add(egui::Label::new(egui::RichText::new(&a.title).strong()).truncate());
        theme::hint(&mut child, &a.detail);
        response.on_hover_text(format!("{}\n{}", a.title, a.detail));

        let meter =
            Rect::from_min_size(pos2(rect.right() - METER, rect.top()), vec2(METER, HEIGHT));
        confidence(ui, meter, view.running.then_some(view.status.confidence));
    });
}

fn confidence(ui: &Ui, rect: Rect, value: Option<f32>) {
    let p = ui.painter();
    let v = ui.visuals();
    let font = FontId::proportional(12.5);
    p.text(
        rect.left_top() + vec2(0.0, 6.0),
        Align2::LEFT_TOP,
        "Confidence",
        font.clone(),
        v.weak_text_color(),
    );
    let text = value.map_or_else(
        || "  –".to_owned(),
        |c| format!("{}%", fixed(f64::from(c) * 100.0, 3, 0)),
    );
    p.text(
        rect.right_top() + vec2(0.0, 6.0),
        Align2::RIGHT_TOP,
        text,
        FontId::monospace(12.5),
        v.text_color(),
    );
    let track = Rect::from_min_max(
        pos2(rect.left(), rect.bottom() - 13.0),
        pos2(rect.right(), rect.bottom() - 5.0),
    );
    p.rect_filled(track, 4.0, v.extreme_bg_color);
    if let Some(c) = value.filter(|c| *c > 0.0) {
        let color = if c >= GOOD_CONFIDENCE {
            theme::GOOD
        } else {
            theme::WARN
        };
        let mut fill = track;
        fill.set_width(track.width() * c.min(1.0));
        p.rect_filled(fill, 4.0, color);
    }
}

fn axis_info(axis: Axis) -> (&'static str, f64, &'static str) {
    match axis {
        Axis::Yaw => ("Yaw", 90.0, "°"),
        Axis::Pitch => ("Pitch", 90.0, "°"),
        Axis::Roll => ("Roll", 90.0, "°"),
        Axis::X => ("X · sideways", 50.0, "cm"),
        Axis::Y => ("Y · height", 50.0, "cm"),
        Axis::Z => ("Z · distance", 100.0, "cm"),
    }
}

/// One row per axis: name, raw bar and value, output bar and value.
fn axes(ui: &mut Ui, st: &Status) {
    theme::card(ui, "Axes", |ui| {
        const NAME: f32 = 110.0;
        const VALUE: f32 = 84.0;
        const GAP: f32 = 16.0;
        ui.spacing_mut().item_spacing.y = 0.0;
        let width = ui.available_width();
        let bar = ((width - NAME - 2.0 * VALUE - GAP) / 2.0).max(40.0);
        let columns = [NAME, NAME + bar + VALUE + GAP];

        let (head, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
        for (x, title) in columns
            .into_iter()
            .zip(["Raw from tracker", "Sent to game"])
        {
            ui.painter().text(
                head.left_top() + vec2(x, 0.0),
                Align2::LEFT_TOP,
                title,
                FontId::proportional(12.0),
                ui.visuals().weak_text_color(),
            );
        }
        for axis in Axis::ALL {
            let (name, range, unit) = axis_info(axis);
            let (row, response) = ui.allocate_exact_size(vec2(width, ROW), Sense::hover());
            response.on_hover_text(format!("Bar range ±{range} {unit}"));
            let p = ui.painter();
            p.text(
                row.left_center(),
                Align2::LEFT_CENTER,
                name,
                FontId::proportional(14.0),
                ui.visuals().text_color(),
            );
            for (i, (x, pose)) in columns.into_iter().zip([&st.raw, &st.output]).enumerate() {
                let rect = Rect::from_min_size(
                    pos2(row.left() + x, row.center().y - 5.0),
                    vec2(bar, 10.0),
                );
                let color = if i == 0 { theme::IDLE } else { theme::ACCENT };
                centred_bar(ui, rect, pose[axis] / range, color);
                ui.painter().text(
                    pos2(rect.right() + VALUE, row.center().y),
                    Align2::RIGHT_CENTER,
                    format!("{} {unit:<2}", fixed(pose[axis], 7, 1)),
                    FontId::monospace(13.0),
                    ui.visuals().text_color(),
                );
            }
        }
    });
}

/// A bar growing from the centre; `frac` in -1..1.
fn centred_bar(ui: &Ui, rect: Rect, frac: f64, color: Color32) {
    let p = ui.painter();
    p.rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
    let mid = rect.center().x;
    let end = mid + frac.clamp(-1.0, 1.0) as f32 * rect.width() / 2.0;
    p.rect_filled(
        Rect::from_x_y_ranges(mid.min(end)..=mid.max(end), rect.y_range()),
        2.0,
        color,
    );
    p.vline(
        mid,
        rect.expand(2.0).y_range(),
        Stroke::new(1.0_f32, ui.visuals().weak_text_color()),
    );
}

/// Wireframe head with a nose, moved by `pose`.
fn head(ui: &mut Ui, pose: &Pose, height: f32) {
    const W: f64 = 7.5;
    const H: f64 = 10.0;
    const D: f64 = 9.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    ui.painter()
        .rect_filled(rect, 8.0, ui.visuals().extreme_bg_color);
    let p = ui.painter_at(rect);
    let scale = f64::from(rect.height().min(rect.width())) / 38.0;
    let c = rect.center();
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
    let ghost = Stroke::new(1.0_f32, ui.visuals().weak_text_color().gamma_multiply(0.35));
    for i in 0..8 {
        for bit in [1, 2, 4] {
            if i & bit == 0 {
                line(&Pose::ZERO, corner(i), corner(i | bit), ghost);
                // The face is drawn in the accent colour.
                let front = bit != 4 && i & 4 != 0;
                let stroke = if front {
                    Stroke::new(2.5_f32, theme::ACCENT)
                } else {
                    Stroke::new(1.0_f32, text)
                };
                line(pose, corner(i), corner(i | bit), stroke);
            }
        }
    }
    let nose = Stroke::new(3.0_f32, theme::ACCENT);
    let tip = [0.0, -1.0, D + 5.0];
    for base in [[0.0, 2.0, D], [-2.0, -2.5, D], [2.0, -2.5, D]] {
        line(pose, base, tip, nose);
    }
    for x in [-3.5, 3.5] {
        p.circle_filled(screen(pose, [x, 3.5, D]), 3.5, text);
    }
}
