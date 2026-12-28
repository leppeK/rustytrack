use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui::{self, vec2};
use rt_hotkeys::{Action, Binding, Trigger};

use crate::format::truncate;
use crate::hotkeys::{ACTIONS, Target, action_name, apply_capture, describe};
use crate::theme;

const CAPTURE_TIMEOUT: Duration = Duration::from_secs(8);

struct Capture {
    target: Target,
    result: Receiver<Option<Trigger>>,
}

pub struct HotkeysState {
    new_action: Action,
    capture: Option<Capture>,
    /// Whether any input device is readable; checked on first use.
    devices: Option<bool>,
    message: Option<&'static str>,
}

impl Default for HotkeysState {
    fn default() -> Self {
        Self {
            new_action: Action::Center,
            capture: None,
            devices: None,
            message: None,
        }
    }
}

impl HotkeysState {
    pub fn capturing(&self) -> bool {
        self.capture.is_some()
    }

    /// Collects the result of a running capture.
    pub fn poll(&mut self, bindings: &mut Vec<Binding>) {
        let Some(capture) = &self.capture else {
            return;
        };
        match capture.result.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(Some(trigger)) => apply_capture(bindings, &capture.target, trigger),
            Ok(None) | Err(TryRecvError::Disconnected) => {
                self.message = Some("Nothing was pressed.");
            }
        }
        self.capture = None;
    }

    fn start(&mut self, target: Target) {
        let (tx, result) = mpsc::channel();
        // Cancelling drops the receiver; the thread ends at its timeout.
        std::thread::spawn(move || {
            let _ = tx.send(rt_hotkeys::capture_next(CAPTURE_TIMEOUT));
        });
        self.capture = Some(Capture { target, result });
        self.message = None;
    }

    pub fn show(&mut self, ui: &mut egui::Ui, bindings: &mut Vec<Binding>) {
        let readable = *self
            .devices
            .get_or_insert_with(|| !rt_hotkeys::list_devices().is_empty());
        let mut remove = None;
        let mut rebind = None;
        let mut reset = false;
        let mut cancel = false;
        let mut recheck = false;
        theme::card_with(
            ui,
            "Bindings",
            |ui| {
                reset = ui
                    .small_button("↺ Reset")
                    .on_hover_text("Remove all bindings (the default)")
                    .clicked();
            },
            |ui| {
                if !readable {
                    ui.horizontal(|ui| {
                        recheck = ui.button("Check again").clicked();
                        theme::hint(
                            ui,
                            "⚠ No input devices are readable. On Linux, add your user to the \
                             'input' group or install a udev uaccess rule.",
                        );
                    });
                }
                if bindings.is_empty() {
                    theme::hint(ui, "No hotkeys yet. Add one below, e.g. Center on Home.");
                }
                ui.add_enabled_ui(!self.capturing(), |ui| {
                    egui::Grid::new("hotkeys")
                        .num_columns(3)
                        .min_col_width(theme::LABEL_WIDTH)
                        .spacing(vec2(16.0, 8.0))
                        .show(ui, |ui| {
                            for (i, b) in bindings.iter_mut().enumerate() {
                                action_combo(ui, i, &mut b.action);
                                let text = describe(&b.trigger);
                                ui.monospace(truncate(&text, 34)).on_hover_text(&text);
                                ui.horizontal(|ui| {
                                    if ui.button("Rebind").clicked() {
                                        rebind = Some(Target::Replace(i, b.clone()));
                                    }
                                    if ui.button("🗑").on_hover_text("Remove").clicked() {
                                        remove = Some(i);
                                    }
                                });
                                ui.end_row();
                            }
                        });
                    ui.separator();
                    ui.horizontal(|ui| {
                        action_combo(ui, "new", &mut self.new_action);
                        if ui.button("➕ Press to bind").clicked() {
                            rebind = Some(Target::Add(self.new_action));
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.set_min_height(28.0);
                    if self.capturing() {
                        ui.spinner();
                        ui.label("Press a key or joystick button…");
                        cancel = ui.button("Cancel").clicked();
                    } else {
                        theme::hint(
                            ui,
                            self.message.unwrap_or(
                                "Hotkeys work while tracking, also when a game has focus.",
                            ),
                        );
                    }
                });
            },
        );
        if recheck {
            self.devices = None;
        }
        if cancel {
            self.capture = None;
        }
        if let Some(i) = remove {
            bindings.remove(i);
        }
        if reset {
            bindings.clear();
        }
        if let Some(target) = rebind {
            self.start(target);
        }
    }
}

fn action_combo(ui: &mut egui::Ui, id: impl std::hash::Hash, action: &mut Action) {
    egui::ComboBox::from_id_salt(("action", egui::Id::new(id)))
        .width(160.0)
        .selected_text(action_name(*action))
        .show_ui(ui, |ui| {
            for a in ACTIONS {
                ui.selectable_value(action, a, action_name(a));
            }
        });
}
