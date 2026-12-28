use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, Margin, RichText, Sense, vec2};
use rt_mapping::MappingConfig;
use rt_pipeline::{Command, Profile, Status};

use crate::advice::{self, Advice};
use crate::backend::{Backend, Event, LocalBackend};
use crate::document::{self, Document};
use crate::format::{fixed, friendly_error, truncate};
use crate::panels::{
    self, games::GamesState, hotkeys::HotkeysState, input::InputState, mapping::MappingState,
    preview::PreviewView,
};
use crate::prefs::Prefs;
use crate::theme;

const FRAME: Duration = Duration::from_millis(33);
/// Least time between live updates while a control is being dragged.
const DRAG_INTERVAL: Duration = Duration::from_millis(100);
const SIDEBAR_WIDTH: f32 = 188.0;
/// Widest a settings page gets, for readability.
const PAGE_WIDTH: f32 = 860.0;
/// From this width the camera page shows the preview next to its settings.
const PREVIEW_BESIDE: f32 = 960.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Page {
    Tracking,
    Camera,
    Filter,
    Curves,
    Outputs,
    Hotkeys,
    Games,
    Settings,
}

impl Page {
    const ALL: [Page; 8] = [
        Page::Tracking,
        Page::Camera,
        Page::Filter,
        Page::Curves,
        Page::Outputs,
        Page::Hotkeys,
        Page::Games,
        Page::Settings,
    ];

