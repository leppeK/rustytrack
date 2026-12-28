use std::path::{Path, PathBuf};

use eframe::egui;
use rt_install::{Game, Source, launch, native};
use rt_pipeline::profile::OutputConfig;

use crate::artifacts;
use crate::format::truncate;
use crate::theme;

#[derive(Default)]
pub struct GamesState {
    /// Discovered on first use.
    games: Option<Result<Vec<Game>, String>>,
    search: String,
    /// Outcome of the last install or uninstall, per game index.
    message: Option<(usize, Result<String, String>)>,
}

#[derive(Clone, Copy)]
enum Op {
    Install,
    Uninstall,
}

impl GamesState {
    pub fn show(&mut self, ui: &mut egui::Ui, outputs: &[OutputConfig]) {
        let mut refresh = false;
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("🔍 Search games")
                    .desired_width(260.0),
            );
            refresh = ui.button("⟳ Refresh").clicked();
        });
        if refresh {
            self.games = None;
            self.message = None;
        }
        let shm_output = outputs.iter().find_map(|o| match o {
            OutputConfig::Shm { path } => Some(path.clone()),
            _ => None,
        });
        theme::hint(
            ui,
            if shm_output.is_none() {
                "⚠ This profile has no shared memory output (see Outputs); games would get nothing."
            } else {
                "Install the bridge into a game once, then start tracking before you play."
            },
        );
        let games = self
            .games
            .get_or_insert_with(|| rt_install::discover_default().map_err(|e| e.to_string()));
        let games = match games {
            Ok(g) => g,
            Err(e) => {
                theme::card(ui, "Could not look for games", |ui| {
                    theme::hint(ui, e);
                });
                return;
            }
        };
        if games.is_empty() {
            theme::card(ui, "No games found", |ui| {
                theme::hint(
                    ui,
                    "Looked for Steam, Lutris, Heroic and native War Thunder.",
                );
            });
        }
        let search = self.search.to_lowercase();
        for (i, game) in games.iter().enumerate() {
            if !game.name.to_lowercase().contains(&search) {
                continue;
            }
            ui.push_id(i, |ui| {
                let source = match game.source {
                    Source::Steam { appid } => format!("Steam {appid}"),
                    Source::Lutris => "Lutris".into(),
                    Source::Heroic => "Heroic".into(),
                    Source::Native => "Native".into(),
                };
                let title = truncate(&game.name, 60);
                let badge = format!("{source} · {:?}", game.kind);
                theme::card_with(
                    ui,
                    &title,
                    |ui| {
                        ui.weak(badge);
                    },
                    |ui| {
                        if let Some(p) = game.prefix.as_ref().or(game.install_dir.as_ref()) {
                            theme::hint(ui, &p.display().to_string());
                        }
                        if game.prefix.is_none() && game.source != Source::Native {
                            theme::hint(ui, "No Wine prefix yet (run the game once with Proton).");
                            return;
                        }
                        ui.horizontal(|ui| {
                            let op = if ui.button("⬇ Install bridge").clicked() {
                                Some(Op::Install)
                            } else if ui.button("Uninstall").clicked() {
                                Some(Op::Uninstall)
                            } else {
                                None
                            };
                            if let Some(op) = op {
                                self.message =
                                    Some((i, run(game, op, shm_output.clone().flatten())));
                            }
                            // Shares the button row, so results never move anything.
                            if let Some((j, result)) = &self.message
                                && *j == i
                            {
                                let (text, color) = match result {
                                    Ok(m) => (m, theme::GOOD),
                                    Err(e) => (e, theme::BAD),
                                };
                                ui.add(
                                    egui::Label::new(egui::RichText::new(text).color(color))
                                        .truncate(),
                                );
                            }
                        });
                        if let Some(option) = launch_option(game) {
                            let help = if matches!(game.source, Source::Lutris | Source::Heroic) {
                                "Steam-style launch command; adapt it for this launcher"
                            } else {
                                "Paste into the game's Steam launch options"
                            };
                            ui.horizontal(|ui| {
                                if ui
                                    .button("📋 Copy launch options")
                                    .on_hover_text(help)
                                    .clicked()
                                {
                                    ui.ctx().copy_text(option.clone());
                                }
                                ui.add(
                                    egui::Label::new(egui::RichText::new(&option).monospace())
                                        .truncate(),
                                );
                            });
                        }
                    },
                );
            });
        }
    }
}

fn home() -> Result<PathBuf, String> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "HOME is not set".into())
}

fn launch_option(game: &Game) -> Option<String> {
    match &game.prefix {
        Some(prefix) => Some(launch::proton_bridge(prefix)),
        None if game.source == Source::Native => Some(launch::native_linuxtrack(
            &native::library_path(Path::new(&home().ok()?)),
        )),
        None => None,
    }
}

fn run(game: &Game, op: Op, shm: Option<PathBuf>) -> Result<String, String> {
    let dirs = artifacts::search_dirs();
    let searched = || {
        let list: Vec<String> = dirs.iter().map(|d| d.display().to_string()).collect();
        list.join(", ")
    };
    let text = |e: rt_core::Error| e.to_string();
    match (&game.prefix, op) {
        (Some(prefix), Op::Install) => {
            let files = artifacts::bridge(&dirs).map_err(|missing| {
                format!(
                    "Missing bridge files: {}. Build them with \
                     crates/rt-npclient/build-windows.sh. Searched: {}",
                    missing.join(", "),
                    searched()
                )
            })?;
            let shm = match shm {
                Some(p) => p,
                None => rt_shm::default_path().map_err(text)?,
            };
            let dir = rt_install::install_into_prefix(prefix, &files, &shm).map_err(text)?;
            Ok(format!(
                "Installed into {}. Set the launch options below.",
                dir.display()
            ))
        }
        (Some(prefix), Op::Uninstall) => {
            rt_install::uninstall_from_prefix(prefix).map_err(text)?;
            Ok("Uninstalled. Remove the launch options too.".into())
        }
        (None, Op::Install) => {
            let lib = artifacts::linuxtrack(&dirs).ok_or_else(|| {
                format!(
                    "Missing liblinuxtrack.so. Build it with \
                     `cargo build --release -p rt-linuxtrack`. Searched: {}",
                    searched()
                )
            })?;
            let done = native::install_native_linuxtrack(&home()?, &lib).map_err(text)?;
            Ok(format!("Installed {}", done.library.display()))
        }
        (None, Op::Uninstall) => {
            native::uninstall_native_linuxtrack(&home()?).map_err(text)?;
            Ok("Uninstalled.".into())
        }
    }
}
