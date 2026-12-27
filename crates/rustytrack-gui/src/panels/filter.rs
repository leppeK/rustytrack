use eframe::egui::{self, Slider};
use rt_filter::{FilterConfig, OneEuroParams};

fn name(f: &FilterConfig) -> &'static str {
    match f {
        FilterConfig::Accela(_) => "Accela",
        FilterConfig::OneEuro(_) => "One Euro",
        FilterConfig::Ewma(_) => "EWMA",
        FilterConfig::Deadzone(_) => "Deadzone",
        FilterConfig::Chain { .. } => "Chain",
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

pub fn show(ui: &mut egui::Ui, config: &mut FilterConfig) {
    // Edited as a list of stages; a single stage is stored without a chain.
    let mut stages = match &*config {
        FilterConfig::Chain { filters } => filters.clone(),
        single => vec![single.clone()],
    };
    if stages.is_empty() {
        ui.label("No filtering.");
    }
    let count = stages.len();
    let mut remove = None;
    let mut up = None;
    for (i, f) in stages.iter_mut().enumerate() {
        ui.push_id(i, |ui| {
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("kind")
                        .selected_text(name(f))
                        .show_ui(ui, |ui| {
                            for k in kinds() {
                                let on = name(&k) == name(f);
                                if ui.selectable_label(on, name(&k)).clicked() && !on {
                                    *f = k;
                                }
                            }
                        });
                    if count > 1 && i > 0 && ui.button("⬆").clicked() {
                        up = Some(i);
                    }
                    if ui.button("Remove").clicked() {
                        remove = Some(i);
                    }
                });
                params(ui, f);
            });
        });
    }
    if let Some(i) = up {
        stages.swap(i, i - 1);
    }
    if let Some(i) = remove {
        stages.remove(i);
    }
    ui.menu_button("Add stage", |ui| {
        for k in kinds() {
            if ui.button(name(&k)).clicked() {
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

fn slider(ui: &mut egui::Ui, label: &str, v: &mut f64, range: std::ops::RangeInclusive<f64>) {
    ui.add(
        Slider::new(v, range)
            .text(label)
            .clamping(egui::SliderClamping::Never),
    );
}

fn params(ui: &mut egui::Ui, f: &mut FilterConfig) {
    match f {
        FilterConfig::Accela(c) => {
            slider(ui, "rotation smoothing", &mut c.rot.smoothing, 0.1..=10.0);
            slider(ui, "rotation deadzone (°)", &mut c.rot.deadzone, 0.0..=2.0);
            slider(ui, "position smoothing", &mut c.pos.smoothing, 0.1..=10.0);
            slider(ui, "position deadzone (cm)", &mut c.pos.deadzone, 0.0..=2.0);
        }
        FilterConfig::OneEuro(c) => {
            one_euro(ui, "rotation", &mut c.rot);
            one_euro(ui, "position", &mut c.pos);
        }
        FilterConfig::Ewma(c) => {
            slider(ui, "rotation alpha", &mut c.alpha_rot, 0.01..=1.0);
            slider(ui, "position alpha", &mut c.alpha_pos, 0.01..=1.0);
        }
        FilterConfig::Deadzone(c) => {
            slider(ui, "rotation (°)", &mut c.rot, 0.0..=5.0);
            slider(ui, "position (cm)", &mut c.pos, 0.0..=5.0);
        }
        FilterConfig::Chain { .. } => {
            ui.weak("Nested chain: edit the profile file to change it.");
        }
    }
}

fn one_euro(ui: &mut egui::Ui, group: &str, p: &mut OneEuroParams) {
    slider(
        ui,
        &format!("{group} min cutoff (Hz)"),
        &mut p.min_cutoff,
        0.05..=10.0,
    );
    slider(ui, &format!("{group} beta"), &mut p.beta, 0.0..=2.0);
    slider(
        ui,
        &format!("{group} derivative cutoff (Hz)"),
        &mut p.d_cutoff,
        0.1..=10.0,
    );
}
