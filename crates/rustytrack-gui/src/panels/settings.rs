use std::path::Path;

use eframe::egui::{self, Ui};

use crate::theme::{self, label};

pub fn show(ui: &mut Ui, light: &mut bool, profiles: Option<&Path>) {
    theme::card(ui, "Appearance", |ui| {
        theme::form(ui, "appearance", |ui| {
            label(ui, "Theme", "");
            ui.horizontal(|ui| {
                ui.selectable_value(light, false, "Dark");
                ui.selectable_value(light, true, "Light");
            });
            ui.end_row();
            label(ui, "Zoom", "Ctrl and + / - / 0");
            ui.horizontal(egui::gui_zoom::zoom_menu_buttons);
            ui.end_row();
        });
    });
    theme::card(ui, "About", |ui| {
        theme::form(ui, "about", |ui| {
            label(ui, "rustytrack", "");
            ui.label(format!("version {}", env!("CARGO_PKG_VERSION")));
            ui.end_row();
            label(ui, "License", "");
            ui.label(env!("CARGO_PKG_LICENSE"));
            ui.end_row();
            label(ui, "Source code", "");
            ui.hyperlink(env!("CARGO_PKG_REPOSITORY"));
            ui.end_row();
            label(ui, "Profiles folder", "");
            let dir = profiles.map_or_else(|| "unavailable".into(), |p| p.display().to_string());
            theme::hint(ui, &dir);
            ui.end_row();
        });
    });
}
