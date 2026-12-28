use std::ops::RangeInclusive;

use eframe::egui::{self, Slider, Ui};
use rt_filter::{FilterConfig, OneEuroParams};

use crate::theme::{self, label};

fn name(f: &FilterConfig) -> &'static str {
    match f {
        FilterConfig::Accela(_) => "Accela",
        FilterConfig::OneEuro(_) => "One Euro",
        FilterConfig::Ewma(_) => "EWMA",
        FilterConfig::Deadzone(_) => "Deadzone",
        FilterConfig::Chain { .. } => "Chain",
    }
}

fn describe(f: &FilterConfig) -> &'static str {
    match f {
        FilterConfig::Accela(_) => "Steady when still, fast when you move. Good default.",
        FilterConfig::OneEuro(_) => "Low lag smoothing that adapts to speed.",
        FilterConfig::Ewma(_) => "Simple averaging; lower values are smoother but slower.",
        FilterConfig::Deadzone(_) => "Ignores small movements.",
        FilterConfig::Chain { .. } => "Nested chain: edit the profile file to change it.",
    }
}

fn kinds() -> [FilterConfig; 4] {
    [
        FilterConfig::Accela(Default::default()),
        FilterConfig::OneEuro(Default::default()),
        FilterConfig::Ewma(Default::default()),
        FilterConfig::Deadzone(Default::default()),
    ]
}

fn default_of(f: &FilterConfig) -> Option<FilterConfig> {
    kinds().into_iter().find(|k| name(k) == name(f))
}

pub fn show(ui: &mut Ui, config: &mut FilterConfig) {
    // Edited as a list of stages; a single stage is stored without a chain.
    let mut stages = match &*config {
        FilterConfig::Chain { filters } => filters.clone(),
        single => vec![single.clone()],
    };
    if stages.is_empty() {
        theme::hint(ui, "No filtering: the raw movement is used.");
    }
    let count = stages.len();
    let mut remove = None;
    let mut up = None;
    for (i, f) in stages.iter_mut().enumerate() {
        ui.push_id(i, |ui| {
            let mut reset = false;
            theme::card_with(
                ui,
                &format!("Stage {}", i + 1),
                |ui| {
                    if ui.small_button("🗑 Remove").clicked() {
                        remove = Some(i);
                    }
                    reset = ui
                        .small_button("↺ Reset")
                        .on_hover_text("Restore the default values of this filter")
                        .clicked();
                    if count > 1 && i > 0 && ui.small_button("⬆ Move up").clicked() {
                        up = Some(i);
                    }
                },
                |ui| {
                    theme::form(ui, "filter", |ui| {
                        label(ui, "Filter type", "");
                        egui::ComboBox::from_id_salt("kind")
                            .selected_text(name(f))
                            .show_ui(ui, |ui| {
                                for k in kinds() {
                                    let on = name(&k) == name(f);
                                    if ui
                                        .selectable_label(on, name(&k))
                                        .on_hover_text(describe(&k))
                                        .clicked()
                                        && !on
                                    {
                                        *f = k;
                                    }
                                }
                            });
                        ui.end_row();
                        params(ui, f);
                    });
                    theme::hint(ui, describe(f));
                    advanced(ui, f);
                },
            );
            if reset && let Some(d) = default_of(f) {
                *f = d;
            }
        });
    }
    if let Some(i) = up {
        stages.swap(i, i - 1);
    }
    if let Some(i) = remove {
        stages.remove(i);
    }
    ui.menu_button("➕ Add stage", |ui| {
        for k in kinds() {
            if ui.button(name(&k)).on_hover_text(describe(&k)).clicked() {
                stages.push(k);
                ui.close();
            }
        }
    });
    *config = match <[FilterConfig; 1]>::try_from(stages) {
        Ok([single]) => single,
        Err(filters) => FilterConfig::Chain { filters },
    };
}

fn row(ui: &mut Ui, text: &str, v: &mut f64, range: RangeInclusive<f64>, unit: &str, help: &str) {
    label(ui, text, help);
    ui.add(
        Slider::new(v, range)
            .suffix(unit)
            .clamping(egui::SliderClamping::Never),
    );
    ui.end_row();
}

fn params(ui: &mut Ui, f: &mut FilterConfig) {
    const SMOOTH: &str = "Higher is smoother and slower";
    const DEAD: &str = "Movement smaller than this is ignored";
    match f {
        FilterConfig::Accela(c) => {
            row(
                ui,
                "Rotation smoothing",
                &mut c.rot.smoothing,
                0.1..=10.0,
                "",
                SMOOTH,
            );
            row(
                ui,
                "Position smoothing",
                &mut c.pos.smoothing,
                0.1..=10.0,
                "",
                SMOOTH,
            );
        }
        FilterConfig::OneEuro(c) => {
            one_euro(ui, "Rotation", &mut c.rot);
            one_euro(ui, "Position", &mut c.pos);
        }
        FilterConfig::Ewma(c) => {
            let help = "Weight of the newest sample";
            row(ui, "Rotation alpha", &mut c.alpha_rot, 0.01..=1.0, "", help);
            row(ui, "Position alpha", &mut c.alpha_pos, 0.01..=1.0, "", help);
        }
        FilterConfig::Deadzone(c) => {
            row(ui, "Rotation deadzone", &mut c.rot, 0.0..=5.0, "°", DEAD);
            row(ui, "Position deadzone", &mut c.pos, 0.0..=5.0, " cm", DEAD);
        }
        FilterConfig::Chain { .. } => {}
    }
}

fn one_euro(ui: &mut Ui, group: &str, p: &mut OneEuroParams) {
    row(
        ui,
        &format!("{group} min cutoff"),
        &mut p.min_cutoff,
        0.05..=10.0,
        " Hz",
        "Lower is steadier when still",
    );
    row(
        ui,
        &format!("{group} beta"),
        &mut p.beta,
        0.0..=2.0,
        "",
        "Higher reduces lag during fast movement",
    );
}

fn advanced(ui: &mut Ui, f: &mut FilterConfig) {
    if !matches!(f, FilterConfig::Accela(_) | FilterConfig::OneEuro(_)) {
        return;
    }
    egui::CollapsingHeader::new("Advanced")
        .id_salt("filter-advanced")
        .show(ui, |ui| {
            theme::form(ui, "filter-advanced", |ui| match f {
                FilterConfig::Accela(c) => {
                    let help = "Movement smaller than this is ignored";
                    row(
                        ui,
                        "Rotation deadzone",
                        &mut c.rot.deadzone,
                        0.0..=2.0,
                        "°",
                        help,
                    );
                    row(
                        ui,
                        "Position deadzone",
                        &mut c.pos.deadzone,
                        0.0..=2.0,
                        " cm",
                        help,
                    );
                }
                FilterConfig::OneEuro(c) => {
                    for (text, p) in [
                        ("Rotation derivative cutoff", &mut c.rot),
                        ("Position derivative cutoff", &mut c.pos),
                    ] {
                        row(
                            ui,
                            text,
                            &mut p.d_cutoff,
                            0.1..=10.0,
                            " Hz",
                            "Speed estimate smoothing",
                        );
                    }
                }
                _ => {}
            });
        });
}
