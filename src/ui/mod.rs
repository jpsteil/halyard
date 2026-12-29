//! Application shell: systems sidebar, tabs and the system editor.
mod grid;
mod hosts;
pub mod keys;
pub mod macros;
mod prefs;
pub mod schema;
mod search;
mod signon;
mod sql;
mod terminal;
pub mod theme;

use crate::config::{self, Config, SavedTab, SessionSet, System};
use eframe::egui::*;
use hosts::{HostTab, Kind};
use prefs::{Page, Prefs};
use signon::{Gate, Shared};
use sql::SqlTab;
use std::time::{Duration, Instant};
use terminal::Terminal;
use theme::{palette, primary};

enum View { Terminal(Box<Terminal>), Host(Box<HostTab>), Sql(Box<SqlTab>) }
struct Tab { id: u64, view: View }
impl Tab {
    fn system(&self) -> &System { match &self.view { View::Terminal(t) => &t.system, View::Host(h) => &h.system, View::Sql(q) => &q.system } }
    fn label(&self) -> String {
        let (system, what, gate) = match &self.view { View::Terminal(t) => return t.system.title().into(), View::Host(h) => (&h.system, if h.kind == Kind::Spool { "SPOOL" } else { "files" }, &h.gate), View::Sql(q) => (&q.system, "SQL", &q.gate) };
        let who = gate.user.trim().to_uppercase();
        if gate.private && !who.is_empty() { format!("{} {what} as {who}", system.title()) } else { format!("{} {what}", system.title()) }
    }
    fn gate(&mut self) -> Option<(&System, &mut Gate)> {
        match &mut self.view { View::Terminal(t) => t.gate(), View::Host(h) => Some((&h.system, &mut h.gate)), View::Sql(q) => Some((&q.system, &mut q.gate)) }
    }
}
/// Something that would undo uncommitted changes, held back until the user says
/// what should happen to them.
enum Exit { Close(u64), SignOff(System), Quit }
struct Leaving { exit: Exit, /// The tabs being committed or rolled back, once chosen.
    chosen: Option<Vec<u64>> }
/// What a tab can show besides a terminal.
#[derive(Clone, Copy)]
enum Tool { Spool, Files, Sql }
const TOOLS: [(Tool, &str); 3] = [(Tool::Spool, "SPOOL files"), (Tool::Files, "Files"), (Tool::Sql, "SQL")];
struct Editor { index: Option<usize>, draft: System, port: String, remove: bool }

pub struct App { cfg: Config, tabs: Vec<Tab>, active: usize, next: u64, open: Option<usize>, shared: Shared, editor: Option<Editor>, prefs: Option<Prefs>, message: Option<String>,
    leaving: Option<Leaving>, /// Nothing holds up closing the window any more.
    quitting: bool,
    /// The theme on show, which may be a system's own.
    themed: String,
    /// The message on show and when it appeared.
    shown: Option<(String, Instant)> }

