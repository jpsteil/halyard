//! Preferences: appearance, terminal keys, macros and session sets.
use super::keys;
use super::theme::{self, medium, palette, primary, DISPLAY, SCREENS, THEMES};
use crate::config::Config;
use crate::term::screen::Color;
use eframe::egui::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page { Look, Keys, Macros, Sets }
pub struct Prefs { page: Page, find: String, /// The command waiting for a key press.
    waiting: Option<String>, held: Option<Key>, said: Option<String>, name: String, /// A macro or set about to go: its page and place.
    remove: Option<(Page, usize)>, rename: Option<(usize, String)> }
/// What the app should do after a frame of the dialog.
#[derive(Default)]
pub struct Outcome { pub close: bool, pub save: bool, pub theme: Option<&'static str>, /// Save the open tabs under this name.
    pub keep: Option<String>, pub open: Option<usize> }

impl Prefs {
    pub fn new(page: Page) -> Prefs { Prefs { page, find: String::new(), waiting: None, held: None, said: None, name: String::new(), remove: None, rename: None } }

    pub fn show(&mut self, ctx: &Context, cfg: &mut Config, tabs: usize) -> Outcome {
        let mut out = Outcome::default();
        if self.waiting.is_some() { self.capture(ctx, cfg, &mut out); }
        let m = Modal::new(Id::unique("preferences")).frame(theme::dialog(ctx)).show(ctx, |ui| {
            ui.set_width(660.0);
            ui.horizontal(|ui| {
                ui.heading("Preferences");
                ui.add_space(14.0);
                for (p, l) in [(Page::Look, "Appearance"), (Page::Keys, "Terminal keys"), (Page::Macros, "Macros"), (Page::Sets, "Session sets")] {
                    if ui.selectable_label(self.page == p, l).clicked() { self.page = p; self.remove = None; self.rename = None; self.waiting = None; self.said = None; }
                }
            });
            ui.add_space(6.0);
            ui.allocate_ui_with_layout(vec2(660.0, 480.0), Layout::top_down(Align::Min), |ui| {
                ui.set_min_size(vec2(660.0, 480.0));
                match self.page { Page::Look => look(ui, cfg, &mut out), Page::Keys => self.keys(ui, cfg, &mut out), Page::Macros => self.macros(ui, cfg, &mut out), Page::Sets => self.sets(ui, cfg, tabs, &mut out) }
            });
            ui.add_space(8.0);
            if primary(ui, "Done").clicked() { out.close = true; }
        });
        // Esc belongs to the key being chosen.
        if m.should_close() && self.waiting.is_none() { out.close = true; }
        out
    }

    fn capture(&mut self, ctx: &Context, cfg: &mut Config, out: &mut Outcome) {
        let Some(command) = self.waiting.clone() else { return };
        let mut got = None;
        ctx.input_mut(|i| {
            for e in &i.events {
                if let Event::Key { key, pressed, repeat: false, modifiers, .. } = e {
                    match (key, pressed) {
                        (Key::ControlLeft | Key::ControlRight, true) => self.held = Some(*key),
                        (Key::ControlLeft | Key::ControlRight, false) => if self.held.take() == Some(*key) { got = Some((if *key == Key::ControlLeft { "LeftCtrl" } else { "RightCtrl" }.to_string(), true)); },
                        (Key::ShiftLeft | Key::ShiftRight | Key::AltLeft | Key::AltRight, _) => {}
                        (k, true) => { self.held = None; got = Some((keys::chord(*k, *modifiers), !keys::types(*k) || modifiers.ctrl || modifiers.alt)); }
                        _ => {}
                    }
                }
            }
            // Nothing else may act on these.
            i.events.retain(|e| !matches!(e, Event::Key { .. } | Event::Text(_)));
        });
        ctx.request_repaint();
        let Some((chord, usable)) = got else { return };
        if !usable { self.said = Some(format!("{} types a character, so add Ctrl or Alt to it", keys::pretty(&chord))); return; }
        let map = &mut cfg.terminal.keys;
        let before = keys::lookup(map, &chord).filter(|c| *c != command);
        keys::assign(map, &chord, &command);
        self.said = before.map(|b| format!("{} was {}", keys::pretty(&chord), label(&b)));
        self.waiting = None;
        out.save = true;
    }

