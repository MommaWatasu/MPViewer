mod app;
mod decoder;
mod parser;
mod ui;

use app::App;

fn main() -> eframe::Result<()> {
    env_logger::init();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("MPViewer")
            .with_inner_size([900.0, 700.0]),
        ..Default::default()
    };

    eframe::run_native(
        "MPViewer",
        options,
        Box::new(|_cc| Ok(Box::new(App::new()))),
    )
}
