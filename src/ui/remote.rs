//! What the REST API can do: open terminals, read and capture their screens,
//! and run macros. Also macros started from the command line.
use super::{keys, macros::{self, Macro, Step}, terminal, App, Terminal, View};
use crate::api::{Answer, Call, Keys, Server};
use crate::term::session::Status;
use eframe::egui::Context;
use serde_json::{json, Value};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

/// How long a system may take to show its first screen, and a macro to finish.
pub(super) const OPENING: Duration = Duration::from_secs(60);
pub(super) const RUNNING: Duration = Duration::from_secs(600);

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Wait { Open, Macro }
/// A call that is answered once a terminal gets somewhere.
pub(super) struct Pending { pub tab: u64, pub wait: Wait, pub until: Instant, pub reply: Sender<Answer> }
#[derive(Default)]
pub struct Remote { server: Option<Server>, /// The port and tokens that didn't work, so they aren't tried again.
    failed: Option<(u16, Keys)>, pub(super) pending: Vec<Pending>, pub ai: super::ai::Ai }

fn no<T>(code: u16, why: impl Into<String>) -> Result<T, Answer> { Err(Answer::error(code, why)) }

/// The steps a request asks for: a saved macro by name, or a list of its own.
fn steps(body: &Value, saved: &[Macro]) -> Result<Macro, Answer> {
    let m = match (body.get("name").and_then(Value::as_str), body.get("steps")) {
        (Some(n), None) => return saved.iter().find(|m| m.name == n).cloned().ok_or_else(|| Answer::error(404, format!("There's no macro named {n}"))),
        (None, Some(s)) => Macro { name: "API steps".into(), steps: serde_json::from_value(s.clone()).map_err(|e| Answer::error(400, format!("The steps couldn't be read: {e}")))? },
        _ => return no(400, "Send either the name of a macro or a list of steps"),
    };
    if let Some(k) = m.steps.iter().find_map(|s| match s { Step::Key(k) if !keys::commands().iter().any(|c| c.0 == *k) || k == "copy" => Some(k), _ => None }) { return no(400, format!("There's no key named {k}")); }
    Ok(m)
}

impl App {
    /// Start, stop or restart the API to match the settings, then deal with its calls.
    /// This also keeps macros going in terminals that aren't on show.
    pub fn serve(&mut self, ctx: &Context) {
        let a = &self.cfg.api;
        let keys = Keys { api: a.on.then(|| a.token.clone()), ai: a.ai.then(|| a.ai_token.clone()) };
        let on = keys != Keys::default();
        if self.remote.server.as_ref().is_some_and(|s| s.port != a.port || s.keys != keys) { self.remote.server = None; self.remote.pending.clear(); }
        if on && self.remote.server.is_none() && self.remote.failed.as_ref() != Some(&(a.port, keys.clone())) {
            let wake = ctx.clone();
            match Server::start(a.port, &keys, move || wake.request_repaint()) { Ok(s) => self.remote.server = Some(s), Err(e) => { self.message = Some(e); self.remote.failed = Some((a.port, keys)); } }
        }
        if !on { self.remote.failed = None; }
        let calls: Vec<Call> = self.remote.server.iter().flat_map(|s| s.calls.try_iter()).collect();
        for c in calls {
            let reply = c.reply.clone();
            if c.path == "/mcp" { if let Some(a) = self.mcp(c, ctx) { let _ = reply.send(a); } continue; }
            match self.call(c, ctx) { Ok(Some(a)) | Err(a) => { let _ = reply.send(a); } Ok(None) => {} }
        }
        for t in &mut self.tabs { if let View::Terminal(v) = &mut t.view { v.tick(ctx); } }
        self.settle(ctx);
        self.rest();
        self.tend_consoles(ctx);
    }
    pub(super) fn terminal(&mut self, id: u64) -> Option<&mut Terminal> { self.tabs.iter_mut().find(|t| t.id == id).and_then(|t| match &mut t.view { View::Terminal(v) => Some(&mut **v), _ => None }) }
    /// Take the API's settings from the command line instead.
    pub fn serve_only(&mut self, port: Option<u16>, token: Option<String>) -> Result<(), String> {
        let a = &mut self.cfg.api;
        // AI tools need someone to sign on and to ask.
        (a.on, a.ai) = (true, false);
        if let Some(p) = port { a.port = p; }
        if let Some(t) = token.filter(|t| !t.is_empty()) { a.token = t; }
        if a.token.is_empty() { Err("The API needs a token. Turn it on in Halyard's Preferences, or set HALYARD_TOKEN.".into()) } else { Ok(()) }
    }
    /// The port the API is on, or why it isn't.
    pub fn serving(&mut self) -> Result<u16, String> { self.remote.server.as_ref().map(|s| s.port).ok_or_else(|| self.message.take().unwrap_or("The API didn't start".into())) }
    /// Answer the calls whose terminals are ready, or never will be.
    fn settle(&mut self, ctx: &Context) {
        for p in std::mem::take(&mut self.remote.pending) {
            let late = Instant::now() > p.until;
            let answer = match self.terminal(p.tab) {
                None => Some(Answer::error(409, "The terminal was closed")),
                Some(t) => match (t.trouble(), p.wait) {
                    (Some(why), Wait::Open) => { self.forget(p.tab); Some(Answer::error(409, why)) }
                    (Some(why), Wait::Macro) => { t.outcome = None; Some(Answer::error(409, why)) }
                    (None, Wait::Open) if t.ready() => Some(Answer::Json(201, describe(p.tab, t))),
                    (None, Wait::Open) if late => { self.forget(p.tab); Some(Answer::error(504, "The system didn't show a screen in time")) }
                    (None, Wait::Macro) => match t.outcome.take() {
                        Some(Ok(())) => Some(Answer::Json(200, screen(t))),
                        Some(Err(why)) => { let mut v = screen(t); v["error"] = why.into(); Some(Answer::Json(409, v)) }
                        None if !t.playing() => Some(Answer::error(409, "The macro was interrupted")),
                        None if late => { t.halt(); Some(Answer::error(504, "The macro took more than ten minutes, so it was stopped")) }
                        None => None,
                    },
                    _ => None,
                },
            };
            match answer { Some(a) => { let _ = p.reply.send(a); } None => { ctx.request_repaint_after(Duration::from_millis(100)); self.remote.pending.push(p); } }
        }
    }
    pub(super) fn forget(&mut self, id: u64) { if let Some(i) = self.tabs.iter().position(|t| t.id == id) { self.tabs.remove(i); if self.active > i || self.active >= self.tabs.len() { self.active = self.active.saturating_sub(1); } } }