    /// Icon, name and one-line description.
    fn info(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Page::Tracking => ("🎯", "Tracking", "Live view of your head"),
            Page::Camera => ("📷", "Camera & Model", "Where the movement comes from"),
            Page::Filter => ("💧", "Filter", "Smooth out jitter"),
            Page::Curves => (
                "📈",
                "Response curves",
                "How head movement becomes game view",
            ),
            Page::Outputs => ("📤", "Outputs", "Where the movement goes"),
            Page::Hotkeys => (
                "⌨",
                "Hotkeys",
                "Center and pause from your stick or keyboard",
            ),
            Page::Games => ("🎮", "Games", "Connect your games"),
            Page::Settings => ("⚙", "Settings & About", "Look and version"),
        }
    }

    fn id(self) -> String {
        format!("{self:?}").to_lowercase()
    }

    fn from_id(id: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|p| p.id() == id)
            .unwrap_or(Page::Tracking)
    }
}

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
    /// When settings were last sent to the running pipeline.
    sent: Instant,
    bound_hotkeys: Vec<rt_hotkeys::Binding>,
    page: Page,
    prefs: Prefs,
    saved_prefs: Prefs,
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
    pub fn new(prefs: Prefs) -> Self {
        let mut app = Self {
            backend: Box::new(LocalBackend::default()),
            doc: Document::new(),
            applied: None,
            sent: Instant::now(),
            page: Page::from_id(&prefs.page),
            saved_prefs: prefs.clone(),
            prefs,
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

    /// Sends edits that need no restart to the running pipeline.
    fn apply_live(&mut self, ctx: &egui::Context) {
        let Some(applied) = &mut self.applied else {
            return;
        };
        let current = &self.doc.profile;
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
        // A drag changes values every frame; repaints keep coming while
        // running, so the last value is always sent.
        if ctx.input(|i| i.pointer.any_down()) && self.sent.elapsed() < DRAG_INTERVAL {
            return;
        }
        if applied.filter != current.filter {
            applied.filter = current.filter.clone();
            self.sent = Instant::now();
            self.backend
                .send(Command::SetFilter(rt_filter::build(&current.filter)));
        }
        if applied.mapping != current.mapping {
            applied.mapping = current.mapping.clone();
            self.sent = Instant::now();
            self.backend
                .send(Command::SetMapping(Box::new(MappingConfig::clone(
                    &current.mapping,
                ))));
        }
        for cmd in document::live_changes(&mut applied.input, &current.input) {
            self.sent = Instant::now();
            self.backend.send(Command::Source(cmd));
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

    /// The top bar: profile on the left, tracking controls on the right.
    fn header(&mut self, ui: &mut egui::Ui, state: State, status: Status) {
        ui.horizontal(|ui| {
            ui.set_height(34.0);
            let current = self
                .doc
                .name
                .clone()
                .unwrap_or_else(|| "New profile".into());
            ui.label(RichText::new("Profile").weak());
            let mut load = None;
            egui::ComboBox::from_id_salt("profile")
                .width(150.0)
                .selected_text(truncate(&current, 18))
                .show_ui(ui, |ui| {
                    for name in &self.profiles {
                        if ui.selectable_label(*name == current, name).clicked() {
                            load = Some(name.clone());
                        }
                    }
                })
                .response
                .on_hover_text(&current);
            if let Some(name) = load {
                self.request(Pending::Load(name), ui.ctx());
            }
            let dirty = self.doc.dirty();
            let (dot, response) = ui.allocate_exact_size(vec2(12.0, 26.0), Sense::hover());
            if dirty {
                ui.painter().circle_filled(dot.center(), 4.5, theme::WARN);
                response.on_hover_text("Unsaved changes");
            }
            if ui.add_enabled(dirty, egui::Button::new("Save")).clicked() {
                match self.doc.name.clone() {
                    Some(name) => self.save(&name),
                    None => self.save_as = Some("default".into()),
                }
            }
            ui.menu_button("☰", |ui| {
                if ui.button("New profile").clicked() {
                    self.request(Pending::New, ui.ctx());
                    ui.close();
                }
                if ui.button("Save as…").clicked() {
                    self.save_as = Some(self.doc.name.clone().unwrap_or_default());
                    ui.close();
                }
                let delete = egui::Button::new("Delete…");
                if ui.add_enabled(self.doc.name.is_some(), delete).clicked() {
                    self.request(Pending::Delete, ui.ctx());
                    ui.close();
                }
            })
            .response
            .on_hover_text("Profile actions");

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.controls(ui, state, status);
            });
        });
    }

    /// Laid out right to left.
    fn controls(&mut self, ui: &mut egui::Ui, state: State, status: Status) {
        let running = self.backend.is_running();
        let starting = self.backend.is_starting();
        let (text, fill) = match (starting, running) {
            (true, _) => ("Starting…", theme::IDLE),
            (false, true) => ("⏹  Stop", theme::BAD),
            (false, false) => ("▶  Start", theme::ACCENT),
        };
        ui.add_enabled_ui(!starting, |ui| {
            if theme::button(ui, text, 112.0, Some(fill)).clicked() {
                if running {
                    self.stop();
                } else {
                    self.start();
                }
            }
        });
        ui.add_enabled_ui(running, |ui| {
            let frozen = running && status.frozen;
            let text = if frozen { "⏸ Frozen" } else { "⏸ Freeze" };
            if theme::button(ui, text, 92.0, frozen.then_some(theme::WARN))
                .on_hover_text("Hold the current view")
                .clicked()
            {
                self.backend.send(Command::SetFrozen(!frozen));
            }
            let off = running && !status.enabled;
            let text = if off { "Output off" } else { "Output on" };
            if theme::button(ui, text, 96.0, off.then_some(theme::WARN))
                .on_hover_text("Off sends a neutral pose to the game")
                .clicked()
            {
                self.backend.send(Command::SetEnabled(off));
            }
            if theme::button(ui, "🎯 Center", 92.0, None)
                .on_hover_text("Use your current head position as straight ahead")
                .clicked()
            {
                self.backend.send(Command::Center);
            }
        });
        ui.add_space(4.0);
        theme::pill(ui, state.text(), state.color(), 118.0);
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.label(
                RichText::new("rusty")
                    .size(22.0)
                    .strong()
                    .color(theme::ACCENT),
            );
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(-8.0);
            ui.label(RichText::new("track").size(22.0).strong());
        });
        ui.add_space(12.0);
        for page in Page::ALL {
            let (icon, name, _) = page.info();
            let on = self.page == page;
            let (rect, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
            let v = ui.visuals();
            let fill = if on {
                theme::ACCENT.gamma_multiply(0.18)
            } else if response.hovered() {
                v.widgets.hovered.weak_bg_fill
            } else {
                egui::Color32::TRANSPARENT
            };
            let p = ui.painter();
            p.rect_filled(rect, 8.0, fill);
            if on {
                let mark = egui::Rect::from_min_size(rect.min + vec2(0.0, 8.0), vec2(3.0, 20.0));
                p.rect_filled(mark, 2.0, theme::ACCENT);
            }
            let color = if on {
                theme::ACCENT
            } else {
                v.weak_text_color()
            };
            p.text(
                rect.left_center() + vec2(21.0, 0.0),
                egui::Align2::CENTER_CENTER,
                icon,
                egui::FontId::proportional(16.0),
                color,
            );
            p.text(
                rect.left_center() + vec2(40.0, 0.0),
                egui::Align2::LEFT_CENTER,
                name,
                egui::FontId::proportional(14.5),
                v.text_color(),
            );
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::SelectableLabel, true, name)
            });
            if response.clicked() {
                self.page = page;
            }
        }
    }

    /// The page title, with notices to its right in space that is always there.
    fn title(&mut self, ui: &mut egui::Ui, diagnostics: &[String]) {
        let (_, name, description) = self.page.info();
        let restart = self
            .applied
            .as_ref()
            .is_some_and(|a| document::needs_restart(a, &self.doc.profile));
        ui.horizontal(|ui| {
            ui.set_height(34.0);
            ui.heading(name);
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let notice = |ui: &mut egui::Ui, text: &str, full: &str, color| {
                    ui.add(egui::Label::new(RichText::new(text).color(color)).truncate())
                        .on_hover_text(full);
                };
                if let Some(e) = self.error.clone() {
                    if ui.button("Dismiss").clicked() {
                        self.error = None;
                    }
                    let text = format!("✖ {}", friendly_error(&e));
                    notice(ui, &text, &e, theme::BAD);
                } else if restart {
                    if ui.button("⟳ Restart now").clicked() {
                        self.start();
                    }
                    let text = "⚠ Restart tracking to apply device / output changes";
                    notice(ui, text, text, theme::WARN);
                } else if let Some(first) = diagnostics.first() {
                    let more = match diagnostics.len() {
                        1 => String::new(),
                        n => format!("(+{}) ", n - 1),
                    };
                    let text = format!("⚠ {more}{}", friendly_error(first));
                    notice(ui, &text, &diagnostics.join("\n"), theme::WARN);
                } else {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        theme::hint(ui, description);
                    });
                }
            });
        });
    }

    fn status_bar(&self, ui: &mut egui::Ui, status: Status) {
        let running = self.backend.is_running();
        let line = status_line(running.then_some(status), self.preview.stats());
        ui.add(egui::Label::new(RichText::new(&line).monospace().size(12.0).weak()).truncate())
            .on_hover_text(
                "Pose rate · camera-to-output latency · tracking confidence · LEDs seen · \
                 auto exposure state and exposure value",
            );
    }

    fn page(&mut self, ui: &mut egui::Ui, status: Status, advice: Advice) {
        let height = ui.available_height();
        let profile = &mut self.doc.profile;
        let running = self.backend.is_running();
        let live = panels::input::Live {
            applied: self.applied.as_ref().map(|a| &a.input),
            exposure: self.preview.stats().and_then(|s| s.exposure),
        };
        match self.page {
            Page::Tracking => panels::tracking::show(
                ui,
                &mut self.preview,
                &panels::tracking::View {
                    running,
                    status,
                    advice,
                    input: &profile.input,
                    height,
                },
            ),
            Page::Camera => {
                if ui.available_width() >= PREVIEW_BESIDE - 40.0 {
                    let width = ui.available_width();
                    ui.horizontal_top(|ui| {
                        let preview = (width * 0.4).floor();
                        ui.vertical(|ui| {
                            ui.set_width(width - preview - 8.0);
                            self.input.show(ui, &mut profile.input, live);
                        });
                        ui.vertical(|ui| {
                            ui.set_width(preview);
                            let picture = ((preview - 30.0) * 0.75).floor();
                            self.preview.show(ui, running, &profile.input, picture);
                        });
                    });
                } else {
                    self.preview.show(ui, running, &profile.input, 220.0);
                    self.input.show(ui, &mut profile.input, live);
                }
            }
            Page::Filter => panels::filter::show(ui, &mut profile.filter),
            Page::Curves => self.mapping.show(ui, &mut profile.mapping, height),
            Page::Outputs => panels::outputs::show(ui, &mut profile.outputs),
            Page::Hotkeys => self.hotkeys.show(ui, &mut profile.hotkeys),
            Page::Games => self.games.show(ui, &profile.outputs),
            Page::Settings => {
                panels::settings::show(ui, &mut self.prefs.light, self.profiles_dir.as_deref())
            }
        }
    }

    /// The "save as" and confirmation dialogs; modal, so nothing else moves.
    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(mut name) = self.save_as.take() {
            let mut keep = true;
            let mut save = false;
            let response = egui::Modal::new("save-as".into()).show(ctx, |ui| {
                ui.set_width(300.0);
                ui.heading("Save profile as");
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut name)
                        .hint_text("e.g. war-thunder")
                        .desired_width(f32::INFINITY),
                );
                save = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if !save && ui.memory(|m| m.focused().is_none()) {
                    edit.request_focus();
                }
                ui.horizontal(|ui| {
                    save |= theme::button(ui, "Save", 90.0, Some(theme::ACCENT)).clicked();
                    keep = !theme::button(ui, "Cancel", 90.0, None).clicked();
                });
            });
            if keep && !response.should_close() {
                self.save_as = Some(name.clone());
                if save {
                    self.save(&name);
                }
            }
        }

        if let Some(action) = self.pending.clone() {
            let (question, yes) = match action {
                Pending::Delete => ("Delete this profile?", "Delete"),
                Pending::Quit => ("Quit without saving your changes?", "Quit"),
                _ => ("Discard your unsaved changes?", "Discard"),
            };
            let response = egui::Modal::new("confirm".into()).show(ctx, |ui| {
                ui.set_width(320.0);
                ui.heading(question);
                ui.horizontal(|ui| {
                    if theme::button(ui, yes, 90.0, Some(theme::BAD)).clicked() {
                        self.pending = None;
                        self.perform(action.clone(), ui.ctx());
                    }
                    if theme::button(ui, "Cancel", 90.0, None).clicked() {
                        self.pending = None;
                    }
                });
            });
            if response.should_close() {
                self.pending = None;
            }
        }
    }

    fn remember_window(&mut self, ctx: &egui::Context) {
        // Read first: the context must not be re-entered inside `input`.
        let zoom = ctx.zoom_factor();
        ctx.input(|i| {
            let v = i.viewport();
            if v.maximized == Some(true) || v.fullscreen == Some(true) {
                return;
            }
            if let Some(r) = v.inner_rect {
                self.prefs.size = [r.width() * zoom, r.height() * zoom];
            }
            if let Some(r) = v.outer_rect {
                self.prefs.position = Some([r.left() * zoom, r.top() * zoom]);
            }
        });
    }
}

