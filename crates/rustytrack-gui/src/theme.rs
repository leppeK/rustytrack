//! Visual style and the few shared building blocks.

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Margin, Response, RichText, Sense, Stroke,
    TextStyle, Theme, Ui, vec2,
};

use crate::advice::Level;

pub const ACCENT: Color32 = Color32::from_rgb(226, 118, 52);
pub const GOOD: Color32 = Color32::from_rgb(62, 180, 112);
pub const WARN: Color32 = Color32::from_rgb(222, 160, 36);
pub const BAD: Color32 = Color32::from_rgb(222, 80, 72);
pub const IDLE: Color32 = Color32::from_rgb(128, 136, 148);

/// Width of the label column, so forms in different cards line up.
pub const LABEL_WIDTH: f32 = 180.0;

pub fn level_color(level: Level) -> Color32 {
    match level {
        Level::Info => IDLE,
        Level::Good => GOOD,
        Level::Warn => WARN,
        Level::Error => BAD,
    }
}

struct Palette {
    background: Color32,
    panel: Color32,
    card: Color32,
    field: Color32,
    widget: Color32,
    hover: Color32,
    line: Color32,
    text: Color32,
    muted: Color32,
}

const DARK: Palette = Palette {
    background: Color32::from_rgb(20, 23, 28),
    panel: Color32::from_rgb(26, 29, 36),
    card: Color32::from_rgb(31, 35, 43),
    field: Color32::from_rgb(17, 19, 24),
    widget: Color32::from_rgb(47, 53, 64),
    hover: Color32::from_rgb(60, 67, 80),
    line: Color32::from_rgb(48, 54, 65),
    text: Color32::from_rgb(222, 226, 233),
    muted: Color32::from_rgb(144, 152, 166),
};

const LIGHT: Palette = Palette {
    background: Color32::from_rgb(240, 242, 245),
    panel: Color32::from_rgb(250, 251, 252),
    card: Color32::WHITE,
    field: Color32::from_rgb(234, 237, 242),
    widget: Color32::from_rgb(226, 230, 236),
    hover: Color32::from_rgb(212, 218, 226),
    line: Color32::from_rgb(220, 224, 231),
    text: Color32::from_rgb(34, 39, 48),
    muted: Color32::from_rgb(100, 108, 122),
};

pub fn install(ctx: &egui::Context) {
    for (theme, p) in [(Theme::Dark, &DARK), (Theme::Light, &LIGHT)] {
        ctx.style_mut_of(theme, |style| apply(style, p));
    }
}

fn apply(style: &mut egui::Style, p: &Palette) {
    let font = |size| FontId::new(size, FontFamily::Proportional);
    style.text_styles = [
        (TextStyle::Heading, font(21.0)),
        (TextStyle::Body, font(14.5)),
        (TextStyle::Button, font(14.5)),
        (TextStyle::Small, font(12.0)),
        (TextStyle::Monospace, FontId::monospace(13.0)),
    ]
    .into();

    let s = &mut style.spacing;
    s.item_spacing = vec2(8.0, 8.0);
    s.button_padding = vec2(12.0, 5.0);
    s.interact_size = vec2(40.0, 26.0);
    s.slider_width = 220.0;
    s.combo_width = 140.0;
    s.icon_width = 18.0;
    s.menu_margin = Margin::same(8);
    s.window_margin = Margin::same(16);
    // Floating bars never take width away from the content.
    s.scroll = egui::style::ScrollStyle::floating();

    let v = &mut style.visuals;
    v.panel_fill = p.background;
    v.window_fill = p.panel;
    v.extreme_bg_color = p.field;
    v.faint_bg_color = p.panel;
    v.code_bg_color = p.field;
    v.window_stroke = Stroke::new(1.0_f32, p.line);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(8);
    v.warn_fg_color = WARN;
    v.error_fg_color = BAD;
    v.hyperlink_color = ACCENT;
    v.weak_text_color = Some(p.muted);
    v.selection.bg_fill = ACCENT.gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(1.5_f32, ACCENT);
    v.slider_trailing_fill = true;

    let radius = CornerRadius::same(5);
    let w = &mut v.widgets;
    for state in [
        &mut w.noninteractive,
        &mut w.inactive,
        &mut w.hovered,
        &mut w.active,
        &mut w.open,
    ] {
        state.corner_radius = radius;
        state.fg_stroke.color = p.text;
        state.expansion = 0.0;
    }
    w.noninteractive.bg_fill = p.panel;
    w.noninteractive.weak_bg_fill = p.panel;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.line);
    w.inactive.bg_fill = p.widget;
    w.inactive.weak_bg_fill = p.widget;
    w.inactive.bg_stroke = Stroke::NONE;
    w.hovered.bg_fill = p.hover;
    w.hovered.weak_bg_fill = p.hover;
    w.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT.gamma_multiply(0.7));
    w.active.bg_fill = p.hover;
    w.active.weak_bg_fill = p.hover;
    w.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    w.open.bg_fill = p.widget;
    w.open.weak_bg_fill = p.widget;
}