impl App {
    pub fn new(ctx: &Context, demo: bool) -> App {
        let mut message = None;
        let cfg = if demo {
            let system = crate::demo::start().map(|d| System { name: "Demo".into(), host: "127.0.0.1".into(), port: d.telnet, tls: false, user: "DEMO".into(), ports: Some(d.ports), ..Default::default() });
            Config { systems: system.into_iter().collect(), theme: "Dark".into(), temporary: true, ..Default::default() }
        } else {
            // An unreadable file is left alone rather than overwritten with defaults.
            Config::load().unwrap_or_else(|e| { message = Some(format!("Settings weren't loaded. {e}")); Config { temporary: true, ..Default::default() } })
        };
        theme::install(ctx, &cfg.theme);
        let mut app = App { open: (cfg.systems.len() == 1).then_some(0), cfg, tabs: vec![], active: 0, next: 0, shared: Shared::default(), editor: None, prefs: None, message, leaving: None, quitting: false, themed: String::new(), shown: None };
        for i in 0..app.cfg.sets.len() { if app.cfg.sets[i].start { app.open_set(i, ctx); } }
        app
    }
    fn open_set(&mut self, i: usize, ctx: &Context) {
        let (set, first) = (self.cfg.sets[i].clone(), self.tabs.len());
        let mut missing = 0;
        for t in &set.tabs {
            let Some(s) = t.find(&self.cfg.systems).cloned() else { missing += 1; continue };
            match t.tool.as_str() {
                "spool" => self.launch(&s, Tool::Spool, false, ctx), "files" => self.launch(&s, Tool::Files, false, ctx), "sql" => self.launch(&s, Tool::Sql, false, ctx),
                _ => self.add(View::Terminal(Box::new(Terminal::open(s, ctx)))),
            }
        }
        if self.tabs.len() > first { self.active = first; }
        if missing > 0 { self.message = Some(format!("{} in \"{}\" couldn't be opened, because the system isn't saved here any more", hosts::count(missing, "tab"), set.name)); }
    }
    fn keep_set(&mut self, name: String) {
        let tabs = self.tabs.iter().map(|t| {
            let (s, tool) = match &t.view { View::Terminal(v) => (&v.system, "5250"), View::Host(v) => (&v.system, if v.kind == Kind::Spool { "spool" } else { "files" }), View::Sql(v) => (&v.system, "sql") };
            SavedTab { system: s.name.clone(), host: s.host.clone(), port: s.port, tool: tool.into() }
        }).collect();
        match self.cfg.sets.iter_mut().find(|s| s.name == name) { Some(s) => s.tabs = tabs, None => self.cfg.sets.push(SessionSet { name, tabs, start: false }) }
        self.save();
    }
    fn preferences(&mut self, ctx: &Context) {
        let Some(mut p) = self.prefs.take() else { return };
        let o = p.show(ctx, &mut self.cfg, self.tabs.len());
        if o.save { self.save(); }
        if let Some(t) = o.theme { self.set_theme(ctx, t); }
        if let Some(n) = o.keep { self.keep_set(n); }
        if let Some(i) = o.open { self.open_set(i, ctx); } else if !o.close { self.prefs = Some(p); }
    }
    fn save(&mut self) { if let Err(e) = self.cfg.save() { self.message = Some(e); } }
    fn set_theme(&mut self, ctx: &Context, t: &str) {
        self.cfg.theme = t.into();
        self.wear(ctx);
        self.cfg.light = t == "Light";
        self.save();
    }
    /// Show the theme of the system whose tab is open.
    fn wear(&mut self, ctx: &Context) {
        let t = self.cfg.theme(self.tabs.get(self.active).map(Tab::system));
        if t != self.themed { theme::apply(ctx, t); self.themed = t.into(); }
    }
    fn add(&mut self, view: View) { self.next += 1; self.tabs.push(Tab { id: self.next, view }); self.active = self.tabs.len() - 1; }
    /// Open a tool, signed on already if the system has a shared sign-on.
    fn launch(&mut self, s: &System, tool: Tool, private: bool, ctx: &Context) {
        let g = self.shared.get(s).filter(|_| !private);
        let view = match tool {
            Tool::Sql => { let mut t = SqlTab::open(s.clone(), !self.cfg.temporary, private, ctx); if let Some(g) = &g { t.offer(g); } View::Sql(Box::new(t)) }
            _ => { let mut t = HostTab::open(s.clone(), if matches!(tool, Tool::Spool) { Kind::Spool } else { Kind::Files }, private, ctx); if let Some(g) = &g { t.offer(g); } View::Host(Box::new(t)) }
        };
        self.add(view);
    }
    /// Tabs whose uncommitted changes this would undo.
    fn held(&self, exit: &Exit) -> Vec<usize> {
        (0..self.tabs.len()).filter(|&i| {
            let View::Sql(q) = &self.tabs[i].view else { return false };
            q.holding() && match exit { Exit::Close(id) => self.tabs[i].id == *id, Exit::SignOff(s) => self.shared.uses(s, &q.system, &q.gate), Exit::Quit => true }
        }).collect()
    }
    fn leave(&mut self, exit: Exit, ctx: &Context) { if self.held(&exit).is_empty() { self.go(exit, ctx); } else { self.leaving = Some(Leaving { exit, chosen: None }); } }
    fn go(&mut self, exit: Exit, ctx: &Context) {
        match exit {
            Exit::Close(id) => if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                self.tabs.remove(i);
                if self.active > i || self.active >= self.tabs.len() { self.active = self.active.saturating_sub(1); }
            },
            Exit::SignOff(s) => self.sign_off(&s, ctx),
            Exit::Quit => { self.quitting = true; ctx.send_viewport_cmd(ViewportCommand::Close); }
        }
    }
    fn leaving(&mut self, ctx: &Context) {
        let Some(mut l) = self.leaving.take() else { return };
        let held = self.held(&l.exit);
        // Something went wrong with the changes, so stay and show what.
        if let Some(i) = l.chosen.as_ref().and_then(|c| self.tabs.iter().position(|t| c.contains(&t.id) && matches!(&t.view, View::Sql(q) if q.undone()))) { self.active = i; return; }
        if held.is_empty() { return self.go(l.exit, ctx); }
        let running = held.iter().any(|&i| matches!(&self.tabs[i].view, View::Sql(q) if q.running()));
        // It was tried and the changes are still there. The tab says why.
        if l.chosen.is_some() && !running { self.active = held[0]; return; }
        let (mut end, mut no) = (None, false);
        let m = Modal::new(Id::unique("leaving")).frame(theme::dialog(ctx)).show(ctx, |ui| {
            ui.set_width(460.0);
            let what = match &l.exit { Exit::Close(_) => "Close this tab?".to_string(), Exit::SignOff(s) => format!("Sign off from {}?", s.title()), Exit::Quit => "Close Halyard?".into() };
            ui.heading(what);
            if l.chosen.is_some() { ui.horizontal(|ui| { ui.spinner(); ui.label("Finishing the changes"); }); return; }
            ui.label(if held.len() == 1 { format!("{} has uncommitted changes.", self.tabs[held[0]].label()) } else { format!("These tabs have uncommitted changes: {}.", held.iter().map(|&i| self.tabs[i].label()).collect::<Vec<_>>().join(", ")) });
            if running { theme::dim(ui, "A statement is still running. Leaving now stops it and undoes the changes."); }
            ui.horizontal(|ui| {
                if ui.add_enabled(!running, Button::new("Commit")).on_hover_text("Keep the changes").clicked() { end = Some(true); }
                if ui.button("Roll back").on_hover_text("Undo the changes").clicked() { end = Some(false); }
                no = primary(ui, "Go back").clicked();
            });
        });
        // Dropping the connection undoes what a running statement did.
        if running && end == Some(false) { return self.go(l.exit, ctx); }
        if let Some(c) = end {
            l.chosen = Some(held.iter().map(|&i| self.tabs[i].id).collect());
            for i in held { if let View::Sql(q) = &mut self.tabs[i].view { q.end(c); } }
            ctx.request_repaint();
        }
        if l.chosen.is_some() || !(no || m.should_close()) { self.leaving = Some(l); }
    }
    /// Forget a system's sign-on and end the tabs' connections that used it.
    fn sign_off(&mut self, s: &System, ctx: &Context) {
        for t in &mut self.tabs {
            if !t.gate().is_some_and(|(system, gate)| self.shared.uses(s, system, gate)) { continue; }
            match &mut t.view {
                View::Host(h) => **h = HostTab::open(s.clone(), h.kind, false, ctx),
                View::Sql(q) => **q = q.signed_off(s.clone(), !self.cfg.temporary),
                View::Terminal(_) => {}
            }
        }
        self.shared.forget(s);
    }
    /// Share a sign-on made in one tab with the system's other tabs.
    fn share(&mut self) {
        for i in 0..self.tabs.len() {
            let Some((system, gate)) = self.tabs[i].gate() else { continue };
            let system = system.clone();
            if self.shared.heard(&system, gate).is_none() { continue; }
            for t in &mut self.tabs {
                let Some(g) = t.gate().and_then(|(s, _)| self.shared.get(s)) else { continue };
                match &mut t.view { View::Host(h) => h.offer(&g), View::Sql(q) => q.offer(&g), View::Terminal(_) => {} }
            }
        }
    }
    /// Remember the password level each system uses, for everything on that host.
    fn levels(&mut self) {
        let mut changed = false;
        for i in 0..self.tabs.len() {
            let Some((host, level)) = self.tabs[i].gate().and_then(|(s, g)| Some((s.host.clone(), g.level.take()?))) else { continue };
            for s in self.cfg.systems.iter_mut().filter(|s| s.host.eq_ignore_ascii_case(&host) && s.level != Some(level)) { s.level = Some(level); changed = true; }
            for t in &mut self.tabs {
                let s = match &mut t.view { View::Terminal(v) => &mut v.system, View::Host(v) => &mut v.system, View::Sql(v) => &mut v.system };
                if s.host.eq_ignore_ascii_case(&host) { s.level = Some(level); }
            }
        }
        if changed { self.save(); }
    }
    fn edit(&mut self, index: Option<usize>) {
        let draft = index.map(|i| self.cfg.systems[i].clone()).unwrap_or_default();
        self.editor = Some(Editor { index, port: draft.port.to_string(), draft, remove: false });
    }
    fn import(&mut self) {
        let found: Vec<System> = config::import().into_iter().filter(|s| !self.cfg.systems.iter().any(|x| x.host == s.host && x.port == s.port)).collect();
        self.message = Some(match found.len() { 0 => "No new Access Client Solutions sessions found".into(), 1 => "Imported 1 session".into(), n => format!("Imported {n} sessions") });
        if !found.is_empty() { self.cfg.systems.extend(found); self.open = Some(self.cfg.systems.len() - 1); self.save(); }
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        ui.horizontal(|ui| {
            ui.label(RichText::new("Halyard").size(22.0).family(theme::medium()));
            ui.label(RichText::new(env!("CARGO_PKG_VERSION")).small().color(p.dim)).on_hover_text("Version");
        });
        ui.add_space(14.0);
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            if ui.button("Preferences").clicked() { self.prefs = Some(Prefs::new(Page::Look)); }
            ui.add_space(8.0);
            ui.with_layout(Layout::top_down(Align::Min), |ui| ScrollArea::vertical().auto_shrink(false).show(ui, |ui| { self.systems(ui); self.session_sets(ui); }));
        });
    }
    fn session_sets(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        let mut open = None;
        ui.add_space(14.0);
        ui.label(RichText::new("Session sets").small().color(p.dim));
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (i, s) in self.cfg.sets.iter().enumerate() {
                if theme::row(ui, &[theme::col(&s.name, 1.0)], false, false).on_hover_text(format!("Open {}", hosts::count(s.tabs.len() as u64, "tab"))).clicked() { open = Some(i); }
            }
            let last = if self.cfg.sets.is_empty() { "New set" } else { "Manage" };
            if theme::row(ui, &[Col { color: Some(p.dim), ..theme::col(last, 1.0) }], false, false).on_hover_text("Save the open tabs as a set, or change your sets").clicked() { self.prefs = Some(Prefs::new(Page::Sets)); }
        });
        if let Some(i) = open { let ctx = ui.ctx().clone(); self.open_set(i, &ctx); }
    }
    fn systems(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        let mut edit = None;
        for i in 0..self.cfg.systems.len() {
            let s = self.cfg.systems[i].clone();
            let open = self.open == Some(i);
            let r = theme::row(ui, &[theme::col(s.title(), 1.0)], open, false);
            if r.clicked() { self.open = if open { None } else { Some(i) }; }
            if !open { continue; }
            ui.indent(("system", i), |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let ctx = ui.ctx().clone();
                if theme::row(ui, &[theme::col("5250", 1.0)], false, false).clicked() { self.add(View::Terminal(Box::new(Terminal::open(s.clone(), &ctx)))); }
                for (tool, name) in TOOLS { if theme::row(ui, &[theme::col(name, 1.0)], false, false).clicked() { self.launch(&s, tool, false, &ctx); } }
                if let Some(g) = self.shared.get(&s) {
                    let who = format!("Signed on: {}", g.user.to_uppercase());
                    let r = theme::row(ui, &[Col { color: Some(p.dim), ..theme::col(&who, 1.0) }], false, false).on_hover_text("Sign off or use another user");
                    Popup::menu(&r).show(|ui| {
                        ui.set_min_width(220.0);
                        if ui.button("Sign off").on_hover_text("Forgets the password and signs off this system's tabs. Open terminals and tabs opened as someone else stay.").clicked() { self.leave(Exit::SignOff(s.clone()), &ctx); }
                        ui.separator();
                        theme::dim(ui, "Open as someone else");
                        for (tool, name) in TOOLS { if ui.button(name).clicked() { self.launch(&s, tool, true, &ctx); } }
                    });
                }
                if theme::row(ui, &[Col { color: Some(p.dim), ..theme::col("Settings", 1.0) }], false, false).clicked() { edit = Some(i); }
            });
        }
        if edit.is_some() { self.edit(edit); }
        ui.add_space(8.0);
        if ui.button("Add system").clicked() { self.edit(None); }
    }

    fn tab_strip(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        let mut close = None;
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for i in 0..self.tabs.len() {
                let on = i == self.active;
                let live = matches!(&self.tabs[i].view, View::Terminal(t) if t.live());
                Frame::new().fill(if on { p.raised } else { Color32::TRANSPARENT }).corner_radius(6).inner_margin(Margin::symmetric(10, 2)).show(ui, |ui| {
                    if matches!(self.tabs[i].view, View::Terminal(_)) { let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover()); ui.painter().circle_filled(r.center(), 3.5, if live { p.good } else { p.dim }); }
                    let waiting = matches!(&self.tabs[i].view, View::Sql(q) if q.holding());
                    if waiting { let (r, h) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover()); let long = matches!(&self.tabs[i].view, View::Sql(q) if q.waiting_long()); ui.painter().circle_filled(r.center(), 3.5, if long { p.bad } else { p.accent }); h.on_hover_text(if long { "Uncommitted changes have kept rows locked for over 5 minutes" } else { "Uncommitted changes" }); ui.ctx().request_repaint_after(std::time::Duration::from_secs(20)); }
                    let t = RichText::new(self.tabs[i].label()).color(if on { p.text } else { p.dim });
                    if ui.add(Button::new(t).frame(false)).clicked() { self.active = i; if let View::Terminal(t) = &mut self.tabs[i].view { t.focus(); } }
                    if ui.add(Button::new(RichText::new("×").size(18.0).color(p.dim)).frame(false)).on_hover_text("Close tab").clicked() { close = Some(i); }
                });
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(Tab { view: View::Terminal(t), .. }) = self.tabs.get_mut(self.active) { ui.menu_button("Keys", |ui| t.menu(ui)); if t.recording() && primary(ui, "Stop recording").clicked() { t.stop_recording(); } }
            });
        });
        if let Some(i) = close { let id = self.tabs[i].id; self.leave(Exit::Close(id), &ui.ctx().clone()); }
    }

    /// One bar for the whole app; the open tab decides what it says.
    fn status_bar(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        ui.spacing_mut().item_spacing.x = 14.0;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(t) = self.tabs.get_mut(self.active) {
                match &mut t.view { View::Terminal(v) => v.status_right(ui), View::Host(v) => v.status_right(ui), View::Sql(v) => v.status_right(ui) }
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                if let Some(m) = self.message.take() { self.shown = Some((m, Instant::now())); }
                if self.shown.as_ref().is_some_and(|m| m.1.elapsed() > Duration::from_secs(15)) { self.shown = None; }
                if let Some((m, _)) = &self.shown {
                    theme::status(ui, m, p.accent).on_hover_text(m);
                    ui.ctx().request_repaint_after(Duration::from_secs(1));
                }
                match self.tabs.get_mut(self.active) {
                    Some(t) => {
                        let system = match &t.view { View::Terminal(v) => v.system.title(), View::Host(v) => v.system.title(), View::Sql(v) => v.system.title() }.to_string();
                        theme::status(ui, &system, p.text);
                        match &mut t.view { View::Terminal(v) => v.status_left(ui), View::Host(v) => v.status_left(ui), View::Sql(v) => v.status_left(ui) }
                    }
                    None => {
                        let n = self.cfg.systems.len();
                        theme::status(ui, &match n { 0 => "No systems yet".to_string(), 1 => "1 system".to_string(), n => format!("{n} systems") }, p.dim);
                    }
                }
            });
        });
    }

    fn welcome(&mut self, ui: &mut Ui) {
        terminal::centered(ui, |ui| {
            ui.set_max_width(440.0);
            if self.cfg.systems.is_empty() {
                ui.heading("Add your first system");
                theme::dim(ui, "Enter a host name, or bring in the sessions you already use in Access Client Solutions.");
                ui.add_space(8.0);
                if primary(ui, "Add system").clicked() { self.edit(None); }
                if ui.button("Import existing sessions").clicked() { self.import(); }
            } else {
                ui.heading("Nothing open");
                theme::dim(ui, "Pick a system on the left to open a terminal, SPOOL files, files or SQL.");
            }
        });
    }

    fn editor(&mut self, ctx: &Context) {
        let Some(e) = &mut self.editor else { return };
        let p = palette(ctx);
        let (mut done, mut save, mut remove) = (false, false, false);
        let port = e.port.trim().parse::<u16>().ok().filter(|n| *n > 0);
        let valid = !e.draft.host.trim().is_empty() && port.is_some() && e.draft.user.trim().chars().count() <= 10 && e.draft.device.trim().chars().count() <= 10;
        let m = Modal::new(Id::unique("editor")).frame(theme::dialog(ctx)).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.heading(if e.index.is_some() { "System settings" } else { "Add system" });
            theme::field(ui, "Host", &mut e.draft.host, "Host name or IP address", false);
            theme::field(ui, "Name", &mut e.draft.name, "Optional, shown in the sidebar", false);
            ui.columns(2, |c| {
                theme::field(&mut c[0], "User", &mut e.draft.user, "Optional", false);
                theme::field(&mut c[1], "Device name", &mut e.draft.device, "Assigned by the system", false);
            });
            theme::field(ui, "Terminal port", &mut e.port, "992", false);
            if ui.checkbox(&mut e.draft.tls, "Encrypt with TLS").changed() {
                if e.draft.tls && e.port == "23" { e.port = "992".into(); } else if !e.draft.tls && e.port == "992" { e.port = "23".into(); }
            }
            if !e.draft.tls { ui.label(RichText::new("Without TLS, terminal passwords cross the network in the clear.").small().color(p.bad)); }
            ui.checkbox(&mut e.draft.wide, "Allow 27 × 132 screens");
            ui.checkbox(&mut e.draft.sign_on, "Sign on to terminals from Halyard").on_hover_text("One sign-on opens terminals along with SPOOL files, Files and SQL. The system decides whether to allow it (QRMTSIGN). Most that don't will show their own sign-on screen, but one set to *REJECT refuses the terminal: turn this off for it.");
            ui.checkbox(&mut e.draft.production, "Production system").on_hover_text("Ask before every SQL UPDATE, DELETE, MERGE, ALTER and DROP, and start SQL tabs with Auto-commit off");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.add_enabled_ui(valid, |ui| primary(ui, "Save")).inner.clicked() { save = true; }
                if ui.button("Cancel").clicked() { done = true; }
                if e.index.is_some() {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let t = RichText::new(if e.remove { "Confirm remove" } else { "Remove" }).color(p.bad);
                        if ui.button(t).clicked() { if e.remove { remove = true } else { e.remove = true } }
                    });
                }
            });
        });
        if save {
            let mut s = e.draft.clone();
            for v in [&mut s.host, &mut s.name, &mut s.user, &mut s.device] { *v = v.trim().to_string(); }
            s.port = port.unwrap_or(992);
            let i = e.index.unwrap_or(self.cfg.systems.len());
            // A trusted certificate and a password level belong to one host only.
            match self.cfg.systems.get(i) { Some(old) if old.host == s.host => s.level = old.level, Some(_) => { s.pin.clear(); s.level = None; } None => {} }
            // Open tabs follow the edit, so Reconnect uses the new settings.
            if let Some(old) = self.cfg.systems.get(i) {
                self.shared.edited(old, &s);
                for t in &mut self.tabs {
                    match &mut t.view {
                        View::Terminal(v) if v.system.same_entry(old) => v.system = s.clone(),
                        View::Host(v) if v.system.same_entry(old) => v.update(&s),
                        View::Sql(v) if v.system.same_entry(old) => v.update(&s),
                        _ => {}
                    }
                }
            }
            if i < self.cfg.systems.len() { self.cfg.systems[i] = s } else { self.cfg.systems.push(s) }
            self.open = Some(i);
        }
        if remove { if let Some(i) = e.index { let s = self.cfg.systems.remove(i); self.shared.forget(&s); self.open = None; } }
        if save || remove { self.save(); done = true; }
        if done || m.should_close() { self.editor = None; }
    }
}
use theme::Col;

