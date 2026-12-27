use std::path::PathBuf;
use std::time::Duration;

use eframe::egui;
use rt_mapping::MappingConfig;
use rt_pipeline::{Command, Profile};

use crate::backend::{Backend, Event, LocalBackend};
use crate::document::{self, Document};
use crate::panels::{
    self, games::GamesState, hotkeys::HotkeysState, input::InputState, mapping::MappingState,
    preview::PreviewView,
};

const FRAME: Duration = Duration::from_millis(33);

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Tracking,
    Input,
    Filter,
    Mapping,
    Outputs,
    Hotkeys,
    Games,
}

const TABS: [(Tab, &str); 7] = [
    (Tab::Tracking, "Tracking"),
    (Tab::Input, "Input"),
    (Tab::Filter, "Filter"),
    (Tab::Mapping, "Mapping"),
    (Tab::Outputs, "Outputs"),
    (Tab::Hotkeys, "Hotkeys"),
    (Tab::Games, "Games"),
];

/// An action on the profile that would lose unsaved changes, or needs a yes.
#[derive(Clone, PartialEq)]
enum Pending {
    Load(String),
    New,
    Delete,
    Quit,
}

pub struct App {
    backend: Box<dyn Backend>,
    doc: Document,
    /// The profile the running pipeline was started or last updated with.
    applied: Option<Profile>,
    bound_hotkeys: Vec<rt_hotkeys::Binding>,
    tab: Tab,
    error: Option<String>,
    profiles_dir: Option<PathBuf>,
    profiles: Vec<String>,
    save_as: Option<String>,
    pending: Option<Pending>,
    quitting: bool,
    input: InputState,
    mapping: MappingState,
    games: GamesState,
    hotkeys: HotkeysState,
    preview: PreviewView,
}

impl App {
    pub fn new() -> Self {
        let mut app = Self {
            backend: Box::new(LocalBackend::default()),
            doc: Document::new(),
            applied: None,
            tab: Tab::Tracking,
            error: None,
            profiles_dir: None,
            profiles: Vec::new(),
            save_as: None,
            pending: None,
            quitting: false,
            input: InputState::default(),
            mapping: MappingState::default(),
            games: GamesState::default(),
            hotkeys: HotkeysState::default(),
            preview: PreviewView::default(),
            bound_hotkeys: Vec::new(),
        };
        match rt_platform::profiles_dir() {
            Ok(dir) => {
                app.profiles = document::list(&dir);
                if app.profiles.iter().any(|p| p == "default")
                    && let Err(e) = app.doc.load(&dir, "default")
                {
                    app.error = Some(e.to_string());
                }
                app.profiles_dir = Some(dir);
            }
            Err(e) => app.error = Some(e.to_string()),
        }
        app
    }

    fn start(&mut self) {
        self.error = None;
        self.applied = None;
        self.preview.clear();
        if let Err(e) = self.backend.start(&self.doc.profile) {
            self.error = Some(format!("Cannot start tracking: {e}"));
        }
    }

    fn handle_backend_events(&mut self) {
        match self.backend.poll_event() {
            Some(Event::Started(profile)) => {
                self.bound_hotkeys = profile.hotkeys.clone();
                self.applied = Some(*profile);
            }
            Some(Event::StartFailed(e)) => {
                self.error = Some(format!("Cannot start tracking: {e}"));
            }
            Some(Event::Exited(result)) => {
                self.applied = None;
                self.error = Some(match result {
                    Ok(()) => "Tracking stopped unexpectedly".into(),
                    Err(e) => format!("Tracking failed: {e}"),
                });
            }
            None => {}
        }
    }

    fn stop(&mut self) {
        self.applied = None;
        if let Err(e) = self.backend.stop() {
            self.error = Some(format!("Tracking failed: {e}"));
        }
    }

    /// Sends filter and mapping edits to the running pipeline.
    fn apply_live(&mut self, ctx: &egui::Context) {
        let Some(applied) = &mut self.applied else {
            return;
        };
        let current = &self.doc.profile;
        if applied.filter != current.filter {
            applied.filter = current.filter.clone();
            self.backend
                .send(Command::SetFilter(rt_filter::build(&current.filter)));
        }
        // Unbound while capturing, so pressing a bound input does not fire it.
        let hotkeys: &[_] = if self.hotkeys.capturing() {
            &[]
        } else {
            &current.hotkeys
        };
        if self.bound_hotkeys != hotkeys {
            self.bound_hotkeys = hotkeys.to_vec();
            if let Err(e) = self.backend.bind_hotkeys(hotkeys) {
                self.error = Some(format!("Cannot bind hotkeys: {e}"));
            }
        }
        // Wait until a drag has finished instead of sending every frame.
        if applied.mapping != current.mapping && !ctx.input(|i| i.pointer.any_down()) {
            applied.mapping = current.mapping.clone();
            self.backend
                .send(Command::SetMapping(Box::new(MappingConfig::clone(
                    &current.mapping,
                ))));
        }
    }

