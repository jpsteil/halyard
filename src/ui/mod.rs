//! Application shell: systems sidebar, tabs and the system editor.
mod ai;
mod console;
mod grid;
mod hosts;
mod icons;
pub mod keys;
pub mod macros;
mod prefs;
mod remote;
pub mod schema;
mod search;
mod signon;
mod sql;
mod ssh;
mod terminal;
pub mod theme;
mod typing;
mod updates;

use crate::config::{self, Config, SavedTab, SessionSet, System};
use eframe::egui::*;
pub use hosts::create_new;
use hosts::{HostTab, Kind};
use prefs::{Page, Prefs};
use signon::{Gate, Shared};
use sql::SqlTab;
use ssh::{Learned, SshTab};
use std::time::{Duration, Instant};
use terminal::Terminal;
use theme::{palette, primary};

enum View { Terminal(Box<Terminal>), Host(Box<HostTab>), Sql(Box<SqlTab>), Ssh(Box<SshTab>) }
struct Tab { id: u64, view: View, /// Opened by an AI tool.
    ai: bool }
impl Tab {
    fn system(&self) -> &System { match &self.view { View::Terminal(t) => &t.system, View::Host(h) => &h.system, View::Sql(q) => &q.system, View::Ssh(t) => &t.system } }
    /// What it shows; `None` is a 5250 terminal.
    fn tool(&self) -> Option<Tool> { match &self.view { View::Terminal(_) => None, View::Host(h) => Some(match h.kind { Kind::Spool => Tool::Spool, Kind::Files => Tool::Files, Kind::Source => Tool::Source }), View::Sql(_) => Some(Tool::Sql), View::Ssh(_) => Some(Tool::Ssh) } }
    /// Put the keyboard in it, if it's a terminal.
    fn focus(&mut self) { match &mut self.view { View::Terminal(t) => t.focus(), View::Ssh(t) => t.focus(), _ => {} } }
    /// Connected, or for the tabs that reconnect by themselves, signed on.
    fn live(&self) -> bool { match &self.view { View::Terminal(t) => t.live(), View::Host(h) => h.connected(), View::Sql(q) => q.connected(), View::Ssh(t) => t.live() } }
    /// What's open in it, in full.
    fn full(&self) -> Option<String> { match &self.view { View::Host(h) => h.editor.as_ref().map(|e| e.full()), _ => None } }
    fn label(&self) -> String {
        if let View::Host(h) = &self.view && let Some(e) = &h.editor {
            // A long file name would push the other tabs away.
            let n = e.short();
            let n = if n.chars().count() > 30 { n.chars().take(29).collect::<String>() + "…" } else { n };
            let who = h.gate.user.trim().to_uppercase();
            return if h.gate.private && !who.is_empty() { format!("{n} - {} as {who}", h.system.title()) } else { format!("{n} - {}", h.system.title()) };
        }
        let (system, what, gate) = match &self.view { View::Terminal(t) => return if self.ai { format!("{} (AI)", t.system.title()) } else { t.system.title().into() }, View::Host(h) => (&h.system, match h.kind { Kind::Spool => "SPOOL", Kind::Files => "files", Kind::Source => "source" }, &h.gate), View::Sql(q) => (&q.system, "SQL", &q.gate), View::Ssh(t) => (&t.system, "SSH", &t.entry.gate) };
        let who = gate.user.trim().to_uppercase();
        if gate.private && !who.is_empty() { format!("{} {what} as {who}", system.title()) } else { format!("{} {what}", system.title()) }
    }
    fn gate(&mut self) -> Option<(&System, &mut Gate)> {
        match &mut self.view { View::Terminal(t) => t.gate(), View::Host(h) => Some((&h.system, &mut h.gate)), View::Sql(q) => Some((&q.system, &mut q.gate)), View::Ssh(t) => Some((&t.system, &mut t.entry.gate)) }
    }
}
/// Something that would undo uncommitted changes, held back until the user says
/// what should happen to them.
enum Exit { Close(u64), SignOff(System), Quit }
struct Leaving { exit: Exit, /// Terminals in use that this closes, until the user agrees.
    sessions: Vec<String>, /// The tabs being committed or rolled back, once chosen.
    chosen: Option<Vec<u64>>, /// Files and members that weren't saved can go.
    discard: bool }
/// What a tab can show besides a terminal.
#[derive(Clone, Copy, PartialEq)]
enum Tool { Spool, Files, Source, Sql, Ssh }
const TOOLS: [(Tool, &str); 5] = [(Tool::Ssh, "SSH"), (Tool::Spool, "SPOOL files"), (Tool::Files, "Files"), (Tool::Source, "Source"), (Tool::Sql, "SQL")];
struct Editor { index: Option<usize>, draft: System, port: String, /// The libraries for AI tools, as typed.
    ai: String, /// And their folders.
    folders: String, ssh: String, remove: bool, /// Showing how its terminals look, not how to connect.
    look: bool }

/// Made from docs/manual.md by tools/build-manual.py.
const MANUAL: &[u8] = include_bytes!("../../docs/manual.pdf");
pub struct App { cfg: Config, /// How opening the manual went.
    opening: Option<std::sync::mpsc::Receiver<Result<(), String>>>, tabs: Vec<Tab>, active: usize, next: u64, open: Option<usize>, shared: Shared, editor: Option<Editor>, prefs: Option<Prefs>, message: Option<String>,
    leaving: Option<Leaving>, /// A tool was clicked that's open already, in this tab. `None` is a 5250 terminal.
    another: Option<(System, Option<Tool>, u64)>, /// Nothing holds up closing the window any more.
    quitting: bool,
    /// The theme on show, which may be a system's own.
    themed: String,
    remote: remote::Remote, updates: updates::Updates, consoles: console::Consoles, /// One couldn't start, so it isn't tried again by itself.
    consoles_failed: bool,
    /// The message on show and when it appeared.
    shown: Option<(String, Instant)> }