    fn keys(&mut self, ui: &mut Ui, cfg: &mut Config, out: &mut Outcome) {
        let p = palette(ui.ctx());
        ui.horizontal(|ui| {
            ui.add(TextEdit::singleline(&mut self.find).hint_text("Find a command").desired_width(260.0).margin(vec2(10.0, 7.0)));
            if ui.add_enabled(!cfg.terminal.keys.is_empty(), Button::new("Restore the usual keys")).clicked() { cfg.terminal.keys.clear(); self.said = None; out.save = true; }
        });
        if let Some(s) = &self.said { ui.colored_label(p.accent, s); }
        let q = self.find.trim().to_lowercase();
        let macros = cfg.terminal.macros.iter().map(|m| (format!("macro:{}", m.name), format!("Macro: {}", m.name)));
        let list: Vec<(String, String)> = keys::commands().into_iter().filter(|c| c.0 != "copy").chain(macros).filter(|c| c.1.to_lowercase().contains(&q)).collect();
        if list.is_empty() { theme::dim(ui, "No command matches that"); }
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| for (id, name) in list {
            ui.horizontal(|ui| {
                theme::named_row(ui, &name, 230.0);
                for c in keys::chords(&cfg.terminal.keys, &id) {
                    if ui.add(Button::new(format!("{}  ×", keys::pretty(&c)))).on_hover_text("Remove this key").clicked() { keys::unassign(&mut cfg.terminal.keys, &c); self.said = None; out.save = true; }
                }
                if self.waiting.as_ref() == Some(&id) {
                    ui.colored_label(p.accent, "Press a key");
                    if ui.button("Cancel").clicked() { self.waiting = None; }
                } else if ui.add(Button::new("Add").frame(false)).on_hover_text("Add a key for this").clicked() { self.waiting = Some(id.clone()); self.held = None; self.said = None; }
            });
        });
    }

    fn macros(&mut self, ui: &mut Ui, cfg: &mut Config, out: &mut Outcome) {
        theme::dim(ui, "To make one, open a 5250 tab and choose Keys, then Record macro. Hidden input, such as passwords, is never recorded.");
        if cfg.terminal.macros.is_empty() { return; }
        let mut gone = None;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| for i in 0..cfg.terminal.macros.len() {
            let m = cfg.terminal.macros[i].clone();
            ui.horizontal(|ui| {
                if let Some((_, name)) = self.rename.as_mut().filter(|r| r.0 == i) {
                    ui.add(TextEdit::singleline(name).desired_width(260.0).margin(vec2(10.0, 6.0)));
                    let new = name.trim().to_string();
                    let free = !new.is_empty() && !cfg.terminal.macros.iter().enumerate().any(|(j, m)| j != i && m.name == new);
                    if ui.add_enabled(free, Button::new("Save")).clicked() {
                        // Keys follow the macro to its new name.
                        for c in cfg.terminal.keys.values_mut().filter(|c| **c == format!("macro:{}", m.name)) { *c = format!("macro:{new}"); }
                        cfg.terminal.macros[i].name = new;
                        self.rename = None;
                        out.save = true;
                    }
                    if ui.button("Cancel").clicked() { self.rename = None; }
                    return;
                }
                ui.label(RichText::new(&m.name).family(medium()));
                let k = keys::shown(&cfg.terminal.keys, &format!("macro:{}", m.name));
                if !k.is_empty() { theme::dim(ui, k); }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.sure(ui, Page::Macros, i) { gone = Some(i); }
                    if ui.button("Rename").clicked() { self.rename = Some((i, m.name.clone())); }
                });
            });
            CollapsingHeader::new("Steps").id_salt(("steps", &m.name)).show(ui, |ui| ui.add(Label::new(RichText::new(m.describe()).small()).wrap()));
            ui.separator();
        });
        if let Some(i) = gone {
            let id = format!("macro:{}", cfg.terminal.macros.remove(i).name);
            for c in keys::chords(&cfg.terminal.keys, &id) { cfg.terminal.keys.remove(&c); }
            out.save = true;
        }
    }

    /// A delete button that asks for a second click.
    fn sure(&mut self, ui: &mut Ui, page: Page, i: usize) -> bool {
        let asked = self.remove == Some((page, i));
        let r = ui.button(RichText::new(if asked { "Confirm delete" } else { "Delete" }).color(palette(ui.ctx()).bad));
        if r.clicked() { self.remove = if asked { None } else { Some((page, i)) }; return asked; }
        false
    }

    fn sets(&mut self, ui: &mut Ui, cfg: &mut Config, tabs: usize, out: &mut Outcome) {
        theme::dim(ui, "A session set remembers a group of tabs, so they can be opened together. You sign on as usual.");
        ui.horizontal(|ui| {
            ui.add_enabled(tabs > 0, TextEdit::singleline(&mut self.name).hint_text("Name for the open tabs").desired_width(260.0).margin(vec2(10.0, 7.0)));
            let name = self.name.trim().to_string();
            let old = cfg.sets.iter().any(|s| s.name == name);
            if ui.add_enabled(tabs > 0 && !name.is_empty(), Button::new(if old { "Replace with open tabs" } else { "Save open tabs" })).clicked() { out.keep = Some(name); self.name.clear(); }
            if tabs == 0 { theme::dim(ui, "Open some tabs first"); }
        });
        ui.add_space(6.0);
        let mut gone = None;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| for i in 0..cfg.sets.len() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&cfg.sets[i].name).family(medium()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.sure(ui, Page::Sets, i) { gone = Some(i); }
                    if ui.button("Open").clicked() { out.open = Some(i); }
                    if ui.checkbox(&mut cfg.sets[i].start, "Open when Halyard starts").changed() { out.save = true; }
                });
            });
            let what = cfg.sets[i].tabs.iter().map(|t| { let s = if t.system.is_empty() { &t.host } else { &t.system }; format!("{s} {}", match t.tool.as_str() { "spool" => "SPOOL files", "files" => "Files", "sql" => "SQL", _ => "5250" }) }).collect::<Vec<_>>().join(", ");
            ui.add(Label::new(RichText::new(what).small().color(palette(ui.ctx()).dim)).wrap());
            ui.separator();
        });
        if let Some(i) = gone { cfg.sets.remove(i); out.save = true; }
    }
}
fn label(command: &str) -> String { command.strip_prefix("macro:").map(|m| format!("the macro {m}")).or_else(|| keys::commands().into_iter().find(|c| c.0 == command).map(|c| c.1)).unwrap_or_else(|| command.into()) }

