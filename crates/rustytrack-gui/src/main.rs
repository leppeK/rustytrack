mod app;
mod artifacts;
mod backend;
mod curve_edit;
mod document;
mod hotkeys;
mod panels;
mod projection;

fn main() -> eframe::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("rustytrack")
            .with_app_id("rustytrack")
            .with_inner_size([880.0, 660.0])
            .with_min_inner_size([560.0, 420.0]),
        ..Default::default()
    };
    eframe::run_native(
        "rustytrack",
        options,
        Box::new(|_| Ok(Box::new(app::App::new()))),
    )
}