impl App {
    pub fn new(ctx: &Context, demo: bool) -> App { App::make(ctx, demo, true) }
    /// Without a window: nothing opens by itself and settings are never written.
    pub fn headless(ctx: &Context, demo: bool) -> Result<App, String> {
        let mut app = App::make(ctx, demo, false);
        if let Some(m) = app.message.take() { return Err(m); }
        app.cfg.temporary = true;
        Ok(app)
    }
    fn make(ctx: &Context, demo: bool, sets: bool) -> App {
        let mut message = None;
        let cfg = if demo {
            let system = crate::demo::start().map(|d| System { name: "Demo".into(), host: "127.0.0.1".into(), port: d.telnet, ssh_port: d.ssh, tls: false, user: "DEMO".into(), ports: Some(d.ports), ..Default::default() });
            Config { systems: system.into_iter().collect(), theme: "Dark".into(), terminal: config::TerminalSettings { macros: vec![crate::demo::example()], ..Default::default() }, temporary: true, ..Default::default() }
        } else {
            // An unreadable file is left alone rather than overwritten with defaults.
            Config::load().unwrap_or_else(|e| { message = Some(format!("Settings weren't loaded. {e}")); Config { temporary: true, ..Default::default() } })
        };
        theme::install(ctx, &cfg.theme);
        let mut app = App { open: (cfg.systems.len() == 1).then_some(0), cfg, tabs: vec![], active: 0, opening: None, next: 0, shared: Shared::default(), consoles: Default::default(), consoles_failed: false, editor: None, prefs: None, message, leaving: None, another: None, quitting: false, themed: String::new(), remote: Default::default(), updates: Default::default(), shown: None };
        if !sets { return app; }
        for i in 0..app.cfg.sets.len() { if app.cfg.sets[i].start { app.open_set(i, ctx); } }
        app
    }
    fn open_set(&mut self, i: usize, ctx: &Context) {
        let (set, first) = (self.cfg.sets[i].clone(), self.tabs.len());
        let mut missing = 0;
        for t in &set.tabs {
            let Some(s) = t.find(&self.cfg.systems).cloned() else { missing += 1; continue };
            match t.tool.as_str() {
                "spool" => self.launch(&s, Tool::Spool, false, ctx), "files" => self.launch(&s, Tool::Files, false, ctx), "source" => self.launch(&s, Tool::Source, false, ctx), "sql" => self.launch(&s, Tool::Sql, false, ctx), "ssh" => self.launch(&s, Tool::Ssh, false, ctx),
                _ => self.add(View::Terminal(Box::new(Terminal::open(s, ctx)))),
            }
        }
        if self.tabs.len() > first { self.active = first; }
        if missing > 0 { self.message = Some(format!("{} in \"{}\" couldn't be opened, because the system isn't saved here any more", hosts::count(missing, "tab"), set.name)); }
    }
    fn keep_set(&mut self, name: String) {
        let tabs = self.tabs.iter().map(|t| {
            let (s, tool) = match &t.view { View::Terminal(v) => (&v.system, "5250"), View::Host(v) => (&v.system, match v.kind { Kind::Spool => "spool", Kind::Files => "files", Kind::Source => "source" }), View::Sql(v) => (&v.system, "sql"), View::Ssh(v) => (&v.system, "ssh") };
            SavedTab { system: s.name.clone(), host: s.host.clone(), port: s.port, tool: tool.into() }
        }).collect();
        match self.cfg.sets.iter_mut().find(|s| s.name == name) { Some(s) => s.tabs = tabs, None => self.cfg.sets.push(SessionSet { name, tabs, start: false }) }
        self.save();
    }
    fn preferences(&mut self, ctx: &Context) {
        let Some(mut p) = self.prefs.take() else { return };
        let o = p.show(ctx, &mut self.cfg, self.tabs.len(), &mut self.updates, &self.remote.ai.log);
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
    fn add(&mut self, view: View) { self.next += 1; self.tabs.push(Tab { id: self.next, view, ai: false }); self.active = self.tabs.len() - 1; }
    /// Open a tool, signed on already if the system has a shared sign-on.
    fn launch(&mut self, s: &System, tool: Tool, private: bool, ctx: &Context) {
        let g = self.shared.get(s).filter(|_| !private);
        let view = match tool {
            Tool::Ssh => { let mut t = SshTab::open(s.clone(), private); if let Some(g) = &g { t.offer(g, ctx); } View::Ssh(Box::new(t)) }
            Tool::Sql => { let mut t = SqlTab::open(s.clone(), !self.cfg.temporary, private, ctx); if let Some(g) = &g { t.offer(g); } View::Sql(Box::new(t)) }
            _ => { let mut t = HostTab::open(s.clone(), match tool { Tool::Spool => Kind::Spool, Tool::Source => Kind::Source, _ => Kind::Files }, !self.cfg.temporary, private, ctx); if let Some(g) = &g { t.offer(g); } View::Host(Box::new(t)) }
        };
        self.add(view);
    }
    fn fresh(&mut self, s: &System, tool: Option<Tool>, ctx: &Context) { match tool { Some(t) => self.launch(s, t, false, ctx), None => self.add(View::Terminal(Box::new(Terminal::open(s.clone(), ctx)))) } }
    /// A tool was chosen in the sidebar. One click is easily made to get back to
    /// a tab, so ask if there is one. AI tools' tabs and other users' don't count.
    fn pick(&mut self, s: &System, tool: Option<Tool>, ctx: &Context) {
        let open = self.tabs.iter_mut().rev().filter_map(|t| (t.tool() == tool && !t.ai && t.system().same_entry(s) && !t.gate().is_some_and(|(_, g)| g.private)).then_some(t.id)).next();
        match open.filter(|_| !self.cfg.double_click) { Some(id) => self.another = Some((s.clone(), tool, id)), None => self.fresh(s, tool, ctx) }
    }
    fn another(&mut self, ctx: &Context) {
        let Some((s, tool, id)) = self.another.take() else { return };
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return };
        let name = tool.map_or("5250", |t| TOOLS.iter().find(|x| x.0 == t).map_or("", |x| x.1));
        let (mut go, mut new, mut no) = (false, false, false);
        Modal::new(Id::unique("another")).frame(theme::dialog(ctx)).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.heading(format!("{name} is already open for {}", s.title()));
            ui.label("Go to the open tab, or open another?");
            ui.horizontal(|ui| {
                go = primary(ui, "Go to open tab").on_hover_text(self.tabs[i].full().unwrap_or_else(|| self.tabs[i].label())).clicked();
                new = ui.button("Open another").clicked();
                no = ui.button("Cancel").clicked();
            });
            // A click beside it doesn't count, as the second of two would close it unread.
            ui.input(|i| { go |= i.key_pressed(Key::Enter); no |= i.key_pressed(Key::Escape); });
        });
        if new { self.fresh(&s, tool, ctx); } else if go && !no { self.active = i; self.tabs[i].focus(); } else if !no { self.another = Some((s, tool, id)); return; }
        ctx.request_repaint();
    }
    /// Tabs whose uncommitted changes this would undo.
    fn held(&self, exit: &Exit) -> Vec<usize> {
        (0..self.tabs.len()).filter(|&i| {
            let View::Sql(q) = &self.tabs[i].view else { return false };
            q.holding() && match exit { Exit::Close(id) => self.tabs[i].id == *id, Exit::SignOff(s) => self.shared.uses(s, &q.system, &q.gate), Exit::Quit => true }
        }).collect()
    }
    /// Files and members this would close with unsaved changes.
    fn unsaved(&self, exit: &Exit) -> Vec<String> {
        self.tabs.iter().filter_map(|t| {
            let View::Host(h) = &t.view else { return None };
            h.unsaved().filter(|_| match exit { Exit::Close(id) => t.id == *id, Exit::SignOff(s) => self.shared.uses(s, &h.system, &h.gate), Exit::Quit => true })
        }).collect()
    }
    /// Terminals someone is signed on to that this would close.
    fn sessions(&self, exit: &Exit) -> Vec<String> {
        if self.cfg.close_unasked { return vec![]; }
        self.tabs.iter().filter(|t| match &t.view { View::Terminal(v) => v.in_use(), View::Ssh(v) => v.live(), _ => false } && match exit { Exit::Close(id) => t.id == *id, Exit::SignOff(_) => false, Exit::Quit => true }).map(Tab::label).collect()
    }
    fn leave(&mut self, exit: Exit, ctx: &Context) { let sessions = self.sessions(&exit); if sessions.is_empty() && self.held(&exit).is_empty() && self.unsaved(&exit).is_empty() { self.go(exit, ctx); } else { self.leaving = Some(Leaving { exit, sessions, chosen: None, discard: false }); } }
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
        let unsaved = if l.discard { vec![] } else { self.unsaved(&l.exit) };
        if !unsaved.is_empty() {
            let (mut yes, mut no) = (false, false);
            let m = Modal::new(Id::unique("unsaved")).frame(theme::dialog(ctx)).show(ctx, |ui| {
                ui.set_width(440.0);
                ui.heading("Discard unsaved changes?");
                ui.label(format!("{} {} been saved.", unsaved.join(", "), if unsaved.len() == 1 { "hasn't" } else { "haven't" }));
                ui.horizontal(|ui| { no = primary(ui, "Go back").clicked(); yes = ui.add(Button::new(RichText::new("Discard").color(palette(ctx).bad))).clicked(); });
            });
            l.discard = yes;
            if yes || !(no || m.should_close()) { self.leaving = Some(l); ctx.request_repaint(); }
            return;
        }
        // Asked before SQL changes are settled, while going back still leaves everything as it was.
        if !l.sessions.is_empty() {
            let (mut yes, mut no) = (false, false);
            let m = Modal::new(Id::unique("sessions")).frame(theme::dialog(ctx)).show(ctx, |ui| {
                ui.set_width(440.0);
                ui.heading(if matches!(l.exit, Exit::Quit) { "Close Halyard?" } else { "Close this session?" });
                ui.label(if l.sessions.len() == 1 { format!("{} is still in use. Anything unfinished there may be lost.", l.sessions[0]) } else { format!("These are still in use: {}. Anything unfinished there may be lost.", l.sessions.join(", ")) });
                ui.horizontal(|ui| { no = primary(ui, "Go back").clicked(); yes = ui.add(Button::new(RichText::new("Close anyway").color(palette(ctx).bad))).clicked(); });
            });
            if yes { l.sessions.clear(); }
            if yes || !(no || m.should_close()) { self.leaving = Some(l); ctx.request_repaint(); }
            return;
        }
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
                View::Host(h) => **h = HostTab::open(s.clone(), h.kind, !self.cfg.temporary, false, ctx),
                View::Sql(q) => **q = q.signed_off(s.clone(), !self.cfg.temporary),
                // It stays open, but can't be opened again without signing on.
                View::Ssh(t) => t.signed_off(),
                View::Terminal(_) => {}
            }
        }
        if let Some(g) = self.shared.get(s) { g.secret().forget(); }
        self.shared.forget(s);
        self.consoles.stop(s);
    }
    /// Share a sign-on made in one tab with the system's other tabs.
    fn share(&mut self) {
        for i in 0..self.tabs.len() {
            let Some((system, gate)) = self.tabs[i].gate() else { continue };
            let system = system.clone();
            if self.shared.heard(&system, gate).is_none() { continue; }
            for t in &mut self.tabs {
                let Some(g) = t.gate().and_then(|(s, _)| self.shared.get(s)) else { continue };
                match &mut t.view { View::Host(h) => h.offer(&g), View::Sql(q) => q.offer(&g), View::Terminal(_) | View::Ssh(_) => {} }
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
                let s = match &mut t.view { View::Terminal(v) => &mut v.system, View::Host(v) => &mut v.system, View::Sql(v) => &mut v.system, View::Ssh(v) => &mut v.system };
                if s.host.eq_ignore_ascii_case(&host) { s.level = Some(level); }
            }
        }
        if changed { self.save(); }
    }
    fn edit(&mut self, index: Option<usize>) {
        let draft = index.map(|i| self.cfg.systems[i].clone()).unwrap_or_default();
        self.editor = Some(Editor { index, port: draft.port.to_string(), ai: draft.ai.join(" "), folders: draft.ai_folders.join(", "), ssh: if draft.ssh_port > 0 { draft.ssh_port.to_string() } else { String::new() }, draft, remove: false, look: false });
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
                let r = theme::row(ui, &[theme::col(&s.name, 1.0)], false, false).on_hover_text(format!("Open {}", hosts::count(s.tabs.len() as u64, "tab"))); if self.opens(&r) { open = Some(i); }
            }
            let last = if self.cfg.sets.is_empty() { "New set" } else { "Manage" };
            if theme::row(ui, &[Col { color: Some(p.dim), ..theme::col(last, 1.0) }], false, false).on_hover_text("Save the open tabs as a set, or change your sets").clicked() { self.prefs = Some(Prefs::new(Page::Sets)); }
        });
        if let Some(i) = open { let ctx = ui.ctx().clone(); self.open_set(i, &ctx); }
    }
    /// Whether something in the sidebar was asked to open.
    fn opens(&self, r: &Response) -> bool {
        if self.cfg.double_click { r.clone().on_hover_text("Double-click to open"); }
        theme::opens(r)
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
                let r = theme::row(ui, &[theme::col("5250", 1.0)], false, false);
                if self.opens(&r) { self.pick(&s, None, &ctx); }
                for (tool, name) in TOOLS { let r = theme::row(ui, &[theme::col(name, 1.0)], false, false); if self.opens(&r) { self.pick(&s, Some(tool), &ctx); } }
                if !self.consoles.unfit(&s) { let r = theme::row(ui, &[theme::col("Web console", 1.0)], false, false).on_hover_text("Opens in your browser"); if self.opens(&r) { self.open_console(&s, &ctx); } }
                if let Some(g) = self.shared.get(&s) {
                    let who = format!("Signed on: {}", g.user.to_uppercase());
                    let r = theme::row(ui, &[Col { color: Some(p.dim), ..theme::col(&who, 1.0) }], false, false).on_hover_text("Sign off or use another user");
                    Popup::menu(&r).show(|ui| {
                        ui.set_min_width(220.0);
                        if ui.button("Sign off").on_hover_text("Forgets the password and signs off this system's tabs. Open terminals, SSH sessions and tabs opened as someone else stay.").clicked() { self.leave(Exit::SignOff(s.clone()), &ctx); }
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

    /// Show the manual in whatever this computer opens PDFs with.
    fn manual(&mut self, ctx: &Context) {
        let folder = if self.cfg.temporary { None } else { crate::system::settings_folder() }.unwrap_or_else(|| std::env::temp_dir().join(format!("halyard-{}", std::process::id())));
        let (tx, rx) = std::sync::mpsc::channel();
        self.opening = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let p = folder.join("Halyard manual.pdf");
            let r = crate::system::write_private(&p, MANUAL).and_then(|_| crate::system::open(&p)).map_err(|e| format!("The manual couldn't be opened: {e}. It's saved as {}", p.display()));
            let _ = tx.send(r);
            ctx.request_repaint();
        });
    }
    fn tab_strip(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        let mut close = None;
        let (mut middles, mut drag) = (vec![], None);
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for i in 0..self.tabs.len() {
                let on = i == self.active;
                let live = self.tabs[i].live();
                // Named after the tab, so a drag carries on when it moves.
                let f = ui.scope_builder(UiBuilder::new().scope_id(Id::unique(("tab", self.tabs[i].id))), |ui| Frame::new().fill(if on { p.raised } else { Color32::TRANSPARENT }).corner_radius(6).inner_margin(Margin::symmetric(10, 2)).show(ui, |ui| {
                    let (r, h) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 3.5, if live { self.cfg.dot(self.tabs[i].system()).map_or(p.good, |c| Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)) } else { p.dim });
                    h.on_hover_text(match (&self.tabs[i].view, live) { (View::Terminal(_) | View::Ssh(_), true) => "Connected", (View::Terminal(_) | View::Ssh(_), false) => "Not connected", (_, true) => "Signed on", (_, false) => "Not signed on" });
                    let t = RichText::new(self.tabs[i].label()).color(if on { p.text } else { p.dim });
                    let mut r = ui.add(Button::new(t).frame(false).sense(Sense::click_and_drag()));
                    if let Some(f) = self.tabs[i].full() { r = r.on_hover_text(f); }
                    if r.dragged() { ui.ctx().set_cursor_icon(CursorIcon::Grabbing); drag = r.interact_pointer_pos().map(|at| (i, at.x)); }
                    if r.clicked() || r.drag_started() { self.active = i; self.tabs[i].focus(); }
                    let waiting = matches!(&self.tabs[i].view, View::Sql(q) if q.holding());
                    if waiting { let (r, h) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover()); let long = matches!(&self.tabs[i].view, View::Sql(q) if q.waiting_long()); ui.painter().circle_filled(r.center(), 3.5, if long { p.bad } else { p.accent }); h.on_hover_text(if long { "Uncommitted changes have kept rows locked for over 5 minutes" } else { "Uncommitted changes" }); ui.ctx().request_repaint_after(std::time::Duration::from_secs(20)); }
                    if ui.add(Button::new(RichText::new("×").size(18.0).color(p.dim)).frame(false)).on_hover_text("Close tab").clicked() { close = Some(i); }
                }));
                middles.push(f.response.rect.center().x);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Manual").on_hover_text("Open the manual, a PDF").clicked() { self.manual(ui.ctx()); }
                self.updates.button(ui);
                if let Some(Tab { view: View::Terminal(t), .. }) = self.tabs.get_mut(self.active) { ui.menu_button("Keys", |ui| t.menu(ui)); if t.recording() && primary(ui, "Stop recording").clicked() { t.stop_recording(); } }
                if let Some(Tab { view: View::Ssh(t), .. }) = self.tabs.get_mut(self.active) && t.live() && ui.button("Ports").on_hover_text("Reach a program on the system, such as a web server, from this computer").clicked() { t.show_ports(); }
            });
        });
        // A dragged tab takes the place of each one whose middle it passes.
        if let Some((from, x)) = drag {
            let to = middles.iter().rposition(|m| *m < x).filter(|n| *n > from).or_else(|| middles.iter().position(|m| *m > x).filter(|n| *n < from));
            if let Some(to) = to {
                let on = self.tabs[self.active].id;
                let t = self.tabs.remove(from);
                self.tabs.insert(to, t);
                self.active = self.tabs.iter().position(|t| t.id == on).unwrap_or(to);
                ui.ctx().request_repaint();
            }
        }
        if let Some(i) = close { let id = self.tabs[i].id; self.leave(Exit::Close(id), &ui.ctx().clone()); }
    }

    /// One bar for the whole app; the open tab decides what it says.
    fn status_bar(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        ui.spacing_mut().item_spacing.x = 14.0;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(t) = self.tabs.get_mut(self.active) {
                match &mut t.view { View::Terminal(v) => v.status_right(ui), View::Host(v) => v.status_right(ui), View::Sql(v) => v.status_right(ui), View::Ssh(v) => v.status_right(ui) }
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
                        let system = match &t.view { View::Terminal(v) => v.system.title(), View::Host(v) => v.system.title(), View::Sql(v) => v.system.title(), View::Ssh(v) => v.system.title() }.to_string();
                        theme::status(ui, &system, p.text);
                        match &mut t.view { View::Terminal(v) => v.status_left(ui), View::Host(v) => v.status_left(ui), View::Sql(v) => v.status_left(ui), View::Ssh(v) => v.status_left(ui) }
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
                theme::dim(ui, "Pick a system on the left to open a terminal, SSH, SPOOL files, files, source or SQL.");
            }
        });
    }

    fn editor(&mut self, ctx: &Context) {
        let Some(e) = &mut self.editor else { return };
        let p = palette(ctx);
        let (mut done, mut save, mut remove) = (false, false, false);
        let (ai, folders) = (libraries(&e.ai), crate::host::ifs::folders(&e.folders));
        let port = e.port.trim().parse::<u16>().ok().filter(|n| *n > 0);
        let ssh = if e.ssh.trim().is_empty() { Some(0) } else { e.ssh.trim().parse::<u16>().ok().filter(|n| *n > 0) };
        let valid = !e.draft.host.trim().is_empty() && port.is_some() && ssh.is_some() && e.draft.user.trim().chars().count() <= 10 && e.draft.device.trim().chars().count() <= 10 && ai.is_ok() && folders.is_ok();
        let m = Modal::new(Id::unique("editor")).frame(theme::dialog(ctx)).show(ctx, |ui| {
            ui.set_width(660.0);
            ui.heading(if e.index.is_some() { "System settings" } else { "Add system" });
            ui.add_space(4.0);
            theme::tabs(ui, &mut e.look, &[(false, "Connection"), (true, "Terminal colours")]);
            ui.add_space(8.0);
            ui.allocate_ui_with_layout(vec2(660.0, 450.0), Layout::top_down(Align::Min), |ui| {
                ui.set_min_size(vec2(660.0, 450.0));
                if e.look { let t = if e.draft.theme.is_empty() { self.cfg.theme.clone() } else { e.draft.theme.clone() }; return prefs::own_look(ui, &mut e.draft, &self.cfg.terminal.look, &t); }
                theme::field(ui, "Host", &mut e.draft.host, "Host name or IP address", false);
                theme::field(ui, "Name", &mut e.draft.name, "Optional, shown in the sidebar", false);
                ui.columns(2, |c| {
                    theme::field(&mut c[0], "User", &mut e.draft.user, "Optional", false);
                    theme::field(&mut c[1], "Device name", &mut e.draft.device, "Assigned by the system", false);
                });
                ui.columns(3, |c| {
                    theme::field(&mut c[0], "Terminal port", &mut e.port, "992", false);
                    let usual = System { ssh_port: 0, host: e.draft.host.clone(), ..Default::default() }.ssh().to_string();
                    theme::field(&mut c[2], "SSH port", &mut e.ssh, &usual, false);
                    c[1].spacing_mut().item_spacing.y = 4.0;
                    c[1].label(RichText::new("Terminal characters").small().color(p.dim));
                    c[1].spacing_mut().interact_size.y = 31.0;
                    let now = crate::ebcdic::terminal(&e.draft.keyboard);
                    ComboBox::from_id_salt("keyboard").width(c[1].available_width()).selected_text(now.1).show_ui(&mut c[1], |ui| for (n, name, k) in crate::ebcdic::TERMINALS { let k = if n == 37 { "" } else { k }; ui.selectable_value(&mut e.draft.keyboard, k.into(), name); }).response.on_hover_text("Match the system's own language, or characters such as @, # and [ come out as others");
                });
                if ui.checkbox(&mut e.draft.tls, "Encrypt with TLS").changed() {
                    if e.draft.tls && e.port == "23" { e.port = "992".into(); } else if !e.draft.tls && e.port == "992" { e.port = "23".into(); }
                }
                if !e.draft.tls { ui.label(RichText::new("Without TLS, terminal passwords cross the network in the clear.").small().color(p.bad)); }
                ui.checkbox(&mut e.draft.sign_on, "Sign on to terminals from Halyard").on_hover_text("One sign-on opens terminals along with SPOOL files, Files, Source and SQL. The system decides whether to allow it (QRMTSIGN). Most that don't will show their own sign-on screen, but one set to *REJECT refuses the terminal: turn this off for it.");
                ui.checkbox(&mut e.draft.keep_password, "Keep the password in memory for SSH").on_hover_text("SSH needs the password itself, and Halyard normally keeps only a scrambled form. With this on, one sign-on opens SSH along with the other tabs. It's never saved, and is wiped when you sign off or close Halyard.");
                ui.columns(2, |c| {
                    c[0].checkbox(&mut e.draft.production, "Production system").on_hover_text("Ask before every SQL UPDATE, DELETE, MERGE, ALTER and DROP, and start SQL tabs with Auto-commit off");
                    c[1].checkbox(&mut e.draft.wide, "Allow 27 × 132 screens");
                });
                ui.add_space(4.0);
                if e.draft.production { theme::dim(ui, "AI tools can't use a production system."); } else {
                    ui.columns(2, |c| {
                        theme::field(&mut c[0], "Libraries AI tools may change", &mut e.ai, "None", false);
                        theme::field(&mut c[1], "IFS folders AI tools may use", &mut e.folders, "None, or such as /home/me/app", false);
                    });
                    if let Some(w) = ai.as_ref().err().or(folders.as_ref().err()) { ui.colored_label(p.bad, w); }
                    else if e.ai.trim().is_empty() && e.folders.trim().is_empty() { theme::dim(ui, "With neither, AI tools can't use this system."); }
                }
            });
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
            s.ssh_port = ssh.unwrap_or(0);
            // So does the key of an SSH server, along with its port.
            if e.index.and_then(|i| self.cfg.systems.get(i)).is_some_and(|old| old.host != s.host || old.ssh() != s.ssh()) { s.ssh_key.clear(); }
            (s.ai, s.ai_folders) = (ai.unwrap_or_default(), folders.unwrap_or_default());
            let i = e.index.unwrap_or(self.cfg.systems.len());
            // A trusted certificate and a password level belong to one host only.
            match self.cfg.systems.get(i) { Some(old) if old.host == s.host => s.level = old.level, Some(_) => { s.pin.clear(); s.level = None; } None => {} }
            // Open tabs follow the edit, so Reconnect uses the new settings.
            if let Some(old) = self.cfg.systems.get(i) {
                if !s.keep_password && let Some(g) = self.shared.get(old) { g.secret().forget(); }
                self.shared.edited(old, &s);
                for t in &mut self.tabs {
                    match &mut t.view {
                        View::Terminal(v) if v.system.same_entry(old) => v.system = s.clone(),
                        View::Ssh(v) if v.system.same_entry(old) => v.system = s.clone(),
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
        self.serve(ctx);
        if self.quitting || !ctx.input(|i| i.viewport().close_requested()) || self.sessions(&Exit::Quit).is_empty() && self.held(&Exit::Quit).is_empty() && self.unsaved(&Exit::Quit).is_empty() { return; }
        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        if self.leaving.as_ref().is_none_or(|l| l.chosen.is_none()) { self.leaving = Some(Leaving { exit: Exit::Quit, sessions: self.sessions(&Exit::Quit), chosen: None, discard: false }); }
    }
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) { self.draw(ui); }
}
impl App {
    /// One frame of the whole window.
    pub fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.wear(&ctx);
        theme::set_double(&ctx, self.cfg.double_click);
        // Turned on and off in the editor, and kept here.
        match hosts::no_outline(&ctx) { None => hosts::set_no_outline(&ctx, self.cfg.no_outline), Some(off) if off != self.cfg.no_outline => { self.cfg.no_outline = off; self.save(); } _ => {} }
        let p = palette(&ctx);
        // Take in background results first, so the bar and the view agree.
        for t in &mut self.tabs { match &mut t.view { View::Host(h) => h.poll(), View::Sql(q) => q.poll(), View::Terminal(v) => { v.poll(&ctx); if let Some(g) = self.shared.get(&v.system) { v.offer(&g, &ctx); } } View::Ssh(v) => { v.poll(&ctx); if let Some(g) = self.shared.get(&v.system) { v.offer(&g, &ctx); } } } }
        self.levels();
        self.share();
        for t in &mut self.tabs { if let View::Sql(q) = &mut t.view { q.blocked = self.leaving.is_some(); } }
        Panel::bottom("status").exact_size(32.0).frame(Frame::new().fill(p.side).inner_margin(Margin::symmetric(16, 3))).show(ui, |ui| self.status_bar(ui));
        Panel::left("systems").exact_size(216.0).resizable(false).frame(Frame::new().fill(p.side).inner_margin(16)).show(ui, |ui| self.sidebar(ui));
        if let Some(Err(e)) = self.opening.as_ref().and_then(|o| o.try_recv().ok()) { self.message = Some(e); }
        // Not in the demo or without a window, where nothing should happen unasked.
        self.updates.poll(&ctx, !self.cfg.temporary && !self.cfg.skip_updates);
        Panel::top("tabs").exact_size(46.0).frame(Frame::new().fill(p.bg).inner_margin(Margin::symmetric(10, 6))).show(ui, |ui| self.tab_strip(ui));
        CentralPanel::default().frame(Frame::new().fill(p.bg)).show(ui, |ui| {
            let Some(t) = self.tabs.get_mut(self.active) else { return self.welcome(ui) };
            let (pin, host) = ui.push_id(t.id, |ui| match &mut t.view { View::Terminal(v) => { let look = self.cfg.look(&v.system); (v.show(ui, &self.cfg.terminal, look), v.system.host.clone()) }, View::Host(v) => (v.show(ui), v.system.host.clone()), View::Sql(v) => (v.show(ui), v.system.host.clone()), View::Ssh(v) => { let look = self.cfg.look(&v.system); (v.show(ui, look), v.system.host.clone()) } }).inner;
            if let Some(f) = pin { for s in self.cfg.systems.iter_mut().filter(|s| s.host == host) { s.pin = f.clone(); } self.save(); }
        });
        let recorded: Vec<_> = self.tabs.iter_mut().filter_map(|t| match &mut t.view { View::Terminal(v) => v.recorded.take(), _ => None }).collect();
        for m in recorded {
            let list = &mut self.cfg.terminal.macros;
            match list.iter_mut().find(|x| x.name == m.name) { Some(x) => *x = m, None => list.push(m) }
            list.sort_by_key(|m| m.name.to_lowercase());
            self.save();
        }
        let shell = self.tabs.iter_mut().find_map(|t| match &mut t.view { View::Host(h) => h.shell.take().map(|f| (h.system.clone(), h.gate.private, h.gate.user.trim().to_string(), f)), _ => None });
        if let Some((s, private, user, folder)) = shell {
            // The tab's own copy may be from before the key was trusted.
            let s = self.cfg.systems.iter().find(|x| x.same_entry(&s)).cloned().unwrap_or(s);
            let mut t = SshTab::at(s.clone(), private, &user, folder);
            if let Some(g) = self.shared.get(&s) { t.offer(&g, &ctx); }
            self.add(View::Ssh(Box::new(t)));
        }
        for i in 0..self.tabs.len() {
            let View::Ssh(v) = &mut self.tabs[i].view else { continue };
            let (Some(l), at) = (v.learned.take(), v.system.clone()) else { continue };
            for s in self.cfg.systems.iter_mut() {
                match &l { Learned::Key(k) if s.host.eq_ignore_ascii_case(&at.host) && s.ssh() == at.ssh() => s.ssh_key = k.clone(), Learned::Keep if s.same_entry(&at) => s.keep_password = true, Learned::Ports(v) if s.same_entry(&at) => s.forwards = v.clone(), _ => {} }
            }
            // Its other tabs have the same ports, so none holds on to one that was removed.
            if let Learned::Ports(list) = &l { for (j, t) in self.tabs.iter_mut().enumerate() { if j != i && let View::Ssh(v) = &mut t.view && v.system.same_entry(&at) { v.forward(list); } } }
            self.save();
        }
        self.editor(&ctx);
        self.preferences(&ctx);
        self.updates.dialog(&ctx);
        self.leaving(&ctx);
        self.another(&ctx);
        self.questions(&ctx);
    }
}
/// Library names as typed, apart by blanks or commas.
fn libraries(s: &str) -> Result<Vec<String>, String> {
    let mut v: Vec<String> = vec![];
    for n in s.split(|c: char| c.is_whitespace() || c == ',').filter(|n| !n.is_empty()).map(str::to_uppercase) { if let Some(e) = crate::host::source::bad_name(&n, "library") { return Err(e); } if !v.contains(&n) { v.push(n); } }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::{Cursor, Look}, paint::Offscreen};
    /// The app without a window, on the demo system.
    struct Rig { o: Offscreen, app: App }
    impl Rig {
        fn new() -> Rig { let o = Offscreen::new(vec2(1240.0, 780.0), 1.0); let app = App::new(&o.ctx, true); Rig { o, app } }
        fn step(&mut self, events: Vec<Event>) { let app = &mut self.app; app.serve(&self.o.ctx); self.o.frame(events, |ui| app.draw(ui)); }
        /// Draw until something is true, and once more, as it may have come about after that was drawn.
        fn until(&mut self, what: &str, f: impl Fn(&App) -> bool) {
            for _ in 0..500 { self.step(vec![]); if f(&self.app) { self.step(vec![]); return; } std::thread::sleep(Duration::from_millis(10)); }
            panic!("never happened: {what}");
        }
        fn key(&mut self, key: Key) { for pressed in [true, false] { self.step(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]); } }
        fn right_click(&mut self, text: &str) {
            let pos = self.o.find(text);
            for pressed in [true, false] { self.step(vec![Event::PointerMoved(pos), Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE }]); }
            self.step(vec![]);
        }
        fn click(&mut self, text: &str) {
            // An icon by its name, or else some text.
            let pos = self.o.ctx.data(|d| d.get_temp(icons::place(text))).unwrap_or_else(|| self.o.find(text));
            for pressed in [true, false] { self.step(vec![Event::PointerMoved(pos), Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]); }
            self.step(vec![]);
        }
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
        r.app.cfg.systems[0].dot = Some(0x8040FF);
        r.app.cfg.systems[0].look = Some(Look { colors: "Custom".into(), custom: Some([0, 0x24D830, 0xFFFFFF, 0xFF5050, 0x58F0F0, 0xFFFF00, 0xFF80FF, 0x7890F0]), surface: Some([0, 0x202020, 0xFFFFFF]), cursor: Cursor::Block, ..Default::default() });
        r.step(vec![Event::Text("jim".into())]);
        r.shot("own-look");
        assert_eq!(r.app.themed, "Light");
        let mut p = Prefs::new(Page::Look);
        p.choose(0);
        r.app.prefs = Some(p);
        r.shot("own-look-preferences");
        r.app.prefs = None;
        r.app.edit(Some(0));
        r.shot("system-settings");
        r.app.editor.as_mut().unwrap().look = true;
        r.shot("system-colours");
        // Nothing changes until Save.
        r.app.editor.as_mut().unwrap().draft.dot = Some(0xFF8800);
        r.step(vec![]);
        assert_eq!(r.app.cfg.systems[0].dot, Some(0x8040FF));
        r.click("Save");
        assert!(r.app.editor.is_none());
        assert_eq!((r.app.cfg.systems[0].dot, r.app.cfg.look(&r.app.cfg.systems[0]).colors.as_str()), (Some(0xFF8800), "Custom"));
        // One that never had its own look keeps what it showed, as its own.
        (r.app.cfg.terminal.look.colors, r.app.cfg.systems[0].look) = ("Green".into(), None);
        r.app.edit(Some(0));
        r.step(vec![]);
        r.click("Terminal colours");
        r.click("Save");
        assert_eq!(r.app.cfg.systems[0].look.as_ref().unwrap().colors, "Green");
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
        r.app.launch(&s, Tool::Sql, false, &ctx);
        r.until("SQL signs on", |a| a.tabs[3].live());
        r.app.cfg.systems[0].dot = Some(0x8040FF);
        r.app.launch(&s, Tool::Spool, true, &ctx);
        assert!(!r.app.tabs[4].live());
        r.shot("tab-dots");
        // The other way round, and off again.
        let mut r = Rig::new();
        r.terminal();
        r.until("the system's own screen", |a| text(a, 0).contains("Sign On"));
    }
    fn edits(a: &App) -> Option<&hosts::HostTab> { match &a.tabs[0].view { View::Host(h) if h.editor.is_some() => Some(h), _ => None } }
    impl Rig {
        fn host(&mut self) -> &mut HostTab { match &mut self.app.tabs[0].view { View::Host(h) => h, _ => panic!("not a host tab") } }
        /// Sign on to a tool and open something in its editor.
        fn editing(tool: Tool, path: &str) -> Rig {
            let mut r = Rig::tool(tool);
            r.host().edit(path);
            r.opened();
            r
        }
        fn opened(&mut self) { self.until("opened", |a| edits(a).is_some()); for _ in 0..3 { self.step(vec![]); } }
        fn idle(&mut self) { self.until("an answer", |a| matches!(&a.tabs[0].view, View::Host(h) if !h.waiting())); self.step(vec![]); }
        /// Sign on to a tool.
        fn tool(tool: Tool) -> Rig {
            let mut r = Rig::new();
            r.sign_on(tool);
            r
        }
        /// Type the password in the tab that asks for it.
        fn sign_in(&mut self, tab: usize) {
            for _ in 0..3 { self.step(vec![]); }
            self.step(vec![Event::Text("secret".into())]);
            self.key(Key::Enter);
            self.until("signed on", |a| matches!(&a.tabs[tab].view, View::Sql(t) if t.connected()));
        }
        fn sign_on(&mut self, tool: Tool) {
            let r = self;
            let (s, ctx) = (r.app.cfg.systems[0].clone(), r.o.ctx.clone());
            r.app.launch(&s, tool, false, &ctx);
            for _ in 0..3 { r.step(vec![]); }
            r.step(vec![Event::Text("secret".into())]);
            r.key(Key::Enter);
            r.until("signed on", |a| matches!(&a.tabs[0].view, View::Host(h) if h.connected() && !h.waiting()));
            if tool as u8 == Tool::Source as u8 { r.shot("source-list"); }
        }
        fn save(&mut self) {
            for pressed in [true, false] { self.step(vec![Event::Key { key: Key::S, physical_key: None, pressed, repeat: false, modifiers: Modifiers::COMMAND }]); }
            self.until("finished saving", |a| edits(a).is_some_and(|h| !h.waiting()));
        }
    }
    /// Not a check: tools/build-manual.py runs this to take the manual's pictures.
    #[test]
    #[ignore]
    fn manual_pictures() {
        let mut r = Rig::new();
        r.app.cfg.systems[0].sign_on = true;
        let (s, ctx) = (r.app.cfg.systems[0].clone(), r.o.ctx.clone());
        r.app.add(View::Terminal(Box::new(Terminal::open(s.clone(), &ctx))));
        for _ in 0..3 { r.step(vec![]); }
        r.step(vec![Event::Text("secret".into())]);
        r.key(Key::Enter);
        r.until("the terminal signs on", |a| matches!(&a.tabs[0].view, View::Terminal(t) if t.text().contains("Demo Main Menu")));
        r.step(vec![Event::Text("1".into())]);
        r.key(Key::Enter);
        r.until("the orders show", |a| matches!(&a.tabs[0].view, View::Terminal(t) if t.text().contains("Work with Orders")));
        for t in [Tool::Spool, Tool::Files, Tool::Source, Tool::Sql] { r.app.launch(&s, t, false, &ctx); }
        r.until("everything signs on", |a| a.tabs.iter().all(|t| t.live() && !matches!(&t.view, View::Host(h) if h.waiting())));
        let show = |r: &mut Rig, i: usize| { r.app.active = i; for _ in 0..40 { r.step(vec![]); std::thread::sleep(Duration::from_millis(10)); } };
        show(&mut r, 0);
        r.shot("terminal");
        show(&mut r, 1);
        r.click("ORDERRPT");
        show(&mut r, 1);
        r.shot("spool");
        show(&mut r, 2);
        r.click("demo/");
        show(&mut r, 2);
        r.shot("files");
        show(&mut r, 3);
        if let View::Host(h) = &mut r.app.tabs[3].view { h.edit("DEMOLIB/QRPGLESRC/INVOICE"); }
        show(&mut r, 3);
        r.shot("source");
        show(&mut r, 4);
        r.click("Write SQL here. Separate statements with semicolons.");
        r.step(vec![Event::Text("select * from demolib.orders".into())]);
        r.key(Key::F5);
        show(&mut r, 4);
        r.shot("sql");
    }
    #[test]
    fn the_manual_opens_and_is_up_to_date() {
        use sha2::Digest;
        let sum: String = sha2::Sha256::digest(include_bytes!("../../docs/manual.md")).iter().map(|b| format!("{b:02x}")).collect();
        assert!(MANUAL.starts_with(b"%PDF-") && MANUAL.ends_with(format!("% manual.md {sum}\n").as_bytes()), "run tools/build-manual.py");
        // With nothing open, and beside Keys on a terminal.
        let mut r = Rig::new();
        r.step(vec![]);
        r.click("Manual");
        let p = std::env::temp_dir().join(format!("halyard-{}", std::process::id()));
        // The window may have taken the answer already, and then only a failure leaves a message.
        let said = r.app.opening.as_ref().unwrap().recv_timeout(Duration::from_secs(5));
        assert!(matches!(said, Ok(Ok(())) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected)) && r.app.message.is_none() && r.app.shown.is_none(), "{said:?}");
        assert_eq!(std::fs::read(p.join("Halyard manual.pdf")).unwrap(), MANUAL);
        std::fs::remove_dir_all(p).unwrap();
        r.terminal();
        r.o.find("Manual");
        r.o.find("Keys");
    }
    #[test]
    fn a_newer_version_is_offered() {
        let mut r = Rig::new();
        // The demo never asks by itself.
        r.step(vec![]);
        assert!(r.app.updates.idle());
        r.app.updates.found = Some(crate::update::Release { version: "9.8.7".into(), file: Some(("halyard-9.8.7".into(), "ab".into())) });
        r.terminal();
        r.shot("update-button");
        r.click("9.8.7 is available");
        r.shot("update-dialog");
        r.o.find("Halyard 9.8.7 is available");
        r.click("Close");
        assert!(!r.app.updates.show);
        r.app.updates.arrived("/home/demo/Downloads/halyard_9.8.7_amd64.deb");
        r.shot("update-saved");
        r.o.find("Open folder");
        r.click("Close");
        // The Windows zip has nothing to install.
        r.app.updates.arrived("/home/demo/Downloads/halyard-9.8.7-windows.zip");
        r.shot("update-zip");
        r.o.find(&updates::swap());
        r.click("Close");
        // Its page in Preferences leads to the same dialog, and turning it off takes the button away.
        r.app.prefs = Some(Prefs::new(Page::Updates));
        r.shot("update-preferences");
        r.click("9.8.7 is available");
        assert!(r.app.updates.show && r.app.prefs.is_none());
        r.click("Close");
        r.app.prefs = Some(Prefs::new(Page::Updates));
        r.step(vec![]);
        r.click("Look for new versions");
        assert!(r.app.cfg.skip_updates && r.app.updates.found.is_none());
    }
    #[test]
    fn the_wheel_pages_through_lists() {
        let mut r = Rig::new();
        r.terminal();
        fn t(a: &App) -> &Terminal { match &a.tabs[0].view { View::Terminal(t) => t, _ => panic!("not a terminal") } }
        let turn = |r: &mut Rig, unit: MouseWheelUnit, y: f32, source: MouseWheelSource| r.step(vec![Event::PointerMoved(pos2(700.0, 300.0)), Event::MouseWheel { unit, delta: vec2(0.0, y), phase: TouchPhase::Move, source, modifiers: Modifiers::NONE }]);
        let notch = |r: &mut Rig, y: f32| { r.step(vec![Event::PointerMoved(pos2(700.0, 300.0))]); turn(r, MouseWheelUnit::Line, y, MouseWheelSource::Wheel); };
        let settled = |r: &mut Rig| r.until("an answer", |a| !t(a).screen().locked);
        // Nothing to do with signing on.
        r.until("the sign-on screen", |a| t(a).text().contains("Password"));
        notch(&mut r, -1.0);
        assert!(!t(&r.app).screen().locked);
        r.step(vec![Event::Text("jim".into())]);
        r.key(Key::Enter);
        r.until("the menu", |a| t(a).text().contains("Demo Main Menu"));
        // The menu has no pages. The system says so, and nobody has to press Reset.
        notch(&mut r, -1.0);
        assert!(t(&r.app).screen().locked);
        settled(&mut r);
        assert!(t(&r.app).screen().error.is_none() && r.o.shows("Function key not allowed."));
        // What's typed there isn't sent by a wheel.
        r.step(vec![Event::Text("1".into())]);
        notch(&mut r, -1.0);
        assert!(!t(&r.app).screen().locked);
        r.key(Key::Enter);
        r.until("the orders", |a| t(a).text().contains("10231"));
        // In a list it goes along, as it does with the key. A fast turn is still one page.
        r.step(vec![Event::Text("5".into())]);
        notch(&mut r, -5.0);
        r.until("the second page", |a| t(a).text().contains("10236"));
        notch(&mut r, -1.0);
        assert!(!t(&r.app).screen().locked && t(&r.app).text().contains("Bottom"));
        notch(&mut r, 1.0);
        r.until("the first page", |a| t(a).text().contains("10231"));
        notch(&mut r, 1.0);
        settled(&mut r);
        assert!(t(&r.app).screen().error.is_none() && t(&r.app).text().contains("10231"));
        // A touchpad moves a little at a time, and glides on afterwards.
        turn(&mut r, MouseWheelUnit::Point, -50.0, MouseWheelSource::Momentum);
        turn(&mut r, MouseWheelUnit::Point, -50.0, MouseWheelSource::Trackpad);
        assert!(!t(&r.app).screen().locked);
        turn(&mut r, MouseWheelUnit::Point, -50.0, MouseWheelSource::Trackpad);
        r.until("the second page", |a| t(a).text().contains("10236"));
    }
    #[test]
    fn closing_a_session_in_use_asks() {
        let mut r = Rig::new();
        let ctx = r.o.ctx.clone();
        let close = |r: &mut Rig, i: usize| { let id = r.app.tabs[i].id; r.app.leave(Exit::Close(id), &ctx); for _ in 0..6 { r.step(vec![]); } };
        let sign_on = |r: &mut Rig| {
            r.until("the sign-on screen", |a| matches!(&a.tabs[a.active].view, View::Terminal(t) if t.text().contains("Password")));
            r.step(vec![Event::Text("jim".into())]);
            r.key(Key::Tab);
            r.step(vec![Event::Text("secret".into())]);
            r.key(Key::Enter);
            r.until("the menu", |a| matches!(&a.tabs[a.active].view, View::Terminal(t) if t.text().contains("Demo Main Menu")));
        };
        // Nobody has signed on here yet.
        r.terminal();
        r.until("the sign-on screen", |a| matches!(&a.tabs[0].view, View::Terminal(t) if t.text().contains("Password")));
        close(&mut r, 0);
        assert!(r.app.tabs.is_empty() && r.app.leaving.is_none());
        for _ in 0..2 { r.terminal(); sign_on(&mut r); }
        close(&mut r, 0);
        r.shot("close-session");
        r.click("Go back");
        assert!(r.app.tabs.len() == 2 && r.app.leaving.is_none());
        // Closing Halyard asks once for them all.
        r.app.leave(Exit::Quit, &ctx);
        for _ in 0..6 { r.step(vec![]); }
        r.shot("close-halyard");
        assert_eq!(r.app.leaving.as_ref().unwrap().sessions.len(), 2);
        r.click("Close anyway");
        assert!(r.app.quitting);
        r.app.quitting = false;
        close(&mut r, 0);
        r.click("Close anyway");
        assert_eq!(r.app.tabs.len(), 1);
        r.app.cfg.close_unasked = true;
        close(&mut r, 0);
        assert!(r.app.tabs.is_empty());
    }
    #[test]
    fn custom_colours_begin_with_the_systems_theme() {
        let plum = theme::tube(&theme::named("Plum"), &Look::default());
        let plum = (Some(plum.numbers()), Some(plum.surface()));
        // Its theme, whether it's the usual one or its own and not on show. Colours left over from before don't count.
        for (usual, own, old) in [("Plum", "", None), ("Dark", "Plum", None), ("Dark", "Plum", Some([1; 8]))] {
            let mut r = Rig::new();
            r.app.cfg.theme = usual.into();
            r.app.cfg.systems[0].theme = own.into();
            r.app.cfg.terminal.look.custom = old;
            r.app.edit(Some(0));
            for _ in 0..6 { r.step(vec![]); }
            r.click("Terminal colours");
            r.click("Custom");
            r.shot(&format!("custom-{usual}"));
            let look = |r: &Rig| { let l = r.app.editor.as_ref().unwrap().draft.look.clone().unwrap(); (l.custom, l.surface) };
            assert_eq!(look(&r), plum, "{usual} {own}");
            r.app.editor.as_mut().unwrap().draft.look.as_mut().unwrap().custom = Some([2; 8]);
            r.step(vec![]);
            r.click("Start again from the theme");
            assert_eq!(look(&r), plum);
        }
    }
    #[test]
    fn opening_can_wait_for_a_double_click() {
        let mut r = Rig::new();
        r.step(vec![]);
        r.click("SQL");
        assert_eq!(r.app.tabs.len(), 1);
        r.app.prefs = Some(Prefs::new(Page::Look));
        for _ in 0..6 { r.step(vec![]); }
        r.shot("sidebar-preference");
        r.click("Double-click to open");
        assert!(r.app.cfg.double_click);
        r.app.prefs = None;
        // Long enough after the last click not to make a double one with it.
        let wait = |r: &mut Rig| { std::thread::sleep(Duration::from_millis(700)); r.step(vec![]); };
        for (i, name) in ["5250", "SQL"].into_iter().enumerate() {
            wait(&mut r);
            r.click(name);
            assert_eq!(r.app.tabs.len(), 1 + i, "{name}");
            r.click(name);
            assert_eq!(r.app.tabs.len(), 2 + i, "{name}");
        }
        // The lists too: one click only marks a row.
        let two = |r: &mut Rig, name: &str| {
            wait(r);
            r.click(name);
            assert!(!r.host().waiting() && r.host().marked().is_some(), "{name}");
            r.click(name);
            r.idle();
        };
        let mut r = Rig::tool(Tool::Files);
        r.app.cfg.double_click = true;
        two(&mut r, "demo/");
        assert_eq!(r.host().place(), "/home/demo");
        assert_eq!(r.host().marked(), None);
        wait(&mut r);
        r.click("notes.txt");
        r.shot("marked-file");
        two(&mut r, "notes.txt");
        assert_eq!(r.host().showing(), Some("notes.txt"));
        let mut r = Rig::tool(Tool::Source);
        r.app.cfg.double_click = true;
        two(&mut r, "DEMOLIB");
        two(&mut r, "QRPGLESRC");
        assert_eq!(r.host().place(), "DEMOLIB/QRPGLESRC");
        two(&mut r, "INVOICE");
        assert_eq!(r.app.tabs[0].label(), "INVOICE - Demo");
        let mut r = Rig::tool(Tool::Spool);
        r.app.cfg.double_click = true;
        two(&mut r, "ORDERRPT");
        r.shot("spool-opened-with-two");
        assert!(r.host().reading());
    }
    #[test]
    fn library_sets_choose_what_source_lists() {
        let settle = |r: &mut Rig| for _ in 0..6 { r.step(vec![]); };
        let mut r = Rig::tool(Tool::Source);
        assert_eq!(r.host().working_with(), (None, vec!["DEMOLIB", "QGPL"]));
        // One made from a library in the list.
        r.right_click("QGPL");
        r.click("Add to set");
        settle(&mut r);
        r.click("New set…");
        settle(&mut r);
        r.step(vec![Event::Text("Testing".into())]);
        r.click("QGPL");
        r.key(Key::End);
        r.step(vec![Event::Text(" demotest, gone".into())]);
        r.shot("library-set-dialog");
        r.click("Save");
        r.idle();
        assert_eq!(r.host().working_with(), (Some("Testing"), vec!["DEMOTEST", "GONE", "QGPL"]));
        r.o.find("Not found, or you aren't authorized to it");
        r.shot("library-set");
        r.right_click("GONE");
        r.click("Remove from this set");
        assert_eq!(r.host().working_with().1, ["DEMOTEST", "QGPL"]);
        // Up from a library comes back to the set.
        r.click("DEMOTEST");
        r.idle();
        assert_eq!(r.host().place(), "DEMOTEST");
        r.click("Up");
        r.idle();
        assert_eq!(r.host().working_with(), (Some("Testing"), vec!["DEMOTEST", "QGPL"]));
        r.click("Testing");
        settle(&mut r);
        r.shot("library-set-picker");
        r.click("Library list");
        r.idle();
        assert_eq!(r.host().working_with(), (None, vec!["DEMOLIB", "QGPL"]));
        r.right_click("DEMOLIB");
        r.click("Add to set");
        settle(&mut r);
        r.click("Testing");
        r.click("Library list");
        settle(&mut r);
        r.click("Testing");
        r.idle();
        assert_eq!(r.host().working_with().1, ["DEMOLIB", "DEMOTEST", "QGPL"]);
        r.click("Testing");
        settle(&mut r);
        r.click("Edit this set…");
        settle(&mut r);
        r.click("Delete set");
        r.idle();
        assert_eq!(r.host().working_with(), (None, vec!["DEMOLIB", "QGPL"]));
    }
    #[test]
    fn spool_files_are_searched_inside() {
        // The second suggestion in the search box.
        let look = |r: &mut Rig, text: &str| { r.step(vec![Event::Text(text.into())]); r.step(vec![]); r.key(Key::ArrowDown); r.shot("spool-inside-suggestion"); r.key(Key::Enter); };
        let over = |r: &mut Rig| r.until("the search ends", |a| matches!(&a.tabs[a.active].view, View::Host(h) if !h.waiting() && h.inside().is_some_and(|i| !i.0)));
        let listed = |r: &mut Rig, name: &str| r.host().listed().contains(&name.to_string());
        let mut r = Rig::tool(Tool::Spool);
        r.click("Search SPOOL files");
        // Only on second pages, and one of the three has none. A connection lost on the way is replaced.
        crate::demo::cut(&r.app.cfg.systems[0].ports.unwrap(), 1);
        look(&mut r, "a-00217");
        over(&mut r);
        r.step(vec![]);
        r.shot("spool-inside");
        assert_eq!(r.host().inside().unwrap(), (false, 3, 2, "Found in 2 files, of 3 searched.".into()));
        assert!(listed(&mut r, "ORDERRPT") && listed(&mut r, "INVLIST") && !listed(&mut r, "QPJOBLOG"));
        // It opens at what was found.
        r.click("ORDERRPT");
        r.idle();
        assert_eq!(r.host().found(), (1, Some(0), 1));
        r.shot("spool-inside-open");
        // Without the tag everything is listed again.
        let untag = |r: &mut Rig| { r.o.ctx.memory_mut(|m| m.request_focus(Id::unique("spool-search"))); r.step(vec![]); r.key(Key::Backspace); r.step(vec![]); r.step(vec![]); };
        r.click("Close");
        untag(&mut r);
        assert!(listed(&mut r, "QPJOBLOG") && r.host().inside().is_none());
        // Files that aren't text are left out, and it says so.
        r.host().spool_files()[0].kind = "*AFPDS".into();
        look(&mut r, "a-00217");
        over(&mut r);
        let said = r.host().inside().unwrap().3;
        assert!(said.ends_with("of 3 searched. 1 isn't text, so it was skipped."), "{said}");
        // More files to search wait to be asked for, and many take a yes.
        r.click("Everyone");
        r.idle();
        r.step(vec![]);
        assert_eq!(r.host().inside().unwrap().1, 3);
        r.click("Search 1,501 more");
        r.step(vec![]);
        r.shot("spool-inside-many");
        r.click("Cancel");
        r.step(vec![]);
        assert_eq!(r.host().inside().unwrap().1, 3);
        r.click("Search 1,501 more");
        r.step(vec![]);
        r.click("Search them all");
        r.until("something is found", |a| matches!(&a.tabs[a.active].view, View::Host(h) if h.inside().is_some_and(|i| i.2 > 3)));
        r.shot("spool-inside-going");
        // Stop keeps what was found.
        r.click("Stop searching");
        over(&mut r);
        r.step(vec![]);
        let (_, done, found, said) = r.host().inside().unwrap();
        assert!(done < 1504 && found > 3 && said.starts_with("Stopped after"), "{said}");
        assert_eq!(r.host().listed().len(), found);
        r.shot("spool-inside-stopped");
        // Turned down the first time, there's nothing to keep.
        untag(&mut r);
        look(&mut r, "a-00217");
        r.step(vec![]);
        r.click("Cancel");
        r.step(vec![]);
        assert!(r.host().inside().is_none() && r.host().listed().len() == 1504);
    }
    #[test]
    fn the_system_searches_spool_files_if_it_can() {
        let look = |r: &mut Rig, text: &str| { r.step(vec![Event::Text(text.into())]); r.step(vec![]); r.key(Key::ArrowDown); r.key(Key::Enter); };
        let over = |r: &mut Rig| r.until("the search ends", |a| matches!(&a.tabs[a.active].view, View::Host(h) if !h.waiting() && h.inside().is_some_and(|i| !i.0)));
        let untag = |r: &mut Rig| { r.o.ctx.memory_mut(|m| m.request_focus(Id::unique("spool-search"))); r.step(vec![]); r.key(Key::Backspace); r.step(vec![]); r.step(vec![]); };
        let mut r = Rig::tool(Tool::Spool);
        let ports = r.app.cfg.systems[0].ports.unwrap();
        crate::demo::searches(&ports);
        r.click("Search SPOOL files");
        look(&mut r, "a-00217");
        over(&mut r);
        // The service can't read one of the three, which is fetched instead.
        assert_eq!(r.host().inside().unwrap(), (false, 3, 2, "Found in 2 files, of 3 searched.".into()));
        assert_eq!((r.host().listed(), crate::demo::searched(&ports)), (vec!["ORDERRPT".to_string(), "INVLIST".into()], 2));
        // Letters that differ between code pages are looked for here.
        r.step(vec![]);
        untag(&mut r);
        look(&mut r, "a-00217é");
        over(&mut r);
        assert_eq!((r.host().inside().unwrap().2, crate::demo::searched(&ports)), (0, 2));
        // A lost connection leaves the rest to be fetched.
        r.step(vec![]);
        untag(&mut r);
        crate::demo::cut(&ports, 1);
        look(&mut r, "a-00217");
        over(&mut r);
        assert_eq!(r.host().inside().unwrap(), (false, 3, 2, "Found in 2 files, of 3 searched.".into()));
        // Many are searched a few at a time, and can be stopped.
        r.step(vec![]);
        r.click("Everyone");
        r.idle();
        r.step(vec![]);
        r.click("Search 1,501 more");
        r.step(vec![]);
        r.click("Search them all");
        r.until("something is found", |a| matches!(&a.tabs[a.active].view, View::Host(h) if h.inside().is_some_and(|i| i.2 > 3)));
        r.click("Stop searching");
        over(&mut r);
        r.step(vec![]);
        let (_, done, found, said) = r.host().inside().unwrap();
        assert!(done < 1504 && found > 3 && said.starts_with("Stopped after") && crate::demo::searched(&ports) > 2, "{said}");
    }
    #[test]
    fn find_goes_through_every_page_of_a_spool_file() {
        let mut r = Rig::tool(Tool::Spool);
        r.click("ORDERRPT");
        r.idle();
        r.step(vec![Event::Key { key: Key::F, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND }]);
        r.step(vec![Event::Text("demo company".into())]);
        r.step(vec![]);
        r.shot("spool-find");
        assert_eq!(r.host().found(), (3, Some(0), 0));
        r.key(Key::Enter);
        assert_eq!(r.host().found(), (3, Some(1), 1));
        r.key(Key::F3);
        r.key(Key::F3);
        assert_eq!(r.host().found(), (3, Some(0), 0));
        r.click("Previous match");
        assert_eq!(r.host().found(), (3, Some(2), 2));
        // Another file is searched for the same words, from its first page.
        r.click("INVLIST");
        r.idle();
        assert_eq!(r.host().found(), (2, None, 0));
        r.o.find("2 matches");
        // The last line of a page is scrolled to.
        r.click("demo company");
        r.step(vec![Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND }]);
        r.step(vec![Event::Text("A-00217".into())]);
        r.step(vec![]);
        assert_eq!(r.host().found(), (1, Some(0), 1));
        r.shot("spool-find-last-line");
        // In a short window it's below the edge until scrolled to; only lines in view are drawn.
        r.o.size.y = 420.0;
        let line = format!(" {}", format!("A-{:05}   Sample part {:<14}  {:>9}  {:>9}.00", 217, 217, 217 * 7 % 97, 217 * 13 % 890));
        r.click("Previous");
        r.key(Key::F3);
        r.step(vec![]);
        r.shot("spool-find-scrolled");
        r.o.find(&line);
        r.click("A-00217");
        r.step(vec![Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND }]);
        r.step(vec![Event::Text("x".into())]);
        r.step(vec![]);
        r.o.find("Not found");
    }
    #[test]
    fn recent_members_and_files_open_again() {
        let mut r = Rig::editing(Tool::Source, "DEMOLIB/QRPGLESRC/INVOICE");
        assert_eq!((r.app.tabs[0].label().as_str(), r.app.tabs[0].full().as_deref()), ("INVOICE - Demo", Some("DEMOLIB/QRPGLESRC(INVOICE)")));
        r.shot("tab-title");
        r.click("Close");
        r.idle();
        assert_eq!(r.app.tabs[0].label(), "Demo source");
        r.click("Recent");
        r.shot("recent-members");
        r.click("INVOICEDEMOLIB/QRPGLESRC");
        r.opened();
        r.click("Close");
        r.idle();
        r.click("Recent");
        r.click("QRPGLESRCDEMOLIB");
        r.idle();
        assert_eq!(r.host().place(), "DEMOLIB/QRPGLESRC");

        let mut r = Rig::tool(Tool::Files);
        r.click("demo/");
        r.idle();
        r.click("exports/");
        r.idle();
        // Only passed through on the way to exports.
        assert_eq!(r.host().recents(), (vec![], vec!["/home/demo/exports".to_string()]));
        r.click("Up");
        r.idle();
        r.click("notes.txt");
        r.idle();
        r.click("Up");
        r.idle();
        assert_eq!(r.host().recents(), (vec!["/home/demo/notes.txt".into()], vec!["/home/demo".into(), "/home/demo/exports".into()]));
        r.click("Recent");
        r.shot("recent-files");
        r.click("notes.txt/home/demo");
        r.until("the file shows", |a| matches!(&a.tabs[0].view, View::Host(h) if h.showing() == Some("notes.txt") && !h.waiting()));
        assert_eq!(r.host().place(), "/home/demo");
        r.click("Recent");
        r.click("exports/home/demo");
        r.idle();
        assert_eq!(r.host().place(), "/home/demo/exports");
        // One that has gone says so.
        r.host().forget_file("/home/demo/gone.txt");
        r.click("Recent");
        r.click("gone.txt/home/demo");
        r.idle();
        r.o.find("gone.txt isn't in this folder any more");
        r.click("Recent");
        r.click("Clear");
        assert_eq!(r.host().recents(), (vec![], vec![]));
        r.click("Recent");
        r.o.find("Nothing yet. What you open here is listed for next time.");
    }
    #[test]
    fn tabs_can_be_dragged_into_order() {
        let mut r = Rig::new();
        let (s, ctx) = (r.app.cfg.systems[0].clone(), r.o.ctx.clone());
        for t in [Tool::Files, Tool::Source, Tool::Sql] { r.app.launch(&s, t, false, &ctx); }
        for _ in 0..3 { r.step(vec![]); }
        let names = |r: &Rig| r.app.tabs.iter().map(|t| t.label()).collect::<Vec<_>>();
        assert_eq!(names(&r), ["Demo files", "Demo source", "Demo SQL"]);
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let drag = |r: &mut Rig, name: &str, onto: &str, by: f32| {
            let (from, to) = (r.o.find(name), r.o.find(onto) + vec2(by, 0.0));
            r.step(vec![Event::PointerMoved(from), button(from, true)]);
            for n in 1..=12 { r.step(vec![Event::PointerMoved(from.lerp(to, n as f32 / 12.0))]); }
            r.shot("tab-drag");
            r.step(vec![button(to, false)]);
            r.step(vec![]);
        };
        drag(&mut r, "Demo files", "Demo SQL", 30.0);
        assert_eq!((names(&r), r.app.active), (["Demo source", "Demo SQL", "Demo files"].map(String::from).to_vec(), 2));
        drag(&mut r, "Demo SQL", "Demo source", -30.0);
        assert_eq!((names(&r), r.app.active), (["Demo SQL", "Demo source", "Demo files"].map(String::from).to_vec(), 0));
        // A click still only picks one.
        r.click("Demo files");
        assert_eq!((names(&r)[0].as_str(), r.app.active), ("Demo SQL", 2));
    }
    #[test]
    fn the_sql_editor_shares_them() {
        let mut r = Rig::new();
        let (s, ctx) = (r.app.cfg.systems[0].clone(), r.o.ctx.clone());
        r.app.launch(&s, Tool::Sql, false, &ctx);
        for _ in 0..3 { r.step(vec![]); }
        r.step(vec![Event::Text("secret".into())]);
        r.key(Key::Enter);
        r.until("SQL signs on", |a| a.tabs[0].live());
        for _ in 0..3 { r.step(vec![]); }
        r.step(vec![Event::Text("select * from orders".into())]);
        for key in [Key::Slash, Key::D] { r.step(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND }]); r.step(vec![]); }
        r.click("Find");
        r.shot("sql-icons");
        let View::Sql(q) = &r.app.tabs[0].view else { panic!() };
        assert_eq!(q.text(), "-- select * from orders\n-- select * from orders");
    }
    #[test]
    fn the_editor_has_the_usual_shortcuts() {
        let mut r = Rig::editing(Tool::Source, "DEMOLIB/QRPGLESRC/INVOICE");
        fn text(r: &mut Rig) -> String { r.host().editor.as_mut().unwrap().text().clone() }
        let press = |r: &mut Rig, modifiers, key| { for pressed in [true, false] { r.step(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]); } r.step(vec![]); };
        const CTRL: Modifiers = Modifiers::COMMAND;
        let was = text(&mut r);
        // Lines, then back to the start.
        press(&mut r, CTRL, Key::D);
        assert_eq!(text(&mut r), format!("**free\n{was}"));
        press(&mut r, CTRL | Modifiers::SHIFT, Key::K);
        assert_eq!(text(&mut r), was);
        press(&mut r, CTRL, Key::Z);
        press(&mut r, CTRL, Key::Z);
        assert_eq!(text(&mut r), was);
        press(&mut r, CTRL, Key::Slash);
        assert!(text(&mut r).starts_with("// **free\n"));
        press(&mut r, CTRL, Key::Z);
        assert_eq!(text(&mut r), was);
        // Go to a line, and indent it.
        press(&mut r, CTRL, Key::G);
        r.step(vec![Event::Text("5".into())]);
        press(&mut r, Modifiers::NONE, Key::Enter);
        r.step(vec![]);
        assert_eq!(r.host().editor.as_ref().unwrap().place(), (5, 1));
        press(&mut r, Modifiers::NONE, Key::Tab);
        assert!(text(&mut r).contains("\n    dcl-s total"));
        press(&mut r, Modifiers::NONE, Key::Enter);
        assert!(text(&mut r).contains("\n    \n    dcl-s total"));
        press(&mut r, CTRL, Key::Z);
        press(&mut r, CTRL, Key::Z);
        assert_eq!(text(&mut r), was);
        // Find goes round, and Enter in it never types into the text.
        press(&mut r, CTRL, Key::H);
        r.step(vec![Event::Text("ORDERS".into())]);
        press(&mut r, Modifiers::NONE, Key::Enter);
        press(&mut r, Modifiers::NONE, Key::Enter);
        press(&mut r, Modifiers::NONE, Key::F3);
        press(&mut r, Modifiers::SHIFT, Key::F3);
        r.shot("editor-find");
        assert_eq!(text(&mut r), was);
        r.o.find("3 of 5");
        assert_eq!(r.host().editor.as_ref().unwrap().place().0, 8);
        r.click("Replace with");
        r.step(vec![Event::Text("invoices".into())]);
        r.click("Replace all");
        assert_eq!(text(&mut r), was.replace("orders", "invoices"));
        r.click("Keyboard shortcuts");
        r.shot("editor-shortcuts");
        press(&mut r, Modifiers::NONE, Key::Escape);
        // Closing asks first.
        press(&mut r, CTRL, Key::W);
        assert!(r.host().editor.as_ref().unwrap().asks());
    }
    #[test]
    fn new_files_and_members_open_in_the_editor() {
        let mut r = Rig::tool(Tool::Files);
        r.click("New file");
        r.step(vec![Event::Text("fresh.py".into())]);
        r.shot("new-file");
        r.click("Create");
        r.opened();
        assert_eq!(r.host().unsaved(), None);
        let python = "# Grüße\nimport os\n\ndef total(rows):\n    \"\"\"Add them up.\"\"\"\n    return sum(r['amount'] for r in rows) + 10\n";
        r.step(vec![Event::Text(python.into())]);
        r.save();
        assert!(r.host().unsaved().is_none() && r.host().editor.as_ref().unwrap().wrong().is_none());
        r.click("Close");
        r.idle();
        // It's in the list now, and making it again leaves it alone.
        r.o.find("fresh.py");
        r.click("New file");
        r.step(vec![Event::Text("fresh.py".into())]);
        r.click("Create");
        r.idle();
        r.shot("new-file-exists");
        assert!(edits(&r.app).is_none());
        let there = format!("{}/fresh.py", r.host().place());
        r.host().edit(&there);
        r.opened();
        assert_eq!(r.host().editor.as_mut().unwrap().text(), python);
        r.shot("python");

        let mut r = Rig::tool(Tool::Source);
        r.click("DEMOLIB");
        r.idle();
        r.click("New source file");
        r.step(vec![Event::Text("haltest".into())]);
        r.shot("new-source-file");
        r.click("Create");
        r.idle();
        assert_eq!(r.host().place(), "DEMOLIB/HALTEST");
        r.click("New member");
        r.step(vec![Event::Text("hello".into())]);
        r.key(Key::Tab);
        r.step(vec![Event::Text("rpgle".into())]);
        r.shot("new-member");
        r.click("Create");
        r.opened();
        r.step(vec![Event::Text("**free\n// Greets\ndcl-s name char(20) inz('Halyard');\ndsply ('Hello from ' + %trim(name));\n*inlr = *on;".into())]);
        r.save();
        assert_eq!(r.host().editor.as_ref().unwrap().wrong(), None);
        r.shot("new-member-saved");
        r.click("Close");
        r.idle();
        r.click("New member");
        r.step(vec![Event::Text("hello".into())]);
        r.step(vec![]);
        r.o.find("HELLO is already here");
    }
    #[test]
    fn a_member_compiles_and_shows_its_errors() {
        let settle = |r: &mut Rig| for _ in 0..6 { r.step(vec![]); };
        let said = |r: &mut Rig| r.host().editor.as_ref().unwrap().said();
        let mut r = Rig::tool(Tool::Source);
        r.click("DEMOLIB");
        r.idle();
        r.click("QRPGLESRC");
        r.idle();
        r.click("New member");
        r.step(vec![Event::Text("cmptest".into())]);
        r.click("Create");
        r.opened();
        r.step(vec![Event::Text("**free\ndcl-f orders usage(*input);\n  total = 1\n*inlr = *on;".into())]);
        // Not saved yet, so that comes first.
        r.click("Compile");
        settle(&mut r);
        r.shot("compile-dialog");
        r.o.find("Save and compile");
        r.click("Save and compile");
        r.until("compiled", |a| edits(a).is_some_and(|h| h.editor.as_ref().unwrap().said().is_some() && !h.waiting()));
        settle(&mut r);
        r.shot("compile-errors");
        assert_eq!((said(&mut r), r.host().unsaved()), (Some((false, [1, 0, 1])), None));
        // Clicking an error goes there.
        r.click("DEM0001");
        r.step(vec![]);
        assert_eq!(r.host().editor.as_ref().unwrap().place(), (3, 11));
        r.click("Show 1 note");
        r.step(vec![]);
        r.o.find("DEM0002");
        *r.host().editor.as_mut().unwrap().text() = "**free\n*inlr = *on;".into();
        r.click("Compile");
        settle(&mut r);
        r.click("Save and compile");
        r.until("compiled", |a| edits(a).is_some_and(|h| h.editor.as_ref().unwrap().said().is_some_and(|s| s.0) && !h.waiting()));
        settle(&mut r);
        r.shot("compiled");
        // Now there's a program to replace, which is asked once.
        let again = |r: &mut Rig| { r.click("Compile"); settle(r); r.key(Key::Enter); r.idle(); settle(r); };
        again(&mut r);
        assert!(r.host().editor.as_ref().unwrap().compile_asks() && said(&mut r).is_none());
        r.shot("compile-replace");
        r.click("Go back");
        assert!(!r.host().editor.as_ref().unwrap().compile_asks());
        again(&mut r);
        r.click("Replace it");
        r.idle();
        assert_eq!(said(&mut r), Some((true, [0, 0, 0])));
        again(&mut r);
        assert_eq!((said(&mut r), r.host().editor.as_ref().unwrap().compile_asks()), (Some((true, [0, 0, 0])), false));
        // A production system asks every time.
        r.host().system.production = true;
        again(&mut r);
        assert!(r.host().editor.as_ref().unwrap().compile_asks());
        r.shot("compile-replace-production");
        r.click("Go back");
        r.click("Close");
        r.idle();
        // From the list, the member opens with the question ready.
        r.right_click("CMPTEST");
        r.click("Compile…");
        r.opened();
        assert!(r.host().editor.as_ref().unwrap().compile_asks());
    }
    #[test]
    fn a_compile_looks_in_the_list_you_pick() {
        let settle = |r: &mut Rig| for _ in 0..6 { r.step(vec![]); };
        let uses = |r: &mut Rig| r.host().editor.as_ref().unwrap().compile_uses().map(String::from);
        let mut r = Rig::editing(Tool::Source, "DEMOLIB/QRPGLESRC/ORDERS");
        // Its type is known from the list, which this skipped.
        r.click("Close");
        r.idle();
        r.click("DEMOLIB");
        r.idle();
        r.click("QRPGLESRC");
        r.idle();
        r.right_click("ORDERS");
        r.click("Compile…");
        r.opened();
        settle(&mut r);
        r.o.find("Looks in DEMOLIB, then in your own library list. Only this compile's job is affected.");
        r.click("Your library list");
        settle(&mut r);
        r.click("New set…");
        settle(&mut r);
        r.step(vec![Event::Text("Orders app".into())]);
        r.key(Key::Tab);
        r.step(vec![Event::Text("qgpl demolib gone".into())]);
        r.shot("compile-new-set");
        // By its text, as the editor has a button of that name.
        let pos = r.o.find("Save");
        for pressed in [true, false] { r.step(vec![Event::PointerMoved(pos), Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]); }
        settle(&mut r);
        // Back in the compile, with the new set picked and its order kept.
        assert_eq!(uses(&mut r).as_deref(), Some("Orders app"));
        r.o.find("Looks in QGPL, DEMOLIB, GONE, then in your own library list. Only this compile's job is affected.");
        r.shot("compile-list");
        r.key(Key::Enter);
        r.idle();
        // A library that isn't there stops it before anything is made.
        assert!(r.host().editor.as_ref().unwrap().wrong().unwrap().starts_with("Nothing was run: library GONE can't be used."));
        assert_eq!(r.host().editor.as_ref().unwrap().said(), None);
        // The choice is kept for the next member, and Source still lists what it did.
        r.click("Close");
        r.idle();
        assert_eq!(r.host().working_with().0, None);
        assert_eq!(r.host().place(), "DEMOLIB/QRPGLESRC");
        r.right_click("INVOICE");
        r.click("Compile…");
        r.opened();
        settle(&mut r);
        assert_eq!(uses(&mut r).as_deref(), Some("Orders app"));
        r.click("Orders app");
        settle(&mut r);
        r.shot("compile-list-picker");
        r.click("Your library list");
        settle(&mut r);
        assert_eq!(uses(&mut r), None);
    }
    #[test]
    fn an_outline_goes_to_what_it_lists() {
        let mut r = Rig::editing(Tool::Source, "DEMOLIB/QRPGLESRC/INVOICE");
        let more = "dcl-c MAX 99;\ndcl-ds customer qualified;\n  name char(40);\nend-ds;\ndcl-pr sendMail extpgm('SENDMAIL');\nend-pr;\n".to_string() + &"\n// More of the program\n".repeat(60) + "\ndcl-proc showTotal;\n  dcl-s shown ind;\n  begsr tidy;\n  endsr;\nend-proc;\n";
        r.host().editor.as_mut().unwrap().text().push_str(&format!("\n{more}"));
        for _ in 0..4 { r.step(vec![]); }
        r.click("showTotal");
        for _ in 0..4 { r.step(vec![]); }
        r.shot("outline");
        let e = r.host().editor.as_mut().unwrap();
        let line = e.text().lines().position(|l| l == "dcl-proc showTotal;").unwrap() + 1;
        assert_eq!(e.place(), (line, 1));
        // Typing goes on in the text, and the outline follows it.
        r.step(vec![Event::Text("dcl-s newOne ind;".into())]);
        r.step(vec![]);
        r.o.find("newOne");
        r.click("Outline");
        assert!(r.app.cfg.no_outline);
        r.shot("outline-hidden");
        r.click("Outline");
        assert!(!r.app.cfg.no_outline);
        assert!(r.host().editor.as_ref().unwrap().unsaved());
        // DDS has one of its own.
        r.host().editor.as_mut().unwrap().retype("DSPF");
        let row = |kind: &str, name: &str, more: &str| format!("     A          {kind} {name:<26}{more}\n");
        *r.host().editor.as_mut().unwrap().text() = row("R", "CONTACTSFL", "SFL") + &row(" ", "OPT            1A  B  7  3", "") + &row("R", "CONTACTCTL", "SFLCTL(CONTACTSFL)") + &row(" ", "SEARCH        20A  B  4 12", "");
        r.step(vec![]);
        r.click("CONTACTCTL");
        r.shot("outline-dds");
        assert_eq!(r.host().editor.as_ref().unwrap().place(), (3, 1));
    }
    #[test]
    fn source_has_a_right_click_menu() {
        let mut r = Rig::tool(Tool::Source);
        r.click("DEMOLIB");
        r.idle();
        r.click("QRPGLESRC");
        r.idle();
        let to = std::env::temp_dir().join(format!("halyard-{}-invoice.rpgle", std::process::id()));
        r.host().save_source("INVOICE", to.clone());
        r.idle();
        let saved = std::fs::read_to_string(&to).unwrap();
        std::fs::remove_file(&to).unwrap();
        assert!(saved.starts_with("**free\nctl-opt") && saved.ends_with("*inlr = *on;\n"), "{saved}");
        r.click("Up");
        r.idle();
        // A file and member of its own, as the tests share the demo system.
        r.click("New source file");
        r.step(vec![Event::Text("menus".into())]);
        r.click("Create");
        r.idle();
        r.click("New member");
        r.step(vec![Event::Text("first".into())]);
        r.click("Create");
        r.opened();
        r.click("Close");
        r.idle();
        r.right_click("FIRST");
        r.shot("source-menu");
        r.click("Change text or type…");
        let all = |r: &mut Rig, s: &str| { r.step(vec![Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND }]); r.step(vec![Event::Text(s.into())]); };
        all(&mut r, "Jim's (first) one");
        r.key(Key::Tab);
        all(&mut r, "clle");
        r.shot("source-text");
        r.key(Key::Enter);
        r.idle();
        r.o.find("Changed FIRST");
        r.o.find("Jim's (first) one");
        r.o.find("CLLE");
        r.right_click("FIRST");
        r.click("Rename…");
        if let Some(n) = r.host().renaming_to() { *n = "second".into(); }
        r.step(vec![]);
        r.shot("source-rename");
        r.click("Rename");
        r.idle();
        r.o.find("Renamed FIRST to SECOND");
        // A file with members stays.
        r.click("Up");
        r.idle();
        r.right_click("MENUS");
        r.shot("source-file-menu");
        r.click("Change text…");
        all(&mut r, "Added later");
        r.shot("source-file-text");
        r.click("Change");
        r.idle();
        r.o.find("Added later");
        r.right_click("MENUS");
        r.click("Delete…");
        r.click("Delete source file");
        r.idle();
        r.o.find("MENUS wasn't deleted: it still has 1 member");
        r.right_click("MENUS");
        r.click("Open");
        r.idle();
        r.right_click("SECOND");
        r.click("Delete…");
        r.shot("source-delete");
        r.click("Delete member");
        r.idle();
        r.o.find("Deleted SECOND");
        r.click("Up");
        r.idle();
        r.right_click("MENUS");
        r.click("Delete…");
        r.click("Delete source file");
        r.idle();
        r.o.find("Deleted MENUS");
        assert!(!r.host().lists("MENUS"));
    }
    #[test]
    fn files_are_edited_in_place() {
        let mut r = Rig::editing(Tool::Files, "/home/demo/notes.txt");
        r.step(vec![Event::Text("Hello ".into())]);
        assert!(r.host().unsaved().is_some());
        r.shot("edit-file");
        // Closing the tab asks first.
        let ctx = r.o.ctx.clone();
        let id = r.app.tabs[0].id;
        r.app.leave(Exit::Close(id), &ctx);
        r.step(vec![]);
        assert!(r.app.leaving.is_some() && r.app.tabs.len() == 1);
        r.app.leaving = None;
        r.save();
        assert!(r.host().unsaved().is_none() && r.host().editor.as_ref().unwrap().wrong().is_none());
        // Saved for good, and nothing that can't be opened gets through.
        r.host().editor = None;
        r.host().edit("/home/demo/notes.txt");
        r.until("opened again", |a| edits(a).is_some());
        assert!(r.host().editor.as_mut().unwrap().text().starts_with("Hello Demo notes\n"));
    }
    #[test]
    fn members_are_edited_in_place() {
        let mut r = Rig::editing(Tool::Source, "DEMOLIB/QRPGLESRC/ORDERS");
        let was = r.host().editor.as_mut().unwrap().text().clone();
        r.step(vec![Event::Text("// it's new".into())]);
        r.key(Key::Enter);
        r.shot("edit-member");
        r.save();
        assert_eq!((r.host().unsaved(), r.host().editor.as_ref().unwrap().wrong()), (None, None));
        r.host().edit("demolib/qrpglesrc/orders");
        r.until("opened again", |a| edits(a).is_some_and(|h| !h.waiting()));
        assert_eq!(*r.host().editor.as_mut().unwrap().text(), format!("// it's new\n{was}"));
        // Too long a line is refused, and nothing is lost.
        r.host().editor.as_mut().unwrap().text().push_str(&"x".repeat(90));
        r.save();
        assert!(r.host().editor.as_ref().unwrap().wrong().unwrap().contains("characters long") && r.host().unsaved().is_some());
    }
    #[test]
    fn tools_connect_again_after_a_restart() {
        for (tool, name) in [(Tool::Spool, "spool"), (Tool::Files, "files"), (Tool::Source, "source")] {
            let mut r = Rig::tool(tool);
            let ports = r.app.cfg.systems[0].ports.unwrap();
            // Closed while nothing was going on, and then just as something was asked.
            assert!(crate::demo::restart(&ports) > 0);
            r.click("Refresh"); r.idle();
            assert_eq!(r.host().trouble(), None, "{name}");
            crate::demo::cut(&ports, 1);
            r.click("Refresh"); r.idle();
            assert_eq!(r.host().trouble(), None, "{name}");
            // It isn't back yet, so there's a button for when it is.
            crate::demo::cut(&ports, 2);
            r.click("Refresh"); r.idle();
            let (e, lost) = r.host().trouble().map(|(e, l)| (e.to_string(), l)).unwrap();
            assert!(lost && e.contains("The system closed the connection") && !e.contains("whether this worked"), "{name}: {e}");
            r.shot(&format!("reconnect-{name}"));
            r.click("Reconnect"); r.idle(); r.idle();
            assert_eq!(r.host().trouble(), None, "{name}");
            // A list of SPOOL files says so by filling up
            if name != "spool" { r.o.find("Connected again"); }
        }
    }
    #[test]
    fn edits_survive_a_restart() {
        crate::demo::lasting("/home/demo/ai-restart.txt", "QRESTART/SAVED");
        for (tool, path) in [(Tool::Files, "/home/demo/ai-restart.txt"), (Tool::Source, "DEMOLIB/QRESTART/SAVED")] {
            let mut r = Rig::editing(tool, path);
            let ports = r.app.cfg.systems[0].ports.unwrap();
            r.step(vec![Event::Text("a".into())]);
            crate::demo::restart(&ports);
            r.save();
            assert_eq!((r.host().unsaved(), r.host().editor.as_ref().unwrap().wrong()), (None, None), "{path}");
            // Cut off during a save, it isn't sent again by itself. Saving again does.
            r.host().editor.as_mut().unwrap().text().push('b');
            crate::demo::cut(&ports, 1);
            r.save();
            let h = r.host();
            let e = h.editor.as_ref().unwrap().wrong().unwrap_or_else(|| panic!("{path}: {:?} {}", h.unsaved(), h.editor.as_ref().unwrap().asks())).to_string();
            assert!(e.contains("The system closed the connection") && r.host().unsaved().is_some(), "{path}: {e}");
            r.save();
            assert_eq!((r.host().unsaved(), r.host().editor.as_ref().unwrap().wrong()), (None, None), "{path}");
        }
    }
    #[test]
    fn an_ai_tool_connects_again_after_a_restart() {
        use serde_json::json;
        let port = crate::demo::free();
        let mut r = Rig::new();
        r.app.cfg.api = config::Api { ai: true, port, ai_token: "fedcba9876543210".into(), ..Default::default() };
        r.app.cfg.systems[0].ai = vec!["DEMOLIB".into()];
        r.sign_on(Tool::Source);
        let ports = r.app.cfg.systems[0].ports.unwrap();
        for _ in 0..2 {
            let h = call(&mut r, port, "list_source", json!({ "system": "Demo", "place": "DEMOLIB/QRPGLESRC" }));
            let (ok, t) = answer(&mut r, h);
            assert!(ok && t.contains("ORDERS"), "{t}");
            assert!(crate::demo::restart(&ports) > 0);
        }
    }
    #[test]
    fn members_in_use_or_changed_are_safe() {
        let mut r = Rig::editing(Tool::Source, "DEMOLIB/QRPGLESRC/LOCKED");
        r.step(vec![Event::Text("x".into())]);
        r.save();
        assert!(r.host().editor.as_ref().unwrap().wrong().unwrap().starts_with("Nothing was saved, and the member is as it was."));
        let (mut a, mut b) = (Rig::editing(Tool::Source, "DEMOLIB/QRPGLESRC/TEAMWORK"), Rig::editing(Tool::Source, "DEMOLIB/QRPGLESRC/TEAMWORK"));
        for (r, t) in [(&mut a, "A"), (&mut b, "B")] { r.step(vec![Event::Text(t.into())]); r.save(); }
        assert!(a.host().unsaved().is_none() && b.host().unsaved().is_some() && b.host().editor.as_ref().unwrap().asks());
        b.shot("edit-conflict");
    }
    /// Send an AI tool's call, and keep the app going until it answers or `done`.
    fn call(r: &mut Rig, port: u16, name: &str, args: serde_json::Value) -> std::thread::JoinHandle<(bool, String)> {
        use std::io::{Read, Write};
        let body = serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } }).to_string();
        let text = format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer fedcba9876543210\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        r.step(vec![]);
        std::thread::spawn(move || {
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(text.as_bytes()).unwrap();
            let mut o = String::new();
            s.read_to_string(&mut o).unwrap();
            let v: serde_json::Value = serde_json::from_str(&o[o.find("\r\n\r\n").unwrap()..]).unwrap();
            let c = &v["result"]["content"][0];
            (v["result"]["isError"] == false, c["text"].as_str().or(c["mimeType"].as_str()).unwrap().to_string())
        })
    }
    fn answer(r: &mut Rig, h: std::thread::JoinHandle<(bool, String)>) -> (bool, String) {
        let until = Instant::now() + Duration::from_secs(20);
        while !h.is_finished() && Instant::now() < until { r.step(vec![]); std::thread::sleep(Duration::from_millis(5)); }
        assert!(h.is_finished(), "no answer");
        h.join().unwrap()
    }
    #[test]
    fn an_ai_tool_writes_and_compiles() {
        use serde_json::json;
        let port = crate::demo::free();
        let mut r = Rig::new();
        r.app.cfg.api = config::Api { ai: true, port, ai_token: "fedcba9876543210".into(), ..Default::default() };
        let ask = |r: &mut Rig, name: &str, args: serde_json::Value| { let h = call(r, port, name, args); answer(r, h) };
        let m = |member: &str, more: serde_json::Value| { let mut v = json!({ "system": "Demo", "library": "DEMOLIB", "file": "QRPGLESRC", "member": member }); v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone()); v };
        // Closed until libraries are named, and always if it's a production system.
        assert!(ask(&mut r, "list_systems", json!({})).1.starts_with("No systems are open"));
        assert!(ask(&mut r, "read_source", m("ORDERS", json!({}))).1.contains("isn't open to AI tools"));
        r.app.cfg.systems[0].ai = vec!["DEMOLIB".into()];
        r.app.cfg.systems[0].production = true;
        assert!(!ask(&mut r, "read_source", m("ORDERS", json!({}))).0);
        r.app.cfg.systems[0].production = false;
        assert!(ask(&mut r, "read_source", m("ORDERS", json!({}))).1.contains("Nobody is signed on"));
        r.sign_on(Tool::Source);
        let (ok, t) = ask(&mut r, "list_systems", json!({}));
        assert!(ok && t.contains("\"signed_on_as\":\"DEMO\"") && t.contains("DEMOLIB"), "{t}");
        assert!(ask(&mut r, "list_source", json!({ "system": "demo", "place": "DEMOLIB/QRPGLESRC" })).1.contains("ORDERS"));
        // An empty file and one that isn't there don't look the same.
        assert!(ask(&mut r, "create_source_file", json!({ "system": "demo", "library": "DEMOLIB", "file": "QEMPTY" })).0);
        for (place, says) in [("DEMOLIB/QRPGLESRC", "lines of up to 80 characters"), ("DEMOLIB", "QRPGLESRC  lines of up to 80 characters"), ("DEMOLIB/QEMPTY", "DEMOLIB/QEMPTY has no members. Its lines can have up to 80 characters"), ("DEMOLIB/NOSUCH", "DEMOLIB/NOSUCH isn't there, or isn't a source file"),
            ("QGPL", "QGPL has no source files"), ("NOSUCH", "NOSUCH isn't there")] { let (_, t) = ask(&mut r, "list_source", json!({ "system": "demo", "place": place })); assert!(t.contains(says), "{place}: {t}"); }
        // Only the libraries named for it can be changed.
        let mut other = m("X", json!({ "text": "x", "type": "RPGLE" }));
        other["library"] = "QGPL".into();
        assert!(ask(&mut r, "write_source", other).1.starts_with("You may only change"));
        assert!(ask(&mut r, "compile", m("ORDERS", json!({ "into": "QGPL" }))).1.starts_with("You may only change"));
        // A member is made, and replaced only by someone who has seen it.
        let (ok, t) = ask(&mut r, "write_source", m("AITEST", json!({ "text": "**free\noops\nreturn;\n", "type": "rpgle", "about": "Made by a test" })));
        assert!(ok && t.starts_with("Created DEMOLIB/QRPGLESRC(AITEST)"), "{t}");
        assert!(ask(&mut r, "write_source", m("AITEST", json!({ "text": "x" }))).1.contains("is there already"));
        assert!(ask(&mut r, "write_source", m("AITEST", json!({ "text": "x", "version": "0" }))).1.contains("has changed since"));
        let (ok, t) = ask(&mut r, "compile", m("AITEST", json!({})));
        assert!(!ok && t.contains("wasn't made") && t.contains("Line 2, column") && t.contains("error"), "{t}");
        assert!(ask(&mut r, "edit_source", m("AITEST", json!({ "edits": [{ "old": "nope", "new": "" }] }))).1.contains("appears 0 times"));
        assert!(ask(&mut r, "edit_source", m("AITEST", json!({ "edits": [{ "old": "oops", "new": "x = 1;" }] }))).0);
        let (ok, t) = ask(&mut r, "read_source", m("AITEST", json!({})));
        assert!(ok && t.contains("type RPGLE") && t.contains("3 lines of up to") && t.ends_with("**free\nx = 1;\nreturn;"), "{t}");
        let (ok, t) = ask(&mut r, "compile", m("AITEST", json!({})));
        assert!(ok && t.contains("was made"), "{t}");
        assert!(ask(&mut r, "compile", m("AITEST", json!({}))).1.contains("Send replace as true"));
        assert!(ask(&mut r, "compile", m("AITEST", json!({ "replace": true }))).0);
        r.app.prefs = Some(Prefs::new(Page::Ai));
        r.shot("ai-preferences");
    }
    #[test]
    fn an_ai_tool_uses_files_and_a_shell() {
        use serde_json::json;
        let port = crate::demo::free();
        let mut r = Rig::new();
        r.app.cfg.api = config::Api { ai: true, port, ai_token: "fedcba9876543210".into(), ..Default::default() };
        // The settings name the folder. A path that isn't one can't be saved.
        r.app.edit(Some(0));
        r.app.editor.as_mut().unwrap().folders = "home/demo".into();
        for _ in 0..6 { r.step(vec![]); }
        r.o.find("\"home/demo\" can't be used: give the full path, starting with /");
        r.app.editor.as_mut().unwrap().folders = "/home/demo/ai, /home/demo/exports".into();
        for _ in 0..6 { r.step(vec![]); }
        r.shot("ai-folders");
        r.click("Save");
        assert_eq!(r.app.cfg.systems[0].ai_folders, ["/home/demo/ai", "/home/demo/exports"]);
        r.sign_on(Tool::Source);
        let ask = |r: &mut Rig, name: &str, mut args: serde_json::Value| { args["system"] = "Demo".into(); let h = call(r, port, name, args); answer(r, h) };
        let asked = |r: &mut Rig| { let until = Instant::now() + Duration::from_millis(1000); while Instant::now() < until { r.step(vec![]); std::thread::sleep(Duration::from_millis(10)); } };
        // Files stay in the folders that were named.
        for p in ["/home/demo/notes.txt", "/home/demo/ai/../notes.txt", "/home/demo/aide"] { assert!(!ask(&mut r, "read_file", json!({ "path": p })).0, "{p}"); }
        assert!(ask(&mut r, "write_file", json!({ "path": "/home/demo/notes.txt", "text": "x" })).1.starts_with("You may only use files in these folders"));
        assert!(ask(&mut r, "write_source", json!({ "library": "DEMOLIB", "file": "QRPGLESRC", "member": "X", "text": "x", "type": "RPGLE" })).1.starts_with("You may not change any library"));
        assert!(ask(&mut r, "list_files", json!({ "path": "/home/demo/exports" })).1.contains("history.log  "));
        // An empty folder is one, and can be copied into. A missing one says so.
        assert!(ask(&mut r, "list_files", json!({ "path": "/home/demo/ai" })).1.contains("not found"));
        crate::demo::folder("/home/demo/ai");
        assert_eq!(ask(&mut r, "list_files", json!({ "path": "/home/demo/ai" })), (true, "/home/demo/ai is empty".into()));
        assert!(ask(&mut r, "list_files", json!({ "path": "/home/demo/ai/none" })).1.contains("isn't there"));
        // One is made with its folders, and replaced only by someone who has seen it.
        let (ok, t) = ask(&mut r, "write_file", json!({ "path": "/home/demo/ai/web/app.js", "text": "let a = 1;\nlet b = 2;\n" }));
        assert!(ok && t.starts_with("Created /home/demo/ai/web/app.js, version "), "{t}");
        assert_eq!(ask(&mut r, "list_files", json!({ "path": "/home/demo/ai" })).1, "web/");
        assert!(ask(&mut r, "write_file", json!({ "path": "/home/demo/ai/web/app.js", "text": "x" })).1.contains("is there already"));
        assert!(ask(&mut r, "write_file", json!({ "path": "/home/demo/ai/web/app.js", "text": "x", "version": "0" })).1.contains("has changed since"));
        let (ok, t) = ask(&mut r, "read_file", json!({ "path": "/home/demo/ai/web/app.js", "from": 2, "lines": 1 }));
        assert!(ok && t.contains("UTF-8") && t.contains("3 lines, showing 2 to 2") && t.ends_with("\n\nlet b = 2;"), "{t}");
        let version = t.split("version ").nth(1).unwrap().split(',').next().unwrap().to_string();
        assert!(ask(&mut r, "write_file", json!({ "path": "/home/demo/ai/web/app.js", "text": "let a = 3;\n", "version": version })).0);
        assert!(ask(&mut r, "read_file", json!({ "path": "/home/demo/ai/web/app.js" })).1.ends_with("let a = 3;\n"));
        let (ok, t) = ask(&mut r, "read_file", json!({ "path": "/home/demo/exports/history.log" }));
        assert!(ok && t.contains("showing 1 to 4000"), "{}", &t[..100]);
        // A link could lead anywhere, so it isn't followed.
        assert!(ask(&mut r, "write_file", json!({ "path": "/home/demo/ai/web/shortcut", "text": "x" })).0);
        for (n, a) in [("read_file", json!({ "path": "/home/demo/ai/web/shortcut" })), ("write_file", json!({ "path": "/home/demo/ai/web/shortcut/a.js", "text": "x" })), ("list_files", json!({ "path": "/home/demo/ai/web/shortcut" }))] { assert!(ask(&mut r, n, a).1.contains("is a link, so it isn't followed"), "{n}"); }
        // Copying from this computer is shown first.
        let d = std::env::temp_dir().join(format!("halyard-upload-{}", std::process::id()));
        std::fs::create_dir_all(d.join("lib")).unwrap();
        for (n, b) in [("app.js", &b"new"[..]), ("lib/logo.png", &[0, 255, 1]), ("package.json", b"{}")] { std::fs::write(d.join(n), b).unwrap(); }
        let send = json!({ "system": "Demo", "from": d.to_str().unwrap(), "to": "/home/demo/ai/web" });
        assert!(!ask(&mut r, "upload_files", json!({ "from": d.to_str().unwrap(), "to": "/home/demo" })).0);
        let h = call(&mut r, port, "upload_files", send.clone());
        asked(&mut r);
        r.shot("ai-upload");
        r.click("Allow");
        assert_eq!(answer(&mut r, h), (false, "Nothing was copied. Already there: /home/demo/ai/web/app.js. Send replace as true to replace them".into()));
        let mut again = send;
        again["replace"] = true.into();
        let h = call(&mut r, port, "upload_files", again);
        asked(&mut r);
        r.click("Allow");
        assert_eq!(answer(&mut r, h), (true, "Copied 3 files, 8 bytes, to /home/demo/ai/web".into()));
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(ask(&mut r, "list_files", json!({ "path": "/home/demo/ai/web" })).1, "lib/\napp.js  3 bytes\npackage.json  2 bytes\nshortcut  link");
        assert!(ask(&mut r, "read_file", json!({ "path": "/home/demo/ai/web/lib/logo.png" })).1.contains("isn't a plain text file"));
        // So is every shell command. It leaves nothing behind.
        let h = call(&mut r, port, "run_shell", json!({ "system": "Demo", "command": "npm install\necho \"it's done\"", "folder": "/home/demo/ai/web" }));
        asked(&mut r);
        assert!(!h.is_finished());
        r.shot("ai-shell");
        r.click("Allow");
        assert_eq!(answer(&mut r, h), (true, "Exit code 0\n\nThe demo was asked to run:\nnpm install\necho \"it's done\"".into()));
        let h = call(&mut r, port, "run_shell", json!({ "system": "Demo", "command": "exit 3" }));
        asked(&mut r);
        r.click("Allow");
        let (ok, t) = answer(&mut r, h);
        assert!(!ok && t.starts_with("Exit code 3"), "{t}");
        let h = call(&mut r, port, "run_shell", json!({ "system": "Demo", "command": "rm -rf ~" }));
        asked(&mut r);
        r.click("Don't allow");
        assert!(answer(&mut r, h).1.starts_with("The user didn't allow this"));
        // A command that fails says why, from the job log.
        let h = call(&mut r, port, "run_command", json!({ "system": "Demo", "command": "FROB NOSUCH(1)" }));
        asked(&mut r);
        r.click("Allow");
        let (ok, t) = answer(&mut r, h);
        assert!(!ok && t.ends_with("\nCPD0043: Keyword NOSUCH not valid for this command.\nCPF0006: Errors occurred in command.") && !t.contains("CPF2104"), "{t}");
        let log: Vec<&str> = r.app.remote.ai.log.iter().map(|l| l.1.as_str()).collect();
        assert!(log[1].ends_with("Not allowed: rm -rf ~ In your home folder") && log.iter().any(|l| l.contains("Demo: Copy 3 files (8 bytes) from ")), "{log:?}");
        assert!(!crate::demo::leftovers());
    }
    #[test]
    fn an_ai_tool_copies_to_this_computer() {
        use serde_json::json;
        let port = crate::demo::free();
        let mut r = Rig::new();
        r.app.cfg.api = config::Api { ai: true, port, ai_token: "fedcba9876543210".into(), ..Default::default() };
        r.app.cfg.systems[0].ai_folders = vec!["/home/demo/exports".into(), "/home/demo/ai-copy".into()];
        r.sign_on(Tool::Source);
        // Not the usual place for such files, which is hidden on Windows.
        let d = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join(format!("test-download-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let at = |p: &str| d.join(p).to_str().unwrap().to_string();
        let send = |r: &mut Rig, name: &str, mut args: serde_json::Value| { args["system"] = "Demo".into(); call(r, port, name, args) };
        let ask = |r: &mut Rig, name: &str, args: serde_json::Value| { let h = send(r, name, args); answer(r, h) };
        // The question comes once what there is to copy has been found.
        let asked = |r: &mut Rig| { let until = Instant::now() + Duration::from_secs(10); while r.app.questions_waiting() == 0 && Instant::now() < until { r.step(vec![]); std::thread::sleep(Duration::from_millis(5)); } let until = Instant::now() + Duration::from_millis(900); while Instant::now() < until { r.step(vec![]); std::thread::sleep(Duration::from_millis(10)); } };
        // What can't be done is refused without a question.
        for (n, a, want) in [("download_source", json!({ "library": "DEMOLIB", "to": "src" }), "Give the full path"), ("download_source", json!({ "library": "DEMOLIB", "to": at(".ssh") }), "hidden or settings folder"), ("download_source", json!({ "library": "DEMOLIB", "member": "ORDERS", "to": at("s") }), "Send the source file"),
            ("download_source", json!({ "library": "NOSUCH", "to": at("s") }), "NOSUCH isn't there"), ("download_source", json!({ "library": "DEMOLIB", "file": "QRPGLESRC", "member": "NOSUCH", "to": at("s") }), "There's nothing to copy in DEMOLIB/QRPGLESRC(NOSUCH)"),
            ("download_files", json!({ "from": "/home/demo/notes.txt", "to": at("f") }), "You may only use files"), ("download_files", json!({ "from": "/home/demo/exports/none", "to": at("f") }), "isn't there")] { let (ok, t) = ask(&mut r, n, a); assert!(!ok && t.contains(want), "{t}"); }
        // One member no other test changes, not allowed and then allowed.
        let one = json!({ "library": "demolib", "file": "qrpglesrc", "member": "locked", "to": at("s"), "lowercase": true });
        let h = send(&mut r, "download_source", one.clone());
        asked(&mut r);
        r.click("Don't allow");
        assert!(answer(&mut r, h).1.starts_with("The user didn't allow this") && !d.exists());
        let h = send(&mut r, "download_source", one.clone());
        asked(&mut r);
        r.click("Allow");
        let (ok, t) = answer(&mut r, h);
        assert!(ok && t.starts_with("Copied 1 member to ") && t.ends_with(": 1 new, 0 changed, 0 the same as before"), "{t}");
        let text = std::fs::read_to_string(d.join("s/qrpglesrc/locked.rpgle")).unwrap();
        assert!(text.starts_with("**free\nctl-opt") && text.ends_with("*inlr = *on;\n"), "{text}");
        // What's there already is replaced only if asked for, and what's the same is left.
        assert!(ask(&mut r, "download_source", one.clone()).1.contains("Send replace as true"));
        std::fs::write(d.join("s/qrpglesrc/invoice.rpgle"), "old").unwrap();
        std::fs::write(d.join("s/qrpglesrc/mine.txt"), "mine").unwrap();
        let all = json!({ "library": "DEMOLIB", "file": "QRPGLESRC", "to": at("s"), "lowercase": true, "replace": true });
        let h = send(&mut r, "download_source", all.clone());
        asked(&mut r);
        r.shot("ai-download");
        r.click(&format!("Allow all copying from Demo to {} until Halyard closes", at("s")));
        r.click("Allow");
        let (ok, t) = answer(&mut r, h);
        assert!(ok && t.contains(" 1 changed, 1 the same as before"), "{t}");
        assert!(std::fs::read_to_string(d.join("s/qrpglesrc/invoice.rpgle")).unwrap() != "old" && std::fs::read_to_string(d.join("s/qrpglesrc/mine.txt")).unwrap() == "mine");
        // That folder and those in it need no more questions. Others do.
        let mut within = all.clone();
        within["to"] = at("s/more").into();
        assert!(ask(&mut r, "download_source", all).0 && ask(&mut r, "download_source", within).0);
        assert!(d.join("s/more/qrpglesrc/locked.rpgle").is_file());
        // Files come byte for byte, without those that are hidden.
        let h = send(&mut r, "download_files", json!({ "from": "/home/demo/exports/history.log", "to": at("f") }));
        asked(&mut r);
        r.click("Allow");
        let (ok, t) = answer(&mut r, h);
        assert!(ok && t.starts_with("Copied 1 file to "), "{t}");
        assert!(std::fs::metadata(d.join("f/history.log")).unwrap().len() == 100_000);
        crate::demo::folder("/home/demo/ai-copy");
        assert!(ask(&mut r, "download_files", json!({ "from": "/home/demo/ai-copy", "to": at("f") })).1.starts_with("There's nothing to copy"));
        for (p, t) in [("web/a.js", "let a;\n"), ("web/.env", "x"), ("b.txt", ""), ("node_modules/c.js", "x")] { assert!(ask(&mut r, "write_file", json!({ "path": format!("/home/demo/ai-copy/{p}"), "text": t })).0, "{p}"); }
        let h = send(&mut r, "download_files", json!({ "from": "/home/demo/ai-copy", "to": at("f") }));
        asked(&mut r);
        r.shot("ai-download-files");
        r.click("Allow");
        let (ok, t) = answer(&mut r, h);
        assert!(ok && t.starts_with("Copied 2 files to ") && t.ends_with("Left out: 2 hidden files, links or node_modules"), "{t}");
        assert_eq!((std::fs::read(d.join("f/web/a.js")).unwrap(), std::fs::read(d.join("f/b.txt")).unwrap()), (b"let a;\n".to_vec(), vec![]));
        assert!(!d.join("f/web/.env").exists() && !d.join("f/node_modules").exists());
        let log: Vec<&str> = r.app.remote.ai.log.iter().map(|l| l.1.as_str()).collect();
        assert!(log[0].starts_with("Demo: Copy 2 files (7 bytes) from /home/demo/ai-copy to "), "{log:?}");
        std::fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn ports_are_added_and_kept() {
        let tab = |a: &App, i: usize| match &a.tabs[i].view { View::Ssh(t) => (t.live(), t.open_ports()), _ => panic!("not SSH") };
        let mut r = Rig::new();
        let ctx = r.o.ctx.clone();
        r.step(vec![]);
        r.click("SSH");
        for _ in 0..3 { r.step(vec![]); }
        r.click("Password");
        r.step(vec![Event::Text("secret".into())]);
        r.key(Key::Enter);
        r.until("asks about the key", |a| matches!(&a.tabs[0].view, View::Ssh(t) if t.asking()));
        r.step(vec![]);
        r.click("Trust this key");
        r.until("a shell", |a| tab(a, 0).0);
        r.click("Ports");
        for _ in 0..6 { r.step(vec![]); }
        // The first field has the keyboard, and what's typed doesn't reach the shell.
        let here = crate::demo::free();
        r.step(vec![Event::Text("4000".into())]);
        r.key(Key::Tab);
        r.step(vec![Event::Text(here.to_string())]);
        r.key(Key::Enter);
        r.until("the port", |a| tab(a, 0).1 == 1);
        assert_eq!(r.app.cfg.systems[0].forwards, [config::Forward { here, there: 4000 }]);
        let _ = std::net::TcpStream::connect(("127.0.0.1", here)).unwrap();
        r.until("trouble", |a| matches!(&a.tabs[0].view, View::Ssh(t) if t.port_trouble()));
        r.click("Port on the system");
        r.step(vec![Event::Text("zz".into())]);
        r.click("Add");
        for _ in 0..3 { r.step(vec![]); }
        r.shot("ssh-ports");
        assert_eq!(r.app.cfg.systems[0].forwards.len(), 1);
        // Another tab has them too, and loses the one that's removed here.
        let s = r.app.cfg.systems[0].clone();
        r.app.launch(&s, Tool::Ssh, false, &ctx);
        r.until("a second shell", |a| tab(a, 1).0);
        r.app.active = 0;
        for _ in 0..3 { r.step(vec![]); }
        r.click("Remove");
        r.step(vec![]);
        assert!(r.app.cfg.systems[0].forwards.is_empty() && r.app.tabs[1].system().forwards.is_empty());
        r.key(Key::Escape);
        r.step(vec![Event::Text("size".into())]);
        r.key(Key::Enter);
        r.until("the shell has the keyboard", |a| matches!(&a.tabs[0].view, View::Ssh(t) if t.text().contains(" columns")));
    }
    #[test]
    fn a_system_has_a_web_console() {
        let mut r = Rig::new();
        r.step(vec![]);
        let s = r.app.cfg.systems[0].clone();
        // It needs a sign-on, and opens by itself after that.
        r.click("Web console");
        assert!(r.app.consoles.of(&s).is_none() && r.app.tabs.len() == 1);
        assert!(r.app.shown.as_ref().is_some_and(|m| m.0.contains("Sign on")));
        r.sign_in(0);
        r.until("the console starts", |a| a.consoles.of(&a.cfg.systems[0]).is_some());
        let port = r.app.consoles.of(&s).unwrap().port();
        assert_eq!(r.app.cfg.systems[0].web_port, port);
        let get = |path: &str| { use std::io::{Read, Write}; let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?; write!(c, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").ok()?; let mut o = String::new(); c.read_to_string(&mut o).ok()?; Some(o) };
        assert!(get("/system.json").unwrap().contains(&format!("\"name\":\"{}\"", s.title())));
        // It wears the system's theme, and follows it.
        r.app.cfg.systems[0].theme = "Light".into();
        r.step(vec![]);
        assert!(get("/theme.css").unwrap().contains("--bg:#f7f8f8;"));
        // Clicking again opens the same one.
        r.click("Web console");
        assert_eq!(r.app.consoles.of(&s).unwrap().port(), port);
        let ctx = r.o.ctx.clone();
        r.app.sign_off(&s, &ctx);
        r.step(vec![]);
        assert!(r.app.consoles.of(&s).is_none());
    }
    #[test]
    fn only_ibm_i_has_a_web_console() {
        let mut r = Rig::new();
        // Something that answers on the same ports but is not IBM i.
        r.app.cfg.systems[0].ports = Some(crate::demo::another().unwrap().ports);
        r.step(vec![]);
        r.click("Web console");
        r.sign_in(0);
        r.until("it says why not", |a| a.shown.as_ref().is_some_and(|m| m.0.contains("only for IBM i")));
        let s = r.app.cfg.systems[0].clone();
        assert!(r.app.consoles.of(&s).is_none() && r.app.consoles.unfit(&s) && r.app.cfg.systems[0].web_port == 0);
        assert!(!r.o.shows("Web console"));
    }
    #[test]
    fn a_tool_that_is_open_can_be_gone_back_to() {
        let mut r = Rig::new();
        let ctx = r.o.ctx.clone();
        let s = r.app.cfg.systems[0].clone();
        let dialog = |r: &mut Rig| for _ in 0..6 { r.step(vec![]); };
        r.step(vec![]);
        r.click("SQL");
        assert!(r.app.another.is_none() && r.app.tabs.len() == 1);
        // Neither another tool, another user's tab nor an AI tool's counts.
        r.click("5250");
        r.app.tabs[1].ai = true;
        r.click("5250");
        r.app.launch(&s, Tool::Files, true, &ctx);
        r.click("Files");
        assert!(r.app.another.is_none() && r.app.tabs.len() == 5);
        // Two of a kind: the one furthest right is gone to.
        r.click("SQL");
        dialog(&mut r);
        r.shot("already-open");
        r.click("Open another");
        assert_eq!((r.app.tabs.len(), r.app.active), (6, 5));
        r.app.active = 1;
        r.click("SQL");
        dialog(&mut r);
        // The second click of two, beside the question.
        let pos = pos2(600.0, 700.0);
        for pressed in [true, false] { r.step(vec![Event::PointerMoved(pos), Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]); }
        assert!(r.app.another.is_some());
        r.click("Go to open tab");
        assert_eq!((r.app.tabs.len(), r.app.active), (6, 5));
        r.app.active = 1;
        r.click("SQL");
        dialog(&mut r);
        r.key(Key::Escape);
        assert_eq!((r.app.tabs.len(), r.app.active, r.app.another.is_none()), (6, 1, true));
        // Two clicks are meant, so they open another at once.
        r.app.cfg.double_click = true;
        r.app.pick(&s, Some(Tool::Sql), &ctx);
        assert!(r.app.another.is_none() && r.app.tabs.len() == 7);
    }
    #[test]
    fn ssh_starts_in_a_folder_of_files() {
        let text = |a: &App, i: usize| match &a.tabs[i].view { View::Ssh(t) => t.text(), _ => panic!("not SSH") };
        let mut r = Rig::new();
        r.sign_on(Tool::Files);
        r.host().shell = Some("/home/demo/it's here".into());
        r.step(vec![]);
        r.step(vec![]);
        // The sign-on that's asked for the first time comes before it.
        r.click("Password");
        r.step(vec![Event::Text("secret".into())]);
        r.key(Key::Enter);
        r.until("asks about the key", |a| matches!(&a.tabs[1].view, View::Ssh(t) if t.asking()));
        r.step(vec![]);
        r.click("Trust this key");
        r.until("the folder", |a| text(a, 1).contains(r"$ cd '/home/demo/it'\''s here'"));
        r.step(vec![Event::Text("pwd".into())]);
        r.key(Key::Enter);
        r.until("where it is", |a| text(a, 1).contains("\n/home/demo/it's here\n"));
        // Boxes as Midnight Commander draws them.
        r.step(vec![Event::Text("box".into())]);
        r.key(Key::Enter);
        r.until("a box", |a| text(a, 1).contains("├──────────┼──────────┤"));
        r.shot("ssh-box");
        // The button is for the folder on show, and the menu for one in the list. Both open another tab without asking.
        r.app.active = 0;
        r.host().browse("/home/demo");
        r.until("the folder", |a| matches!(&a.tabs[0].view, View::Host(h) if h.holds("exports")));
        r.step(vec![]);
        r.shot("files-shell");
        r.click("Open SSH here");
        r.until("the folder on show", |a| a.tabs.len() == 3 && text(a, 2).contains("$ cd '/home/demo'"));
        r.app.active = 0;
        r.step(vec![]);
        r.o.ctx.data_mut(|d| d.remove::<Pos2>(icons::place("Open SSH here")));
        r.right_click("exports/");
        r.shot("files-shell-menu");
        let pos = r.o.find("Open SSH here");
        for pressed in [true, false] { r.step(vec![Event::PointerMoved(pos), Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]); }
        r.until("the folder in the list", |a| a.tabs.len() == 4 && text(a, 3).contains("$ cd '/home/demo/exports'"));
    }
    #[test]
    fn ssh_opens_a_shell_in_a_tab() {
        let tab = |a: &App, i: usize| match &a.tabs[i].view { View::Ssh(t) => (t.live(), t.text()), _ => panic!("not SSH") };
        let mut r = Rig::new();
        let ctx = r.o.ctx.clone();
        // Signed on already, but only the scrambled password was kept.
        r.sign_on(Tool::Files);
        r.click("SSH");
        for _ in 0..3 { r.step(vec![]); }
        r.shot("ssh-sign-on");
        r.o.find("Enter your password for SSH");
        r.click("Keep my password in memory for SSH");
        r.shot("ssh-each-time");
        r.click("Keep my password in memory for SSH");
        r.click("Password");
        assert!(!tab(&r.app, 1).0);
        r.step(vec![Event::Text("secret".into())]);
        r.key(Key::Enter);
        r.until("asks about the key", |a| matches!(&a.tabs[1].view, View::Ssh(t) if t.asking()));
        r.step(vec![]);
        r.shot("ssh-key");
        r.click("Trust this key");
        r.until("a shell", |a| tab(a, 1).1.contains("Type help"));
        let s = r.app.cfg.systems[0].clone();
        assert!(s.keep_password && s.ssh_key.starts_with("ssh-ed25519 SHA256:"));
        assert_eq!(r.app.tabs[1].label(), "Demo SSH");
        // Typing, keys and what programs draw.
        for c in ["ls", "size"] { r.step(vec![Event::Text(c.into())]); r.key(Key::Enter); }
        r.until("an answer", |a| tab(a, 1).1.contains(" columns"));
        r.step(vec![Event::Text("nosuch".into())]);
        r.shot("ssh");
        r.step(vec![Event::Copy]);
        r.until("Ctrl+C", |a| tab(a, 1).1.contains("nosuch^C"));
        r.step(vec![Event::Paste("lines\n".into())]);
        r.until("a paste", |a| tab(a, 1).1.contains("line 200"));
        for pressed in [true, false] { r.step(vec![Event::Key { key: Key::PageUp, physical_key: None, pressed, repeat: false, modifiers: Modifiers::SHIFT }]); }
        assert!(!tab(&r.app, 1).1.contains("line 200") && tab(&r.app, 1).1.contains("line 1"));
        r.shot("ssh-scrolled");
        r.step(vec![Event::Text("full".into())]);
        r.key(Key::Enter);
        r.until("a full-screen program", |a| tab(a, 1).1.trim() == "A full-screen program");
        // Another opens without asking anything.
        r.app.launch(&s, Tool::Ssh, false, &ctx);
        r.until("a second shell", |a| tab(a, 2).1.contains("Type help"));
        // Closing one that's in use asks first.
        let id = r.app.tabs[2].id;
        r.app.leave(Exit::Close(id), &ctx);
        assert!(r.app.leaving.take().is_some_and(|l| l.sessions == ["Demo SSH"]));
        r.step(vec![Event::Text("exit".into())]);
        r.key(Key::Enter);
        r.until("the end", |a| !tab(a, 2).0);
        for _ in 0..3 { r.step(vec![]); }
        r.shot("ssh-ended");
        r.click("Reconnect");
        r.until("a shell again", |a| tab(a, 2).0);
        // Another key stops it, and signing off forgets the password but leaves shells open.
        r.app.cfg.systems[0].ssh_key = "ssh-ed25519 SHA256:other".into();
        let s = r.app.cfg.systems[0].clone();
        r.app.launch(&s, Tool::Ssh, false, &ctx);
        r.until("a changed key", |a| matches!(&a.tabs[3].view, View::Ssh(t) if t.asking()));
        r.step(vec![]);
        r.shot("ssh-key-changed");
        let g = r.app.shared.get(&s).unwrap();
        assert!(g.plain());
        r.app.sign_off(&s, &ctx);
        assert!(!g.plain() && tab(&r.app, 1).0);
        // The port has to be one, and another port means another key.
        r.app.edit(Some(0));
        r.app.editor.as_mut().unwrap().ssh = "2222".into();
        for _ in 0..6 { r.step(vec![]); }
        r.shot("ssh-settings");
        r.click("Save");
        assert_eq!((r.app.cfg.systems[0].ssh(), r.app.cfg.systems[0].ssh_key.as_str()), (2222, ""));
        assert_eq!((System { host: "PUB400.COM".into(), ..Default::default() }.ssh(), System::default().ssh()), (2222, 22));
    }
    #[test]
    fn a_system_says_which_characters_its_terminals_use() {
        let mut r = Rig::new();
        r.app.edit(Some(0));
        for _ in 0..6 { r.step(vec![]); }
        r.click("US English (037)");
        for _ in 0..6 { r.step(vec![]); }
        r.shot("characters-list");
        r.click("German (273)");
        for _ in 0..6 { r.step(vec![]); }
        r.shot("characters");
        r.click("Save");
        r.step(vec![]);
        assert_eq!(r.app.cfg.systems[0].keyboard, "AGB");
        // Its next terminal reads and types that way.
        r.terminal();
        let View::Terminal(t) = &r.app.tabs[r.app.active].view else { panic!() };
        assert_eq!(t.page(), 273);
    }
    #[test]
    fn an_ai_tool_asks_before_it_reaches_further() {
        use serde_json::json;
        let port = crate::demo::free();
        let mut r = Rig::new();
        r.app.cfg.api = config::Api { ai: true, port, ai_token: "fedcba9876543210".into(), ..Default::default() };
        r.app.cfg.systems[0].ai = vec!["DEMOLIB".into()];
        r.sign_on(Tool::Source);
        // Wait for the question, and until it can be answered.
        let asked = |r: &mut Rig| { let until = Instant::now() + Duration::from_millis(1000); while Instant::now() < until { r.step(vec![]); std::thread::sleep(Duration::from_millis(10)); } };
        let h = call(&mut r, port, "run_sql", json!({ "system": "Demo", "sql": "SELECT * FROM DEMOLIB.CUSTOMERS", "rows": 2 }));
        let (ok, t) = answer(&mut r, h);
        assert!(ok && t.contains("\"columns\"") && t.contains("\"more\":true"), "{t}");
        // One of its columns is very long.
        let h = call(&mut r, port, "run_sql", json!({ "system": "Demo", "sql": "SELECT * FROM DEMOLIB.CUSTOMERS" }));
        let (ok, t) = answer(&mut r, h);
        assert!(ok && t.len() < 60_000 && t.contains("characters in all"), "{}", t.len());
        let insert = json!({ "system": "Demo", "sql": "INSERT INTO DEMOLIB.LEDGER VALUES(1, 'A')" });
        let h = call(&mut r, port, "run_sql", insert.clone());
        asked(&mut r);
        r.shot("ai-question");
        // A click beside it isn't an answer.
        let pos = pos2(1100.0, 600.0);
        for pressed in [true, false] { r.step(vec![Event::PointerMoved(pos), Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]); }
        asked(&mut r);
        assert!(!h.is_finished());
        r.click("Don't allow");
        let (ok, t) = answer(&mut r, h);
        assert!(!ok && t.starts_with("The user didn't allow this"));
        // Agreeing to all SQL leaves commands to be asked about.
        let h = call(&mut r, port, "run_sql", insert.clone());
        asked(&mut r);
        r.click("Allow all SQL on Demo until Halyard closes");
        r.click("Allow");
        assert_eq!(answer(&mut r, h), (true, "1 rows changed".into()));
        let h = call(&mut r, port, "run_sql", insert);
        assert!(answer(&mut r, h).0);
        let h = call(&mut r, port, "run_command", json!({ "system": "Demo", "command": "DLTLIB DEMOLIB" }));
        asked(&mut r);
        assert!(!h.is_finished());
        r.key(Key::Escape);
        assert!(!answer(&mut r, h).0);
        // The user's own terminals are out of reach.
        r.terminal();
        let mine = r.app.tabs[r.app.active].id;
        let h = call(&mut r, port, "read_screen", json!({ "terminal": mine }));
        assert!(!answer(&mut r, h).0);
        let h = call(&mut r, port, "open_terminal", json!({ "system": "Demo" }));
        asked(&mut r);
        r.shot("ai-terminal-question");
        r.click("Allow");
        let (ok, t) = answer(&mut r, h);
        assert!(ok, "{t}");
        let id = r.app.next;
        assert_eq!(r.app.tabs.last().unwrap().label(), "Demo (AI)");
        // It's at the sign-on screen, which is for the user.
        let h = call(&mut r, port, "send_keys", json!({ "terminal": id, "steps": [{ "type": "x" }] }));
        assert!(answer(&mut r, h).1.contains("hidden field"));
        let h = call(&mut r, port, "send_keys", json!({ "terminal": id, "steps": [{ "key": "tab" }] }));
        let (ok, t) = answer(&mut r, h);
        assert!(ok && t.starts_with("Cursor at row"), "{t}");
        // An error stops everything but Reset, after which the rest can go on.
        let fail = |r: &Rig| if let View::Terminal(t) = &r.app.tabs.iter().find(|t| t.id == id).unwrap().view { t.fail() };
        fail(&r);
        let h = call(&mut r, port, "send_keys", json!({ "terminal": id, "steps": [{ "key": "tab" }, { "key": "reset" }] }));
        assert!(answer(&mut r, h).1.contains("the system reported an error"));
        for steps in [json!([{ "key": "reset" }]), json!([{ "key": "reset" }, { "key": "tab" }]), json!([{ "key": "reset" }])] {
            let h = call(&mut r, port, "send_keys", json!({ "terminal": id, "steps": steps }));
            let (ok, t) = answer(&mut r, h);
            assert!(ok && t.starts_with("Cursor at row"), "{t}");
            if let View::Terminal(t) = &r.app.tabs.iter().find(|t| t.id == id).unwrap().view { let s = t.screen(); assert!(!s.locked && s.error.is_none()); }
            if steps.as_array().unwrap().len() == 1 { fail(&r); }
        }
        let h = call(&mut r, port, "screenshot", json!({ "terminal": id }));
        assert_eq!(answer(&mut r, h), (true, "image/png".into()));
        let h = call(&mut r, port, "close_terminal", json!({ "terminal": id }));
        assert!(answer(&mut r, h).0 && r.app.tabs.iter().all(|t| !t.ai));
        r.app.edit(Some(0));
        r.shot("ai-system-settings");
    }
    #[test]
    fn the_api_runs_macros_and_takes_pictures() {
        use std::io::{Read, Write};
        let port = crate::demo::free();
        let mut r = Rig::new();
        r.app.cfg.api = config::Api { on: true, port, token: "0123456789abcdef".into(), ..Default::default() };
        // Ask, and keep the app going until it answers.
        let ask = |r: &mut Rig, method: &str, path: &str, body: &str| -> (u16, Vec<u8>) {
            let text = format!("{method} /v1/{path} HTTP/1.1\r\nHost: localhost:{port}\r\nAuthorization: Bearer 0123456789abcdef\r\nContent-Length: {}\r\n\r\n{body}", body.len());
            r.step(vec![]);
            let h = std::thread::spawn(move || { let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap(); s.write_all(text.as_bytes()).unwrap(); let mut o = vec![]; s.read_to_end(&mut o).unwrap(); o });
            let until = Instant::now() + Duration::from_secs(20);
            while !h.is_finished() && Instant::now() < until { r.step(vec![]); std::thread::sleep(Duration::from_millis(5)); }
            let o = h.join().unwrap();
            let at = o.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
            (std::str::from_utf8(&o[9..12]).unwrap().parse().unwrap(), o[at..].to_vec())
        };
        let json = |b: &[u8]| serde_json::from_slice::<serde_json::Value>(b).unwrap();
        // The user's own tab stays in front.
        r.terminal();
        assert_eq!(json(&ask(&mut r, "GET", "systems", "").1)[0]["name"], "Demo");
        let (code, b) = ask(&mut r, "POST", "sessions", r#"{"system":"demo"}"#);
        let id = json(&b)["id"].as_u64().unwrap();
        assert_eq!((code, r.app.active, r.app.tabs.len()), (201, 0, 2));
        let run = format!("sessions/{id}/macro");
        let (code, b) = ask(&mut r, "POST", &run, r#"{"name":"Show orders","hidden":["secret"]}"#);
        assert_eq!((code, json(&b)["heading"].as_str().unwrap()), (200, "Work with Orders"));
        let (code, b) = ask(&mut r, "POST", &run, r#"{"steps":[{"key":"f3"},{"screen":"DEMOMENU Demo Main Menu"}]}"#);
        assert!(code == 200 && !String::from_utf8_lossy(&b).contains("secret"));
        let (code, b) = ask(&mut r, "GET", &format!("sessions/{id}/screenshot"), "");
        assert!(code == 200 && b.starts_with(b"\x89PNG"));
        if let Some(d) = std::env::var_os("HALYARD_SHOTS") { std::fs::write(std::path::Path::new(&d).join("api.png"), &b).unwrap(); }
        // Hidden values never go in a field that shows them, and mistakes are explained.
        let (code, b) = ask(&mut r, "POST", &run, r#"{"steps":["hidden"],"hidden":["secret"]}"#);
        assert!(code == 409 && json(&b)["error"].as_str().unwrap().contains("wasn't in a hidden field") && !String::from_utf8_lossy(&b).contains("secret"));
        for (m, p, b, want) in [("POST", run.as_str(), r#"{"steps":[{"key":"f99"}]}"#, 400), ("POST", &run, r#"{"name":"None"}"#, 404), ("POST", "sessions", r#"{"system":"None"}"#, 404), ("GET", "sessions/999", "", 404), ("PUT", "sessions", "", 405), ("GET", "nothing", "", 404)] { assert_eq!(ask(&mut r, m, p, b).0, want, "{m} {p}"); }
        assert_eq!(ask(&mut r, "DELETE", &format!("sessions/{id}"), "").0, 200);
        assert_eq!((r.app.tabs.len(), json(&ask(&mut r, "GET", "sessions", "").1).as_array().unwrap().len()), (1, 1));
        r.app.prefs = Some(Prefs::new(Page::Api));
        r.shot("api-preferences");
        r.app.cfg.api.on = false;
        r.step(vec![]);
        assert!(r.app.serving().is_err());
    }
}