    /// Open a terminal for the API, without taking the user away from the tab they're in.
    pub fn open_remote(&mut self, name: &str, ctx: &Context) -> Result<u64, String> {
        let mut s = self.cfg.systems.iter().find(|s| s.title().eq_ignore_ascii_case(name.trim())).cloned().ok_or_else(|| format!("There's no system named {name}"))?;
        // Nobody may be there to fill in Halyard's own form, so use the system's screen.
        s.sign_on &= self.shared.get(&s).is_some();
        let was = (!self.tabs.is_empty()).then_some(self.active);
        self.add(View::Terminal(Box::new(Terminal::open(s, ctx))));
        let id = self.next;
        if let Some(i) = was { self.active = i; }
        Ok(id)
    }
    /// Deal with one call. `None` means it will be answered later.
    fn call(&mut self, c: Call, ctx: &Context) -> Result<Option<Answer>, Answer> {
        let parts: Vec<&str> = c.path.split('/').skip(1).collect();
        let ok = |v: Value| Ok(Some(Answer::Json(200, v)));
        match (c.method.as_str(), &parts[..]) {
            ("GET", ["v1", "systems"]) => ok(json!(self.cfg.systems.iter().map(|s| json!({ "name": s.title(), "host": s.host })).collect::<Vec<_>>())),
            ("GET", ["v1", "macros"]) => ok(json!(self.cfg.terminal.macros.iter().map(|m| json!({ "name": m.name, "steps": m.steps })).collect::<Vec<_>>())),
            ("GET", ["v1", "sessions"]) => ok(json!(self.tabs.iter().filter_map(|t| match &t.view { View::Terminal(v) => Some(describe(t.id, v)), _ => None }).collect::<Vec<_>>())),
            ("POST", ["v1", "sessions"]) => {
                let Some(name) = c.body.get("system").and_then(Value::as_str) else { return no(400, "Send the name of a system, as {\"system\": \"NAME\"}") };
                let tab = self.open_remote(name, ctx).map_err(|e| Answer::error(404, e))?;
                self.remote.pending.push(Pending { tab, wait: Wait::Open, until: Instant::now() + OPENING, reply: c.reply });
                Ok(None)
            }
            (method, ["v1", "sessions", id, rest @ ..]) => {
                let id: u64 = id.parse().map_err(|_| Answer::error(404, "There's no session with that id"))?;
                let saved = self.cfg.terminal.macros.clone();
                let Some(t) = self.terminal(id) else { return no(404, "There's no session with that id") };
                match (method, rest) {
                    ("GET", []) => { let v = describe(id, t); ok(v) }
                    ("DELETE", []) => { self.forget(id); ok(json!({ "closed": id })) }
                    ("GET", ["screen"]) => { let v = screen(t); ok(v) }
                    ("GET", ["screenshot"]) => {
                        if !t.live() { return no(409, "The terminal isn't connected"); }
                        let (s, system) = (t.screen(), t.system.clone());
                        let (look, theme) = (self.cfg.look(&system).clone(), self.cfg.theme(Some(&system)).to_string());
                        // Drawing takes a moment, so don't hold up the window.
                        std::thread::spawn(move || { let _ = c.reply.send(terminal::picture(&s, &look, &theme).map_or_else(|e| Answer::error(500, e), Answer::Png)); });
                        Ok(None)
                    }
                    ("POST", ["macro"]) => {
                        let m = steps(&c.body, &saved)?;
                        let hidden = match c.body.get("hidden") { None => vec![], Some(h) => serde_json::from_value(h.clone()).map_err(|_| Answer::error(400, "\"hidden\" must be a list of text"))? };
                        t.start(&m, hidden).map_err(|e| Answer::error(409, e))?;
                        self.remote.pending.push(Pending { tab: id, wait: Wait::Macro, until: Instant::now() + RUNNING, reply: c.reply });
                        Ok(None)
                    }
                    (_, [] | ["screen" | "screenshot" | "macro"]) => no(405, "That method doesn't work here"),
                    _ => no(404, "There's nothing at that address"),
                }
            }
            (_, ["v1", "systems" | "macros" | "sessions"]) => no(405, "That method doesn't work here"),
            _ => no(404, "There's nothing at that address"),
        }
    }

