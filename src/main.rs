#![cfg_attr(windows, windows_subsystem = "windows")]

use ramal::config::Config;
use ramal::ui::App;
use std::path::PathBuf;

fn main() -> eframe::Result {
    ramal::media::serve();
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    if let Some(code) = ramal::cli::main(&args) {
        std::process::exit(code);
    }
    // `ramal .` abre la carpeta indicada.
    let open = std::env::args_os()
        .nth(1)
        .filter(|a| !a.to_string_lossy().starts_with('-'))
        .and_then(|a| PathBuf::from(a).canonicalize().ok());
    let size = Config::load().window.unwrap_or([1180.0, 760.0]);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Ramal")
            .with_app_id("io.github.rancherito.ramal")
            .with_inner_size(size)
            .with_min_inner_size([760.0, 460.0])
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false),
        ..Default::default()
    };
    let start = move |cc: &eframe::CreationContext<'_>| {
        let mut app = App::new(&cc.egui_ctx, open);
        app.resident = true;
        app.start_splash();
        Ok(Box::new(app) as Box<dyn eframe::App>)
    };
    eframe::run_native("Ramal", options, Box::new(start))
}