fn palette(ui: &Ui) -> &'static Palette {
    if ui.visuals().dark_mode {
        &DARK
    } else {
        &LIGHT
    }
}

pub fn bar_frame(ctx: &egui::Context, margin: Margin) -> egui::Frame {
    let p = if ctx.style().visuals.dark_mode {
        &DARK
    } else {
        &LIGHT
    };
    egui::Frame::new().fill(p.panel).inner_margin(margin)
}

fn frame(ui: &Ui) -> egui::Frame {
    let p = palette(ui);
    egui::Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0_f32, p.line))
        .corner_radius(10)
        .inner_margin(Margin::same(14))
}

/// A card without a title.
pub fn plain_card(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    frame(ui).show(ui, |ui| {
        ui.set_width(ui.available_width());
        body(ui);
    });
}

/// A titled section that fills the available width. `actions` are placed at
/// the right of the title, laid out right to left.
pub fn card_with(
    ui: &mut Ui,
    title: &str,
    actions: impl FnOnce(&mut Ui),
    body: impl FnOnce(&mut Ui),
) {
    frame(ui).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.set_height(26.0);
            ui.label(RichText::new(title).size(15.5).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), actions);
        });
        body(ui);
    });
}

pub fn card(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    card_with(ui, title, |_| {}, body);
}

/// A card with a reset-to-default button; returns whether it was clicked.
pub fn card_reset(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) -> bool {
    let mut reset = false;
    card_with(
        ui,
        title,
        |ui| {
            reset = ui
                .small_button("↺ Reset")
                .on_hover_text("Restore the default values of this section")
                .clicked();
        },
        body,
    );
    reset
}

/// A two-column settings grid.
pub fn form(ui: &mut Ui, id: &str, body: impl FnOnce(&mut Ui)) {
    egui::Grid::new(id)
        .num_columns(2)
        .min_col_width(LABEL_WIDTH)
        .spacing(vec2(16.0, 8.0))
        .show(ui, body);
}

/// The left cell of a [`form`] row.
pub fn label(ui: &mut Ui, text: &str, help: &str) {
    let r = ui.label(text);
    if !help.is_empty() {
        r.on_hover_text(help);
    }
}

/// One line of secondary text, cut off with the full text on hover.
pub fn hint(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Label::new(RichText::new(text).weak().size(13.0)).truncate())
}

/// A button whose size does not depend on its text.
pub fn button(ui: &mut Ui, text: &str, width: f32, fill: Option<Color32>) -> Response {
    let mut label = RichText::new(text);
    if fill.is_some() {
        label = label.color(Color32::WHITE).strong();
    }
    let mut b = egui::Button::new(label);
    if let Some(fill) = fill {
        b = b.fill(fill);
    }
    ui.add_sized(vec2(width, 34.0), b)
}

/// A status badge of fixed size.
pub fn pill(ui: &mut Ui, text: &str, color: Color32, width: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 30.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 15.0, color.gamma_multiply(0.18));
    p.circle_filled(rect.left_center() + vec2(16.0, 0.0), 5.0, color);
    p.text(
        rect.center() + vec2(8.0, 0.0),
        egui::Align2::CENTER_CENTER,
        text,
        FontId::proportional(14.0),
        ui.visuals().text_color(),
    );
    response
}