/// What the status pill says.
#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Stopped,
    Starting,
    Searching,
    Tracking,
    Error,
}

impl State {
    fn of(running: bool, starting: bool, failed: bool, tracking: bool) -> Self {
        match (starting, running) {
            (true, _) => State::Starting,
            _ if failed => State::Error,
            (false, false) => State::Stopped,
            (false, true) if tracking => State::Tracking,
            (false, true) => State::Searching,
        }
    }

    fn text(self) -> &'static str {
        match self {
            State::Stopped => "Stopped",
            State::Starting => "Starting",
            State::Searching => "Searching",
            State::Tracking => "Tracking",
            State::Error => "Error",
        }
    }

    fn color(self) -> egui::Color32 {
        match self {
            State::Stopped | State::Starting => theme::IDLE,
            State::Searching => theme::WARN,
            State::Tracking => theme::GOOD,
            State::Error => theme::BAD,
        }
    }
}

/// The bottom bar, with every field at a fixed width.
fn status_line(status: Option<Status>, stats: Option<rt_tracker_pt::Stats>) -> String {
    let dash = f64::NAN;
    let (rate, latency, confidence) = status.map_or((dash, dash, dash), |s| {
        (
            s.rate_hz,
            s.latency.as_secs_f64() * 1e3,
            f64::from(s.confidence) * 100.0,
        )
    });
    let points = stats.map_or(dash, |s| s.points_seen as f64);
    let exposure = stats.and_then(|s| s.exposure).map_or(dash, f64::from);
    let ae = stats.map_or("–", |s| s.ae.label());
    format!(
        "Rate {} Hz | Latency {} ms | Confidence {} % | LEDs {} | Auto exposure {ae:<11} | Exposure {}",
        fixed(rate, 5, 0),
        fixed(latency, 6, 1),
        fixed(confidence, 3, 0),
        fixed(points, 2, 0),
        fixed(exposure, 5, 0),
    )
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.handle_backend_events();
        if ctx.input(|i| i.viewport().close_requested()) && self.doc.dirty() && !self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.pending = Some(Pending::Quit);
        }
        ctx.set_theme(if self.prefs.light {
            egui::Theme::Light
        } else {
            egui::Theme::Dark
        });
        self.remember_window(ctx);
        self.preview.poll(self.backend.as_ref());

        let status = self.backend.status();
        let running = self.backend.is_running();
        let starting = self.backend.is_starting();
        let diagnostics = self.backend.diagnostics();
        let failure = diagnostics
            .iter()
            .find(|d| d.starts_with("input:"))
            // While tracking runs, other errors are only notices.
            .or(self.error.as_ref().filter(|_| !running))
            .map(|e| friendly_error(e));
        let state = State::of(
            running,
            starting,
            failure.is_some(),
            running && status.tracking,
        );
        let advice = advice::assess(&advice::Context {
            running,
            starting,
            error: failure.as_deref(),
            status,
            stats: self.preview.stats(),
        });

        egui::TopBottomPanel::top("header")
            .exact_height(54.0)
            .frame(theme::bar_frame(ctx, Margin::symmetric(14, 10)))
            .show(ctx, |ui| self.header(ui, state, status));
        egui::TopBottomPanel::bottom("status")
            .exact_height(28.0)
            .frame(theme::bar_frame(ctx, Margin::symmetric(14, 6)))
            .show(ctx, |ui| self.status_bar(ui, status));
        egui::SidePanel::left("sidebar")
            .exact_width(SIDEBAR_WIDTH)
            .resizable(false)
            .frame(theme::bar_frame(ctx, Margin::symmetric(10, 14)))
            .show(ctx, |ui| self.sidebar(ui));
        let central = egui::Frame::new()
            .fill(ctx.style().visuals.panel_fill)
            .inner_margin(Margin::symmetric(16, 10));
        egui::CentralPanel::default()
            .frame(central)
            .show(ctx, |ui| {
                self.title(ui, &diagnostics);
                ui.add_space(2.0);
                egui::ScrollArea::vertical()
                    .id_salt(self.page.id())
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        if !matches!(self.page, Page::Tracking | Page::Camera) {
                            ui.set_max_width(PAGE_WIDTH.min(ui.available_width()));
                        }
                        self.page(ui, status, advice);
                    });
            });
        self.dialogs(ctx);

        // Finish a capture even while another page is open.
        self.hotkeys.poll(&mut self.doc.profile.hotkeys);
        self.apply_live(ctx);
        self.prefs.page = self.page.id();
        // Size changes are written on exit; choices right away.
        if (self.prefs.page != self.saved_prefs.page || self.prefs.light != self.saved_prefs.light)
            && !ctx.input(|i| i.pointer.any_down())
        {
            self.prefs.save();
            self.saved_prefs = self.prefs.clone();
        }
        if running || starting || self.hotkeys.capturing() || ctx.input(|i| i.focused) {
            ctx.request_repaint_after(FRAME);
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        if self.prefs != self.saved_prefs {
            self.prefs.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_priority() {
        assert_eq!(State::of(false, false, false, false), State::Stopped);
        assert_eq!(State::of(false, true, true, false), State::Starting);
        assert_eq!(State::of(false, false, true, false), State::Error);
        assert_eq!(State::of(true, false, false, false), State::Searching);
        assert_eq!(State::of(true, false, false, true), State::Tracking);
    }

    #[test]
    fn status_line_has_a_constant_width() {
        let width = |l: String| l.chars().count();
        let idle = width(status_line(None, None));
        let busy = Status {
            rate_hz: 187.0,
            latency: Duration::from_micros(12_345),
            confidence: 1.0,
            ..Default::default()
        };
        let stats = rt_tracker_pt::Stats {
            points_seen: 12,
            exposure: Some(10_000),
            ae: rt_tracker_pt::AeState::AtLimit,
            ..Default::default()
        };
        assert_eq!(width(status_line(Some(busy), Some(stats))), idle);
    }

    #[test]
    fn page_ids_roundtrip_and_icons_exist() {
        let ctx = egui::Context::default();
        let _ = ctx.run(Default::default(), |_| {});
        let symbols = "▶⏹⏸☰⟳↺🗑⬆⬇➕📋🔍📶⚠✖✔ℹ…–×·📷🎯";
        for page in Page::ALL {
            assert_eq!(Page::from_id(&page.id()), page);
        }
        let font = egui::FontId::proportional(14.0);
        let icons: String = Page::ALL.iter().map(|p| p.info().0).collect();
        let missing: String = symbols
            .chars()
            .chain(icons.chars())
            .filter(|&c| !ctx.fonts(|f| f.has_glyph(&font, c)))
            .collect();
        assert_eq!(missing, "");
        assert_eq!(Page::from_id("nonsense"), Page::Tracking);
    }
}
