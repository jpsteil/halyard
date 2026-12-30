// Windows would otherwise open a console window beside the app.
#![cfg_attr(windows, windows_subsystem = "windows")]
use eframe::egui;

fn main() -> eframe::Result {
    if std::env::args().any(|a| a == "--headless") {
        halyard::system::no_crash_dumps();
        halyard::system::protect_settings();
        std::process::exit(halyard::headless::run(std::env::args().skip(1)));
    }
    halyard::system::report_crashes();
    halyard::system::no_crash_dumps();
    halyard::system::protect_settings();
    let demo = std::env::args().any(|a| a == "--demo");
    // Rendered from assets/icon.svg at 256 pixels.
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default();
    // The Mac app has its own icon, drawn to Apple's proportions. An empty one here leaves it alone.
    let icon = if cfg!(target_os = "macos") { Default::default() } else { icon };
    let o = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("Halyard").with_app_id("halyard").with_icon(icon).with_inner_size([1240.0, 780.0]).with_min_inner_size([820.0, 520.0]),
        // The window reopens where it was, at the size it was.
        persist_window: true,
        persistence_path: halyard::config::file().map(|p| p.with_file_name("window.ron")),
        // The usual Mac menu's Quit ends the app at once, without asking about uncommitted SQL changes.
        // Without that menu, Cmd+Q closes the window like its close button, and Halyard can ask.
        #[cfg(target_os = "macos")]
        event_loop_builder: Some(Box::new(|b| { use winit::platform::macos::EventLoopBuilderExtMacOS; b.with_default_menu(false); })),
        // GNOME draws title bars for X11 windows, but leaves Wayland ones to draw something of their own.
        #[cfg(target_os = "linux")]
        event_loop_builder: halyard::system::title_bar_needs_x11().then(|| -> eframe::EventLoopBuilderHook { Box::new(|b| { use winit::platform::x11::EventLoopBuilderExtX11; b.with_x11(); }) }),
        ..Default::default()
    };
    let r = eframe::run_native("halyard", o, Box::new(move |cc| Ok(Box::new(halyard::ui::App::new(&cc.egui_ctx, demo)))));
    if let Err(e) = &r { halyard::system::alert(&format!("Halyard couldn't start its window.\n\n{e}")); }
    r
}