    fn perform(&mut self, action: Pending, ctx: &egui::Context) {
        let Some(dir) = self.profiles_dir.clone() else {
            if action == Pending::Quit {
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        };
        let result = match action {
            Pending::Load(name) => self.doc.load(&dir, &name),
            Pending::New => {
                self.doc = Document::new();
                Ok(())
            }
            Pending::Delete => self.doc.delete(&dir),
            Pending::Quit => {
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                Ok(())
            }
        };
        if let Err(e) = result {
            self.error = Some(e.to_string());
        }
        self.profiles = document::list(&dir);
    }

    /// Runs `action` now, or asks first if it would discard something.
    fn request(&mut self, action: Pending, ctx: &egui::Context) {
        if action == Pending::Delete || self.doc.dirty() {
            self.pending = Some(action);
        } else {
            self.perform(action, ctx);
        }
    }

    fn save(&mut self, name: &str) {
        let Some(dir) = &self.profiles_dir else {
            return;
        };
        match self.doc.save_as(dir, name) {
            Ok(()) => self.save_as = None,
            Err(e) => self.error = Some(format!("Cannot save: {e}")),
        }
        self.profiles = document::list(dir);
    }

    fn profile_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Profile:");
            let current = self.doc.name.clone().unwrap_or_else(|| "(unsaved)".into());
            let mut load = None;
            egui::ComboBox::from_id_salt("profile")
                .selected_text(&current)
                .show_ui(ui, |ui| {
                    for name in &self.profiles {
                        if ui.selectable_label(*name == current, name).clicked() {
                            load = Some(name.clone());
                        }
                    }
                });
            if let Some(name) = load {
                self.request(Pending::Load(name), ui.ctx());
            }
            if ui.button("New").clicked() {
                self.request(Pending::New, ui.ctx());
            }
            if ui
                .add_enabled(self.doc.dirty(), egui::Button::new("Save"))
                .clicked()
            {
                match self.doc.name.clone() {
                    Some(name) => self.save(&name),
                    None => self.save_as = Some("default".into()),
                }
            }
            if ui.button("Save As…").clicked() {
                self.save_as = Some(self.doc.name.clone().unwrap_or_default());
            }
            if ui
                .add_enabled(self.doc.name.is_some(), egui::Button::new("Delete"))
                .clicked()
            {
                self.request(Pending::Delete, ui.ctx());
            }
            if self.doc.dirty() {
                ui.colored_label(ui.visuals().warn_fg_color, "● modified");
            }
        });

        if let Some(mut name) = self.save_as.take() {
            let mut keep = true;
            let mut save = false;
            ui.horizontal(|ui| {
                ui.label("Save as:");
                let edit = ui.text_edit_singleline(&mut name);
                save = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                save |= ui.button("OK").clicked();
                keep = !ui.button("Cancel").clicked();
            });
            if keep {
                self.save_as = Some(name.clone());
                if save {
                    self.save(&name);
                }
            }
        }

        if let Some(action) = self.pending.clone() {
            ui.horizontal(|ui| {
                let question = match action {
                    Pending::Delete => "Delete this profile?",
                    Pending::Quit => "Quit without saving changes?",
                    _ => "Discard unsaved changes?",
                };
                ui.colored_label(ui.visuals().warn_fg_color, question);
                if ui.button("Yes").clicked() {
                    self.pending = None;
                    self.perform(action.clone(), ui.ctx());
                }
                if ui.button("No").clicked() {
                    self.pending = None;
                }
            });
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.handle_backend_events();
        if ctx.input(|i| i.viewport().close_requested()) && self.doc.dirty() && !self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.pending = Some(Pending::Quit);
        }

        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            self.profile_bar(ui);
            ui.horizontal_wrapped(|ui| {
                for (tab, label) in TABS {
                    ui.selectable_value(&mut self.tab, tab, label);
                }
            });
        });

        let restart = self
            .applied
            .as_ref()
            .is_some_and(|a| document::needs_restart(a, &self.doc.profile));
        let diagnostics = self.backend.diagnostics();
        if restart || self.error.is_some() || !diagnostics.is_empty() {
            egui::TopBottomPanel::bottom("messages").show(ctx, |ui| {
                if restart {
                    ui.horizontal(|ui| {
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            "Restart tracking to apply input/output changes.",
                        );
                        if ui.button("Restart now").clicked() {
                            self.start();
                        }
                    });
                }
                for d in &diagnostics {
                    ui.colored_label(ui.visuals().warn_fg_color, d);
                }
                if let Some(e) = self.error.clone() {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(ui.visuals().error_fg_color, e);
                        if ui.button("Dismiss").clicked() {
                            self.error = None;
                        }
                    });
                }
            });
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| match self.tab {
                    Tab::Tracking => {
                        match panels::tracking::show(ui, self.backend.as_ref()) {
                            Some(panels::tracking::Action::Start) => self.start(),
                            Some(panels::tracking::Action::Stop) => self.stop(),
                            None => {}
                        }
                        self.preview
                            .show(ui, self.backend.as_ref(), &self.doc.profile.input);
                    }
                    Tab::Input => {
                        self.preview
                            .show(ui, self.backend.as_ref(), &self.doc.profile.input);
                        self.input.show(ui, &mut self.doc.profile.input);
                    }
                    Tab::Hotkeys => self.hotkeys.show(ui, &mut self.doc.profile.hotkeys),
                    Tab::Filter => panels::filter::show(ui, &mut self.doc.profile.filter),
                    Tab::Mapping => self.mapping.show(ui, &mut self.doc.profile.mapping),
                    Tab::Outputs => panels::outputs::show(ui, &mut self.doc.profile.outputs),
                    Tab::Games => self.games.show(ui, &self.doc.profile.outputs),
                });
        });

        // Finish a capture even while another tab is open.
        self.hotkeys.poll(&mut self.doc.profile.hotkeys);
        self.apply_live(ctx);
        if self.backend.is_running()
            || self.backend.is_starting()
            || self.hotkeys.capturing()
            || ctx.input(|i| i.focused)
        {
            ctx.request_repaint_after(FRAME);
        }
    }
}
