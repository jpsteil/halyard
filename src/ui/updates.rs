//! The button and dialog for a newer version, and its page in Preferences.
use super::theme::{self, palette, primary};
use crate::{config::Config, system, update::{self, Release, VERSION}};
use eframe::egui::*;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

pub type Wait<T> = Option<Receiver<Result<T, String>>>;
#[derive(Default)]
pub struct Updates { pub found: Option<Release>, asked: Option<Instant>, asking: Wait<Option<Release>>, /// The user pressed Check now, so say how it went.
    by_hand: bool, said: Option<String>, saving: Wait<PathBuf>, saved: Option<PathBuf>, opening: Wait<()>, trouble: Option<String>, pub show: bool }

/// Do something slow without holding up the window.
pub fn away<T: Send + 'static>(ctx: &Context, f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Wait<T> {
    let ((tx, rx), ctx) = (channel(), ctx.clone());
    std::thread::spawn(move || { let _ = tx.send(f()); ctx.request_repaint(); });
    Some(rx)
}
pub fn done<T>(w: &mut Wait<T>) -> Option<Result<T, String>> { let r = w.as_ref()?.try_recv().ok()?; *w = None; Some(r) }

impl Updates {
    /// Look for a newer version at the start and then daily, if `on`, and take in what came back.
    pub fn poll(&mut self, ctx: &Context, on: bool) {
        if on && self.asked.is_none_or(|t| t.elapsed() > Duration::from_secs(24 * 3600)) { self.check(ctx, false); }
        match done(&mut self.asking) {
            Some(Ok(r)) => {
                self.said = Some(if r.is_some() { String::new() } else { format!("{VERSION} is the newest version.") }).filter(|_| self.by_hand);
                if r != self.found { self.saved = None; self.trouble = None; self.found = r; }
            }
            // Being offline is no reason to interrupt anyone who didn't ask.
            Some(Err(e)) => if self.by_hand { self.said = Some(e); },
            None => {}
        }
        match done(&mut self.saving) { Some(Ok(p)) => { self.saved = Some(p); self.show = true; } Some(Err(e)) => { self.trouble = Some(e); self.show = true; } None => {} }
        if let Some(Err(e)) = done(&mut self.opening) { self.trouble = Some(format!("That couldn't be opened: {e}")); }
    }
    fn check(&mut self, ctx: &Context, by_hand: bool) {
        self.by_hand = by_hand;
        self.said = None;
        self.asked = Some(Instant::now());
        self.asking = away(ctx, update::check);
    }
    /// The button beside Manual, while there is something newer.
    pub fn button(&mut self, ui: &mut Ui) {
        let Some(r) = &self.found else { return };
        if primary(ui, &format!("{} is available", r.version)).on_hover_text("Download the new version of Halyard").clicked() { self.show = true; }
    }
    pub fn dialog(&mut self, ctx: &Context) {
        let Some(r) = self.found.clone().filter(|_| self.show) else { return };
        let mut close = false;
        let m = Modal::new(Id::unique("update")).frame(theme::dialog(ctx)).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.heading(format!("Halyard {} is available", r.version));
            theme::dim(ui, format!("You have {VERSION}. Your systems and settings stay as they are."));
            if let Some(p) = &self.saved {
                ui.add_space(6.0);
                ui.add(Label::new(format!("It's saved as {}", p.display())).wrap());
                if p.extension().is_some_and(|e| e == "zip") { ui.add(Label::new(swap()).wrap()); }
                else if cfg!(windows) { ui.label("Close Halyard, then open that file to install it."); }
                else if cfg!(target_os = "macos") { ui.label("Close Halyard, open that file, then drag Halyard to Applications, replacing the old one."); }
                else {
                    let c = command(p);
                    ui.label("Close Halyard, then install it from a terminal:");
                    ui.add(Label::new(RichText::new(&c).monospace()).wrap());
                    if ui.button("Copy command").clicked() { ctx.copy_text(c); }
                }
            } else if r.file.is_none() { ui.label("There's no installer for this kind of computer. The web page has the source to build it from."); }
            if let Some(t) = &self.trouble { ui.add(Label::new(RichText::new(t).color(palette(ctx).bad)).wrap()); }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if self.saving.is_some() { ui.spinner(); ui.label("Downloading"); }
                else if let Some(p) = &self.saved { if primary(ui, "Open folder").clicked() { let d = p.parent().unwrap_or(p).to_path_buf(); self.trouble = None; self.opening = away(ctx, move || system::open(&d).map_err(|e| e.to_string())); } }
                else if r.file.is_some() && primary(ui, "Download").clicked() { let r = r.clone(); self.trouble = None; self.saving = away(ctx, move || update::download(&r, &system::downloads_folder())); }
                if ui.button("What's new").on_hover_text("Open its web page").clicked() { let u = r.page(); self.trouble = None; self.opening = away(ctx, move || system::open(Path::new(&u)).map_err(|e| e.to_string())); }
                close = ui.button("Close").clicked();
            });
        });
        if close || m.should_close() { self.show = false; self.trouble = None; }
    }
    #[cfg(test)]
    pub fn idle(&self) -> bool { self.asked.is_none() && self.asking.is_none() }
    /// As if a download had just finished.
    #[cfg(test)]
    pub fn arrived(&mut self, p: &str) { self.saved = Some(p.into()); self.show = true; }
    /// The page in Preferences. True if the settings changed.
    pub fn page(&mut self, ui: &mut Ui, cfg: &mut Config) -> bool {
        ui.label(format!("You have Halyard {VERSION}."));
        ui.add_space(6.0);
        let mut on = !cfg.skip_updates;
        let changed = ui.checkbox(&mut on, "Look for new versions").changed();
        if changed { cfg.skip_updates = !on; if !on { self.found = None; self.asking = None; self.said = None; } }
        theme::dim(ui, "When Halyard starts, and once a day, it asks GitHub which versions there are. Nothing about you or your systems is sent. You choose whether to download one, and install it yourself.");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.add_enabled(self.asking.is_none(), Button::new("Check now")).clicked() { self.check(ui.ctx(), true); }
            if self.asking.is_some() { ui.spinner(); }
            self.button(ui);
        });
        if let Some(s) = self.said.as_ref().filter(|s| !s.is_empty()) { ui.add(Label::new(s).wrap()); }
        changed
    }
}
/// How to put a downloaded zip in place.
pub fn swap() -> String {
    let here = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.display().to_string())).unwrap_or_else(|| "the folder you run it from".into());
    format!("Close Halyard, open that file, then copy halyard.exe from it to {here}, replacing the old one.")
}
/// How to install a downloaded package, quoted for the shell if its folder needs it.
fn command(p: &Path) -> String {
    let s = p.to_string_lossy();
    let plain = s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c));
    format!("sudo apt install {}", if plain { s.into_owned() } else { format!("'{}'", s.replace('\'', r"'\''")) })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn install_commands_are_quoted() {
        assert_eq!(command(Path::new("/home/a/Downloads/halyard_0.1.6_amd64.deb")), "sudo apt install /home/a/Downloads/halyard_0.1.6_amd64.deb");
        assert_eq!(command(Path::new("/home/a/It's here/h.deb")), r"sudo apt install '/home/a/It'\''s here/h.deb'");
    }
}
