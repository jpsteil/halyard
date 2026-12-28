// Windows would otherwise open a console window beside the app.
#![cfg_attr(windows, windows_subsystem = "windows")]
use eframe::egui;

fn main() -> eframe::Result {
    halyard::system::report_crashes();
    halyard::system::no_crash_dumps();
    halyard::system::protect_settings();
    let demo = std::env::args().any(|a| a == "--demo");
    // Rendered from assets/icon.svg at 256 pixels.
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default();
    let o = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("Halyard").with_app_id("halyard").with_icon(icon).with_inner_size([1240.0, 780.0]).with_min_inner_size([820.0, 520.0]),
        // The window reopens where it was, at the size it was.
        persist_window: true,
        persistence_path: halyard::config::file().map(|p| p.with_file_name("window.ron")),
        ..Default::default()
    };
    let r = eframe::run_native("halyard", o, Box::new(move |cc| Ok(Box::new(halyard::ui::App::new(cc, demo)))));
    if let Err(e) = &r { halyard::system::alert(&format!("Halyard couldn't start its window.\n\n{e}")); }
    r
}
