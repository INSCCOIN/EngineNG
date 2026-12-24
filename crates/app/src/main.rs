#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod app;
mod plot;
mod state;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("EngineNG")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([940.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native("EngineNG", options, Box::new(|cc| Ok(Box::new(app::App::new(&cc.egui_ctx)))))
}
