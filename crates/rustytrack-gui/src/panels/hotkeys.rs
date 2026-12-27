use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui;
use rt_hotkeys::{Action, Binding, Trigger};

use crate::hotkeys::{ACTIONS, Target, action_name, apply_capture, describe};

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
        if !*self
            .devices
            .get_or_insert_with(|| !rt_hotkeys::list_devices().is_empty())
        {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "No input devices are readable. On Linux, add your user to the 'input' group \
                 or install a udev uaccess rule.",
            );
            if ui.button("Check again").clicked() {
                self.devices = None;
            }
        }
        if bindings.is_empty() {
            ui.label("No hotkeys.");
        }
        let mut remove = None;
        let mut rebind = None;
        ui.add_enabled_ui(!self.capturing(), |ui| {
            egui::Grid::new("hotkeys").num_columns(4).show(ui, |ui| {
                for (i, b) in bindings.iter_mut().enumerate() {
                    action_combo(ui, i, &mut b.action);
                    ui.monospace(describe(&b.trigger));
                    if ui.button("Rebind").clicked() {
                        rebind = Some(Target::Replace(i, b.clone()));
                    }
                    if ui.button("Remove").clicked() {
                        remove = Some(i);
                    }
                    ui.end_row();
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                action_combo(ui, "new", &mut self.new_action);
                if ui.button("Add: press to bind").clicked() {
                    rebind = Some(Target::Add(self.new_action));
                }
            });
        });
        if let Some(i) = remove {
            bindings.remove(i);
        }
        if let Some(target) = rebind {
            self.start(target);
        }
        if self.capturing() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Press a key or joystick button…");
                if ui.button("Cancel").clicked() {
                    self.capture = None;
                }
            });
        }
        if let Some(m) = self.message {
            ui.weak(m);
        }
        ui.weak("Hotkeys are active while tracking, also when a game has focus.");
    }
}

fn action_combo(ui: &mut egui::Ui, id: impl std::hash::Hash, action: &mut Action) {
    egui::ComboBox::from_id_salt(("action", egui::Id::new(id)))
        .selected_text(action_name(*action))
        .show_ui(ui, |ui| {
            for a in ACTIONS {
                ui.selectable_value(action, a, action_name(a));
            }
        });
}
