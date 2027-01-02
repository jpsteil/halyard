//! Starting a system's web console and opening it in the browser. It's for IBM i
//! only: another system that speaks its protocols hasn't what the console needs.
use super::{signon::{Gate, Grant}, theme, updates::away, App, Tool};
use crate::config::System;
use crate::console::{Console, Shown};
use crate::host::{database::Database, files::Files, Login};
use crate::live::{is_ibm_i, Live, Reach};
use crate::net::Error;
use eframe::egui::{Color32, Context};
use std::sync::{Arc, OnceLock};

/// A sign-on and what the system turned out to be. An error is from asking.
struct Kind { system: System, grant: Arc<Grant>, ibm_i: Arc<OnceLock<Result<bool, String>>> }
#[derive(Default)]
pub struct Consoles { all: Vec<(System, Arc<Grant>, Console)>, kinds: Vec<Kind>, /// One to open as soon as that can be done.
    wanted: Option<System> }
impl Consoles {
    pub(super) fn of(&self, s: &System) -> Option<&Console> { self.all.iter().find(|x| x.0.same_entry(s)).map(|x| &x.2) }
    pub(super) fn stop(&mut self, s: &System) { self.all.retain(|x| !x.0.same_entry(s)); self.kinds.retain(|k| !k.system.same_entry(s)); self.wanted.take_if(|w| w.same_entry(s)); }
    fn kind(&self, s: &System) -> Option<&Result<bool, String>> { self.kinds.iter().find(|k| k.system.same_entry(s))?.ibm_i.get() }
    /// Whether it's known to be something other than IBM i.
    pub(super) fn unfit(&self, s: &System) -> bool { matches!(self.kind(s), Some(Ok(false))) }
}
struct Shared(Login, Arc<Grant>);
impl Reach for Shared {
    fn user(&self) -> String { self.1.user.clone() }
    fn database(&self) -> Result<Database, Error> { let i = self.1.sign_on(&self.0)?; self.1.using(|| Database::connect(&self.0, i.password_level)) }
    fn files(&self) -> Result<Files, Error> { let i = self.1.sign_on(&self.0)?; self.1.using(|| Files::connect(&self.0, i.password_level)) }
}
fn reach(s: &System, g: &Arc<Grant>) -> Shared { let mut gate = Gate::new(s, false); gate.take(g, s); let (l, g) = gate.login(s); Shared(l, g) }

impl App {
    fn console_shows(&self, s: &System, ctx: &Context) -> Shown {
        let p = theme::worn(ctx, self.cfg.theme(Some(s)));
        let dot = self.cfg.dot(s).map_or(p.good, |c| Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8));
        Shown { name: s.title().into(), production: s.production, theme: p.css(dot) }
    }
    fn start_console(&mut self, s: &System, g: &Arc<Grant>, ctx: &Context) -> Result<(), String> {
        if self.consoles.of(s).is_some() { return Ok(()); }
        let others: Vec<u16> = self.cfg.systems.iter().filter(|x| !x.same_entry(s)).map(|x| x.web_port).filter(|p| *p > 0).collect();
        let had = self.cfg.systems.iter().find(|x| x.same_entry(s)).map_or(0, |x| x.web_port);
        let c = Console::start(had, &others, self.console_shows(s, ctx), Live::new(Box::new(reach(s, g))))?;
        // Another Halyard may have its port for now, so only a first one is kept.
        if had == 0 && let Some(x) = self.cfg.systems.iter_mut().find(|x| x.same_entry(s)) { x.web_port = c.port(); if let Err(e) = self.cfg.save() { self.message = Some(e); } }
        self.consoles.all.push((s.clone(), g.clone(), c));
        Ok(())
    }
    /// Keep the consoles in step: started for systems that are signed on and have used
    /// one, gone with the sign-on they use, and in today's colours.
    pub(super) fn tend_consoles(&mut self, ctx: &Context) {
        let systems = self.cfg.systems.clone();
        let grant = |s: &System| systems.iter().find(|x| x.same_entry(s)).and_then(|x| self.shared.get(x));
        let now = |s: &System, g: &Arc<Grant>| grant(s).is_some_and(|x| Arc::ptr_eq(&x, g));
        self.consoles.all.retain(|x| now(&x.0, &x.1));
        self.consoles.kinds.retain(|k| now(&k.system, &k.grant));
        for s in &systems {
            let Some(g) = self.shared.get(s) else { continue };
            if !self.consoles.kinds.iter().any(|k| k.system.same_entry(s)) {
                let (found, r, ctx) = (Arc::new(OnceLock::new()), reach(s, &g), ctx.clone());
                self.consoles.kinds.push(Kind { system: s.clone(), grant: g.clone(), ibm_i: found.clone() });
                std::thread::spawn(move || { let _ = found.set(r.database().and_then(|mut d| is_ibm_i(&mut d)).map_err(|e| e.to_string())); ctx.request_repaint(); });
            }
            let fit = matches!(self.consoles.kind(s), Some(Ok(true)));
            if let Some(c) = self.consoles.of(s) { c.show(self.console_shows(s, ctx)); }
            else if fit && s.web_port > 0 && !self.consoles_failed && let Err(e) = self.start_console(s, &g, ctx) { self.message = Some(e); self.consoles_failed = true; }
            if self.consoles.wanted.as_ref().is_some_and(|w| w.same_entry(s)) && let Some(k) = self.consoles.kind(s).cloned() {
                self.consoles.wanted = None;
                match k {
                    Ok(true) => self.show_console(s, &g, ctx),
                    Ok(false) => self.message = Some(format!("The web console is only for IBM i, and {} is something else", s.title())),
                    // So that it's asked again next time.
                    Err(e) => { self.consoles.kinds.retain(|k| !k.system.same_entry(s)); self.message = Some(format!("The web console couldn't start. {e}")); }
                }
            }
        }
    }
    pub(super) fn open_console(&mut self, s: &System, ctx: &Context) {
        self.consoles_failed = false;
        self.consoles.wanted = Some(s.clone());
        if self.shared.get(s).is_none() {
            self.message = Some(format!("Sign on to {} here, and its web console will open", s.title()));
            let open = self.tabs.iter().rposition(|t| t.tool() == Some(Tool::Sql) && !t.ai && t.system().same_entry(s));
            match open { Some(i) => { self.active = i; self.tabs[i].focus(); } None => self.launch(s, Tool::Sql, false, ctx) }
        }
        self.tend_consoles(ctx);
        ctx.request_repaint();
    }
    fn show_console(&mut self, s: &System, g: &Arc<Grant>, ctx: &Context) {
        if let Err(e) = self.start_console(s, g, ctx) { self.message = Some(e); return; }
        let Some(at) = self.consoles.of(s).map(|c| (c.way_in(), c.address())) else { return };
        let (way, at) = match at { (Ok(w), at) => (w, at), (Err(e), _) => { self.message = Some(e); return; } };
        self.opening = away(ctx, move || crate::system::open(std::path::Path::new(&way)).map_err(|e| format!("The browser couldn't be opened: {e}. The web console is at {at}")));
    }
}