impl eframe::App for App {
    // Only the window's place is kept, not scroll positions and the like.
    fn persist_egui_memory(&self) -> bool { false }
    /// Runs even while the window is minimized, unlike `ui`.
    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        if self.quitting || !ctx.input(|i| i.viewport().close_requested()) || self.held(&Exit::Quit).is_empty() { return; }
        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        if self.leaving.as_ref().is_none_or(|l| l.chosen.is_none()) { self.leaving = Some(Leaving { exit: Exit::Quit, chosen: None }); }
    }
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) { self.draw(ui); }
}
impl App {
    /// One frame of the whole window.
    pub fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.wear(&ctx);
        let p = palette(&ctx);
        // Take in background results first, so the bar and the view agree.
        for t in &mut self.tabs { match &mut t.view { View::Host(h) => h.poll(), View::Sql(q) => q.poll(), View::Terminal(v) => { v.poll(&ctx); if let Some(g) = self.shared.get(&v.system) { v.offer(&g, &ctx); } } } }
        self.levels();
        self.share();
        for t in &mut self.tabs { if let View::Sql(q) = &mut t.view { q.blocked = self.leaving.is_some(); } }
        Panel::bottom("status").exact_size(32.0).frame(Frame::new().fill(p.side).inner_margin(Margin::symmetric(16, 3))).show(ui, |ui| self.status_bar(ui));
        Panel::left("systems").exact_size(216.0).resizable(false).frame(Frame::new().fill(p.side).inner_margin(16)).show(ui, |ui| self.sidebar(ui));
        if !self.tabs.is_empty() { Panel::top("tabs").exact_size(46.0).frame(Frame::new().fill(p.bg).inner_margin(Margin::symmetric(10, 6))).show(ui, |ui| self.tab_strip(ui)); }
        CentralPanel::default().frame(Frame::new().fill(p.bg)).show(ui, |ui| {
            let Some(t) = self.tabs.get_mut(self.active) else { return self.welcome(ui) };
            let (pin, host) = ui.push_id(t.id, |ui| match &mut t.view { View::Terminal(v) => { let look = self.cfg.look(&v.system); (v.show(ui, &self.cfg.terminal, look), v.system.host.clone()) }, View::Host(v) => (v.show(ui), v.system.host.clone()), View::Sql(v) => (v.show(ui), v.system.host.clone()) }).inner;
            if let Some(f) = pin { for s in self.cfg.systems.iter_mut().filter(|s| s.host == host) { s.pin = f.clone(); } self.save(); }
        });
        let recorded: Vec<_> = self.tabs.iter_mut().filter_map(|t| match &mut t.view { View::Terminal(v) => v.recorded.take(), _ => None }).collect();
        for m in recorded {
            let list = &mut self.cfg.terminal.macros;
            match list.iter_mut().find(|x| x.name == m.name) { Some(x) => *x = m, None => list.push(m) }
            list.sort_by_key(|m| m.name.to_lowercase());
            self.save();
        }
        self.editor(&ctx);
        self.preferences(&ctx);
        self.leaving(&ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::{Cursor, Look}, paint::Offscreen};
    /// The app without a window, on the demo system.
    struct Rig { o: Offscreen, app: App }
    impl Rig {
        fn new() -> Rig { let o = Offscreen::new(vec2(1240.0, 780.0), 1.0); let app = App::new(&o.ctx, true); Rig { o, app } }
        fn step(&mut self, events: Vec<Event>) { let app = &mut self.app; self.o.frame(events, |ui| app.draw(ui)); }
        /// Draw until something is true.
        fn until(&mut self, what: &str, f: impl Fn(&App) -> bool) {
            for _ in 0..500 { self.step(vec![]); if f(&self.app) { return; } std::thread::sleep(Duration::from_millis(10)); }
            panic!("never happened: {what}");
        }
        fn key(&mut self, key: Key) { for pressed in [true, false] { self.step(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]); } }
        /// Keep a picture where HALYARD_SHOTS says, for looking at by hand.
        fn shot(&mut self, name: &str) {
            self.step(vec![]);
            if let Some(d) = std::env::var_os("HALYARD_SHOTS") {
                // Dialogs take a moment to appear.
                for _ in 0..8 { std::thread::sleep(Duration::from_millis(40)); self.step(vec![]); }
                std::fs::write(std::path::Path::new(&d).join(format!("{name}.png")), self.o.png().unwrap()).unwrap(); }
        }
        fn terminal(&mut self) {
            let (s, ctx) = (self.app.cfg.systems[0].clone(), self.o.ctx.clone());
            self.app.add(View::Terminal(Box::new(Terminal::open(s, &ctx))));
            self.until("connected", |a| matches!(&a.tabs[a.active].view, View::Terminal(t) if t.live()));
        }
    }
    #[test]
    fn systems_show_their_own_look() {
        let mut r = Rig::new();
        r.terminal();
        r.app.cfg.systems[0].theme = "Light".into();
        r.app.cfg.systems[0].look = Some(Look { colors: "Custom".into(), custom: Some([0, 0x24D830, 0xFFFFFF, 0xFF5050, 0x58F0F0, 0xFFFF00, 0xFF80FF, 0x7890F0]), surface: Some([0, 0x202020, 0xFFFFFF]), cursor: Cursor::Block, ..Default::default() });
        r.step(vec![Event::Text("jim".into())]);
        r.shot("own-look");
        assert_eq!(r.app.themed, "Light");
        let mut p = Prefs::new(Page::Look);
        p.choose(0);
        r.app.prefs = Some(p);
        r.shot("own-look-preferences");
        r.app.prefs = None;
        r.key(Key::Enter);
        r.app.tabs.clear();
        r.shot("no-tabs");
        assert_eq!(r.app.themed, "Dark");
    }
    #[test]
    fn one_sign_on_opens_terminals_too() {
        let text = |a: &App, i: usize| match &a.tabs[i].view { View::Terminal(t) => t.text(), _ => String::new() };
        let mut r = Rig::new();
        r.app.cfg.systems[0].sign_on = true;
        let (s, ctx) = (r.app.cfg.systems[0].clone(), r.o.ctx.clone());
        r.app.add(View::Terminal(Box::new(Terminal::open(s.clone(), &ctx))));
        for _ in 0..3 { r.step(vec![]); }
        r.shot("terminal-sign-on");
        r.step(vec![Event::Text("secret".into())]);
        r.key(Key::Enter);
        r.until("the terminal signs on", |a| text(a, 0).contains("Demo Main Menu"));
        assert!(text(&r.app, 0).contains("DEMO"));
        // Tabs of every kind follow without asking.
        r.app.launch(&s, Tool::Files, false, &ctx);
        r.until("files signs on", |a| matches!(&a.tabs[1].view, View::Host(h) if h.connected()));
        r.app.add(View::Terminal(Box::new(Terminal::open(s.clone(), &ctx))));
        r.until("a second terminal signs on", |a| text(a, 2).contains("Demo Main Menu"));
        // The other way round, and off again.
        let mut r = Rig::new();
        r.terminal();
        r.until("the system's own screen", |a| text(a, 0).contains("Sign On"));
    }
}
