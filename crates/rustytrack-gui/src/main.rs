mod advice;
mod app;
mod artifacts;
mod backend;
mod curve_edit;
mod document;
mod format;
mod hotkeys;
mod panels;
mod prefs;
mod projection;
mod theme;

fn main() -> eframe::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let prefs = prefs::Prefs::load();
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("rustytrack")
        .with_app_id("rustytrack")
        .with_inner_size(prefs.size)
        .with_min_inner_size(prefs::MIN_SIZE);
    if let Some(position) = prefs.position {
        viewport = viewport.with_position(position);
    }
    let options = eframe::NativeOptions {
        viewport,
        // With vsync, swap_buffers blocks while the window is occluded (Wayland
        // frame callbacks stop), freezing the UI thread; repaints are paced by
        // request_repaint_after instead.
        vsync: std::env::var_os("WAYLAND_DISPLAY").is_none(),
        ..Default::default()
    };
    eframe::run_native(
        "rustytrack",
        options,
        Box::new(|cc| {
            theme::install(&cc.egui_ctx);
            Ok(Box::new(app::App::new(prefs)))
        }),
    )
}