fn look(ui: &mut Ui, cfg: &mut Config, out: &mut Outcome) {
    let p = palette(ui.ctx());
    ui.label(RichText::new("Theme").family(medium()));
    ui.horizontal_wrapped(|ui| for t in THEMES {
        ui.allocate_ui_with_layout(vec2(150.0, 30.0), Layout::top_down(Align::Min), |ui| { ui.set_width(150.0); if theme::choice(ui, t, cfg.theme == t).clicked() { out.theme = Some(t); } });
    });
    ui.add_space(8.0);
    ui.label(RichText::new("Terminal colours").family(medium()));
    let t = &mut cfg.terminal;
    let before = theme::tube(&p, t).numbers();
    ui.horizontal_wrapped(|ui| for s in SCREENS {
        let on = t.colors == s || (t.colors.is_empty() && s == SCREENS[0]);
        if ui.selectable_label(on, s).clicked() && !on {
            // Custom begins as a copy of what's showing.
            if s == "Custom" && t.custom.is_none() { t.custom = Some(before); }
            t.colors = s.into();
            out.save = true;
        }
    });
    if t.colors == "Custom" {
        let v = t.custom.get_or_insert(before);
        ui.horizontal_wrapped(|ui| for (i, name) in std::iter::once("Background").chain(DISPLAY.iter().map(|d| d.1)).enumerate() {
            let mut c = [(v[i] >> 16) as u8, (v[i] >> 8) as u8, v[i] as u8];
            let r = ui.allocate_ui_with_layout(vec2(150.0, 30.0), Layout::left_to_right(Align::Center), |ui| {
                ui.set_min_width(150.0);
                let l = theme::named_row(ui, name, 88.0);
                ui.color_edit_button_srgb(&mut c).labelled_by(l.id)
            }).inner;
            if r.changed() { v[i] = (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32; out.save = true; }
        });
    }
    ui.add_space(8.0);
    ui.label(RichText::new("Terminal text size").family(medium()));
    ui.horizontal(|ui| {
        let mut fit = t.size <= 0.0;
        if ui.checkbox(&mut fit, "Fit the window").changed() { t.size = if fit { 0.0 } else { 16.0 }; out.save = true; }
        if !fit {
            let r = ui.add(Slider::new(&mut t.size, 9.0..=40.0).step_by(1.0).fixed_decimals(0).suffix(" pt")).on_hover_text("Smaller if the window is too small for it");
            if r.changed() { out.save = true; }
        }
    });
    ui.add_space(8.0);
    // A sample, drawn as the terminal would.
    let tube = theme::tube(&p, t);
    let size = if t.size > 0.0 { t.size.min(20.0) } else { 14.0 };
    Frame::new().fill(tube.bg).stroke(Stroke::new(1.0, p.line)).corner_radius(6).inner_margin(12).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 3.0;
        let text = |ui: &mut Ui, s: &str, c: Color| { ui.label(RichText::new(s).font(FontId::monospace(size)).color(tube.host(c))); };
        text(ui, "Work with Orders", Color::White);
        ui.horizontal(|ui| { text(ui, "Customer . . .", Color::Green); Frame::new().fill(tube.input).inner_margin(Margin::symmetric(4, 0)).show(ui, |ui| text(ui, "ALDER & FINCH", Color::Green)); });
        ui.horizontal(|ui| for (c, name) in DISPLAY { text(ui, name, c); });
        text(ui, "F3=Exit   F12=Cancel", Color::Blue);
    });
}
