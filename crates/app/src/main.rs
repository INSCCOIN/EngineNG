#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod app;
mod bench;
mod canvas;
mod plot;
mod state;
mod theme;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("EngineNG")
            .with_inner_size([1360.0, 820.0])
            .with_min_inner_size([1040.0, 620.0]),
        ..Default::default()
    };
    eframe::run_native("EngineNG", options, Box::new(|cc| Ok(Box::new(app::App::new(&cc.egui_ctx)))))
}
