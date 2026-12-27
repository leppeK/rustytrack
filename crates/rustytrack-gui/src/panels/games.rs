use std::path::{Path, PathBuf};

use eframe::egui;
use rt_install::{Game, Source, launch, native};
use rt_pipeline::profile::OutputConfig;

use crate::artifacts;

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
            refresh = ui.button("Refresh").clicked();
            ui.label("Search:");
            ui.text_edit_singleline(&mut self.search);
        });
        if refresh {
            self.games = None;
            self.message = None;
        }
        let shm_output = outputs.iter().find_map(|o| match o {
            OutputConfig::Shm { path } => Some(path.clone()),
            _ => None,
        });
        if shm_output.is_none() {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "This profile has no shared memory output; bridges will receive nothing.",
            );
        }
        let games = self
            .games
            .get_or_insert_with(|| rt_install::discover_default().map_err(|e| e.to_string()));
        let games = match games {
            Ok(g) => g,
            Err(e) => {
                ui.colored_label(ui.visuals().error_fg_color, e.as_str());
                return;
            }
        };
        if games.is_empty() {
            ui.label("No games found (Steam, Lutris, Heroic, native War Thunder).");
        }
        let search = self.search.to_lowercase();
        for (i, game) in games.iter().enumerate() {
            if !game.name.to_lowercase().contains(&search) {
                continue;
            }
            ui.push_id(i, |ui| {
                ui.group(|ui| {
                    ui.set_width(ui.available_width());
                    ui.strong(&game.name);
                    let source = match game.source {
                        Source::Steam { appid } => format!("Steam {appid}"),
                        Source::Lutris => "Lutris".into(),
                        Source::Heroic => "Heroic".into(),
                        Source::Native => "Native".into(),
                    };
                    ui.label(format!("{source} · {:?}", game.kind));
                    if let Some(p) = game.prefix.as_ref().or(game.install_dir.as_ref()) {
                        ui.weak(p.display().to_string());
                    }
                    let option = launch_option(game);
                    if game.prefix.is_none() && game.source != Source::Native {
                        ui.weak("No Wine prefix (run a Proton game once to create it).");
                        return;
                    }
                    ui.horizontal(|ui| {
                        let op = if ui.button("Install bridge").clicked() {
                            Some(Op::Install)
                        } else if ui.button("Uninstall").clicked() {
                            Some(Op::Uninstall)
                        } else {
                            None
                        };
                        if let Some(op) = op {
                            self.message = Some((i, run(game, op, shm_output.clone().flatten())));
                        }
                    });
                    if let Some(option) = option {
                        if matches!(game.source, Source::Lutris | Source::Heroic) {
                            ui.weak("Steam-style launch command; adapt it for this launcher:");
                        } else {
                            ui.label("Steam launch options:");
                        }
                        ui.horizontal(|ui| {
                            if ui.button("Copy").clicked() {
                                ui.ctx().copy_text(option.clone());
                            }
                            ui.add(
                                egui::Label::new(egui::RichText::new(&option).monospace())
                                    .truncate(),
                            );
                        });
                    }
                    if let Some((j, result)) = &self.message
                        && *j == i
                    {
                        match result {
                            Ok(m) => ui.label(m),
                            Err(e) => ui.colored_label(ui.visuals().error_fg_color, e),
                        };
                    }
                });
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