    /// Run one macro in a new terminal, for the command line. Returns a
    /// picture of the last screen too.
    pub fn run_macro(&mut self, system: &str, name: &str, hidden: Vec<String>, mut frame: impl FnMut(&mut App)) -> Result<Vec<u8>, String> {
        let ctx = Context::default();
        let m = self.cfg.terminal.macros.iter().find(|m| m.name == name).cloned().ok_or_else(|| format!("There's no macro named {name}"))?;
        let id = self.open_remote(system, &ctx)?;
        let until = Instant::now() + OPENING;
        loop {
            frame(self);
            let t = self.terminal(id).ok_or("The terminal was closed")?;
            if let Some(why) = t.trouble() { return Err(why); }
            if t.ready() { break; }
            if Instant::now() > until { return Err("The system didn't show a screen in time".into()); }
        }
        let t = self.terminal(id).ok_or("The terminal was closed")?;
        t.start(&m, hidden)?;
        let until = Instant::now() + RUNNING;
        loop {
            frame(self);
            let t = self.terminal(id).ok_or("The terminal was closed")?;
            let done = t.outcome.take();
            if done.is_none() { if let Some(why) = t.trouble() { return Err(why); } }
            if let Some(r) = done {
                r?;
                let (s, system) = (t.screen(), t.system.clone());
                return terminal::picture(&s, self.cfg.look(&system), self.cfg.theme(Some(&system)));
            }
            if Instant::now() > until { return Err("The macro took more than ten minutes, so it was stopped".into()); }
        }
    }
}
fn describe(id: u64, t: &Terminal) -> Value {
    let status = match t.status() { Status::Idle => "waiting for sign-on", Status::Connecting => "connecting", Status::Connected => "connected", Status::Untrusted { .. } => "certificate not trusted", Status::Closed(_) => "closed" };
    json!({ "id": id, "system": t.system.title(), "device": t.device(), "status": status })
}
/// The text on a terminal's screen. Hidden input is left out, and places count from 1.
pub(super) fn screen(t: &Terminal) -> Value {
    let s = t.screen();
    let (r, c) = s.row_col(s.cursor);
    json!({ "rows": s.rows, "columns": s.cols, "cursor": { "row": r + 1, "column": c + 1 }, "locked": s.locked, "heading": macros::heading(&s), "text": t.text().split('\n').collect::<Vec<_>>() })
}
