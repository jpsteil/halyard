//! Terminal tab: draws the display and turns input into operator actions.
use super::signon::{Gate, Grant};
use super::theme::{self, palette, primary};
use super::{keys::{self, Do}, macros::{self, Macro, Next, Player, Recorder, Step}};
use crate::config::{Cursor, Look, System, TerminalSettings};
use crate::term::{screen::{KeyError, Screen}, session::{Options, Session, Status}, stream::Aid};
use eframe::egui::*;
use std::collections::VecDeque;
use std::sync::{mpsc::{channel, Receiver}, Arc};
use crate::net::Error;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub enum Act { Copy, Char(char), Send(Aid), Move(isize, isize), Tab, BackTab, Home, End, Back, Del, EraseEof, EraseInput, Insert, FieldExit, FieldMinus, Dup, Paste(String) }

/// Signing on before a session opens. The sign-on server is asked first: a wrong
/// password shouldn't use up tries on the session too.
pub struct Entry { pub gate: Gate, checking: Option<Receiver<Result<Arc<Grant>, Error>>>, pub error: Option<String>, untrusted: Option<(String, String)>, weaker: Option<(u8, u8)>, /// The last shared sign-on tried, so each is tried by itself only once.
    offered: Option<Arc<Grant>> }
impl Entry {
    pub fn new(s: &System, private: bool) -> Entry { Entry { gate: Gate::new(s, private), checking: None, error: None, untrusted: None, weaker: None, offered: None } }
    pub fn busy(&self) -> bool { self.checking.is_some() }
    /// Try the system's shared sign-on.
    pub fn offer(&mut self, g: &Arc<Grant>, s: &System, ctx: &Context) {
        if self.offered.as_ref().is_some_and(|o| Arc::ptr_eq(o, g)) { return; }
        self.offered = Some(g.clone());
        if self.checking.is_none() && self.untrusted.is_none() && self.weaker.is_none() && self.gate.take(g, s) { self.check(s, ctx); }
    }
    fn check(&mut self, s: &System, ctx: &Context) {
        let (l, g) = self.gate.login(s);
        let ((tx, rx), ctx) = (channel(), ctx.clone());
        self.error = None;
        self.checking = Some(rx);
        std::thread::spawn(move || { let _ = tx.send(g.sign_on(&l).map(|_| g)); ctx.request_repaint(); });
    }
    /// The sign-on, once the system has accepted it.
    pub fn poll(&mut self) -> Option<Arc<Grant>> {
        let r = self.checking.as_ref().and_then(|c| c.try_recv().ok())?;
        self.checking = None;
        match r {
            Ok(g) => { self.gate.connected(); return Some(g); }
            Err(Error::Untrusted { fingerprint, reason }) => self.untrusted = Some((fingerprint, reason)),
            Err(Error::Weaker { was, now }) => self.weaker = Some((was, now)),
            Err(e) => self.error = Some(e.to_string()),
        }
        None
    }
    /// Ask who is signing on. Returns a certificate the user accepted.
    pub fn enter(&mut self, ui: &mut Ui, s: &mut System, why: &str) -> Option<String> {
        let ctx = ui.ctx().clone();
        if let Some((f, r)) = self.untrusted.clone() {
            let ok = trust(ui, s.title(), &f, &r);
            if let Some(f) = &ok { self.untrusted = None; s.pin = f.clone(); self.check(s, &ctx); }
            return ok;
        }
        if let Some((was, now)) = self.weaker {
            if let Some(yes) = weaker(ui, s.title(), was, now) {
                self.weaker = None;
                if yes { s.level = Some(now); self.check(s, &ctx); } else { self.gate.decline(); }
            }
            return None;
        }
        if self.gate.form(ui, s, self.checking.is_some(), self.error.as_deref(), why) { self.check(s, &ctx); }
        None
    }
}

pub struct Terminal {
    pub system: System,
    entry: Entry,
    session: Session,
    /// Whether this session uses TLS; `system` may be edited while it runs.
    tls: bool,
    /// Keys typed while the host was busy.
    queue: VecDeque<Act>,
    notice: Option<(String, Instant)>,
    select: Option<((usize, usize), (usize, usize))>,
    /// The Ctrl key being held by itself.
    ctrl_alone: Option<Key>,
    /// The last key was a command, so the text it types isn't wanted.
    swallow: bool,
    wheel: Wheel,
    want_focus: bool,
    recorder: Option<Recorder>, player: Option<Player>,
    /// How the last macro ended, for whoever is waiting for it.
    pub outcome: Option<Result<(), String>>,
    /// A finished recording: its name so far, and whether the box has had focus.
    naming: Option<(Macro, bool)>,
    /// A macro to keep, for the app to save.
    pub recorded: Option<Macro>,
    settings: TerminalSettings, look: Look,
}

/// How far the wheel has turned towards another page, and when it last did.
#[derive(Default)]
struct Wheel { turned: f32, last: Option<Instant>, /// It has pressed a page key that hasn't been answered yet.
    asked: bool }

/// Whether a list on the screen has more to come, as "More..." or a plus sign at
/// its end says, or has ended. Nothing means the screen doesn't say.
fn more(rows: &[String]) -> Option<bool> {
    rows.iter().rev().find_map(|r| {
        let (t, width) = (r.trim_end(), r.chars().count());
        let end = t.chars().count();
        if end * 2 <= width { return None; }
        // Leaders, as in "Library . . .", have spaces between them.
        let word = t.rsplit("  ").next().unwrap_or_default().trim();
        if word.len() > 3 && word.ends_with("...") || end + 4 >= width && t.ends_with(" +") { return Some(true); }
        matches!(t.trim(), "Bottom" | "Ende" | "Fin" | "Final" | "Fine").then_some(false)
    })
}

/// Function keys the host has printed on the screen, such as "F3=Exit".
fn key_legend(rows: &[String]) -> Vec<(u8, String)> {
    let mut out: Vec<(u8, String)> = vec![];
    for row in rows.iter().rev().take(6).rev() {
        let c: Vec<char> = row.chars().collect();
        let mut i = 0;
        while i < c.len() {
            let digits = c[i + 1..].iter().take(2).take_while(|d| d.is_ascii_digit()).count();
            let starts = c[i] == 'F' && (i == 0 || !c[i - 1].is_alphanumeric()) && digits > 0 && c.get(i + 1 + digits) == Some(&'=');
            if !starts { i += 1; continue; }
            let n: u8 = c[i + 1..=i + digits].iter().collect::<String>().parse().unwrap_or(0);
            i += digits + 2;
            let mut label = String::new();
            while i < c.len() && !(c[i] == ' ' && c.get(i + 1).is_none_or(|x| *x == ' ')) { label.push(c[i]); i += 1; }
            if (1..=24).contains(&n) && !label.trim().is_empty() && !out.iter().any(|o| o.0 == n) { out.push((n, label.trim().to_string())); }
        }
    }
    out
}

impl Terminal {
    pub fn open(system: System, ctx: &Context) -> Terminal {
        let entry = Entry::new(&system, false);
        let mut t = Terminal { tls: system.tls, session: Session::idle(), entry, system, queue: VecDeque::new(), notice: None, select: None, ctrl_alone: None, swallow: false, wheel: Wheel::default(), want_focus: true, recorder: None, player: None, outcome: None, naming: None, recorded: None, settings: Default::default(), look: Default::default() };
        if !t.system.sign_on { t.connect(None, ctx); }
        t
    }
    /// Start the session, signed on if there's a sign-on to use.
    fn connect(&mut self, sign_on: Option<Arc<Grant>>, ctx: &Context) {
        let s = &self.system;
        let o = Options { host: s.host.clone(), port: s.port, tls: s.tls, pin: s.pin.clone(), device: s.device.clone(), wide: s.wide, keyboard: s.keyboard.clone(), sign_on: sign_on.and_then(|g| g.terminal()) };
        let ctx = ctx.clone();
        self.tls = o.tls;
        self.session = Session::start(o, move || ctx.request_repaint());
        self.want_focus = true;
    }
    /// The sign-on this tab uses or is asking for, if it isn't left to the system's own screen.
    pub fn gate(&mut self) -> Option<(&System, &mut Gate)> { self.system.sign_on.then_some((&self.system, &mut self.entry.gate)) }
    #[cfg(test)]
    pub fn page(&self) -> u16 { self.session.lock().display.screen.page }
    /// As if the system had reported an error.
    #[cfg(test)]
    pub fn fail(&self) { let s = &mut self.session.lock().display.screen; s.error = Some("Function key not allowed.".into()); s.locked = true; }
    fn idle(&self) -> bool { self.session.lock().status == Status::Idle }
    /// Use the system's shared sign-on, if this tab is waiting for one.
    pub fn offer(&mut self, g: &Arc<Grant>, ctx: &Context) {
        if self.system.sign_on && self.idle() { self.entry.offer(g, &self.system, ctx); }
    }
    pub fn poll(&mut self, ctx: &Context) { if let Some(g) = self.entry.poll() { self.connect(Some(g), ctx); } }
    fn enter(&mut self, ui: &mut Ui) -> Option<String> {
        let pin = self.entry.enter(ui, &mut self.system, "To open a terminal, and for this system's other tabs");
        let e = &self.entry;
        if pin.is_none() && !e.busy() && e.untrusted.is_none() && e.weaker.is_none() { let ctx = ui.ctx().clone(); ui.vertical_centered(|ui| { ui.add_space(18.0); if ui.button("Use the system's own sign-on screen").clicked() { self.connect(None, &ctx); } }); }
        pin
    }
    pub fn focus(&mut self) { self.want_focus = true; }
    pub fn live(&self) -> bool { matches!(self.session.lock().status, Status::Connected) }
    /// Whether someone seems to be signed on. The system doesn't say, but a
    /// sign-on screen asks for a password and others hardly ever do.
    pub fn in_use(&self) -> bool {
        if !self.live() { return false; }
        let g = self.session.lock();
        let s = &g.display.screen;
        !macros::hidden_anywhere(s) && (0..s.rows).any(|r| !s.row_text(r).trim().is_empty())
    }
    /// What the screen says. Hidden input is left out.
    pub fn text(&self) -> String { let g = self.session.lock(); let s = &g.display.screen; (0..s.rows).map(|r| s.row_text(r).trim_end().to_string()).collect::<Vec<_>>().join("\n") }
    fn note(&mut self, s: &str) { self.notice = Some((s.into(), Instant::now())); }

    fn apply(&mut self, a: Act) {
        self.select = None;
        let mut g = self.session.lock();
        let s = &mut g.display.screen;
        let step = {
            let hidden = self.recorder.is_some() && macros::hidden_here(s);
            match &a {
                Act::Copy => None,
                Act::Char(_) | Act::Back | Act::Del if hidden => Some(Step::Hidden),
                Act::Paste(_) if macros::hidden_anywhere(s) => Some(Step::Hidden),
                Act::Char(c) => Some(Step::Type(c.to_string())),
                Act::Paste(t) => Some(Step::Paste(t.clone())),
                a => keys::command_for(a).map(Step::Key),
            }
        }.zip(self.recorder.as_mut());
        let r: Result<bool, KeyError> = match a {
            Act::Copy => Ok(false),
            Act::Char(c) => s.type_char(c),
            Act::Send(aid) => { if let Some((x, rec)) = step { rec.add(s, x, true); } drop(g); self.session.press(aid); return; }
            Act::Move(r, c) => { s.move_cursor(r, c); Ok(false) }
            Act::Tab => { s.next_field(); Ok(false) }
            Act::BackTab => { s.prev_field(); Ok(false) }
            Act::Home => { s.cursor = s.home_position(); Ok(false) }
            Act::End => { s.end_of_field(); Ok(false) }
            Act::Back => s.backspace().map(|_| false),
            Act::Del => s.delete().map(|_| false),
            Act::EraseEof => s.erase_eof().map(|_| false),
            Act::EraseInput => { s.erase_input(); Ok(false) }
            Act::Insert => { s.insert = !s.insert; Ok(false) }
            Act::FieldExit => s.field_exit(),
            Act::FieldMinus => s.field_minus(),
            Act::Dup => s.dup(),
            Act::Paste(t) => if s.paste(&t) == 0 { Err(KeyError::Protected) } else { Ok(false) },
        };
        // A refused key isn't part of a macro. Some keys also send the screen.
        if let (Some((x, rec)), Ok(sends)) = (step, &r) { rec.add(s, x, *sends); }
        drop(g);
        match r {
            Ok(true) => { self.session.press(Aid::Enter); }
            Ok(false) => {}
            Err(e) => { self.queue.clear(); self.note(e.message()); if self.player.is_some() { self.finish(Err(format!("Macro stopped: {}", e.message()))); } }
        }
    }
    fn finish(&mut self, r: Result<(), String>) {
        let name = self.player.take().map(|p| p.name).unwrap_or_default();
        match &r { Ok(()) => self.note(&format!("Played {name}")), Err(why) => { let why = why.clone(); self.note(&why) } }
        self.outcome = Some(r);
    }
    /// Play a macro with nobody watching. Its end is left in `outcome`.
    pub fn start(&mut self, m: &Macro, hidden: Vec<String>) -> Result<(), String> {
        if self.recorder.is_some() || self.player.is_some() || !self.queue.is_empty() { return Err("This terminal is busy with another macro".into()); }
        if !self.live() { return Err("The terminal isn't connected".into()); }
        (self.player, self.outcome, self.notice) = (Some(Player::unattended(m, hidden)), None, None);
        Ok(())
    }
    pub fn halt(&mut self) { self.queue.clear(); if self.player.is_some() { self.finish(Err("Macro stopped".into())); } self.outcome = None; }
    pub fn playing(&self) -> bool { self.player.is_some() }
    /// Keep a macro going, even while another tab is on show.
    pub fn tick(&mut self, ctx: &Context) { if self.player.is_some() && self.live() { self.run_queue(ctx); } }
    pub fn status(&self) -> Status { self.session.lock().status.clone() }
    pub fn device(&self) -> String { self.session.lock().device.clone() }
    pub fn screen(&self) -> Screen { self.session.lock().display.screen.clone() }
    /// Whether the system has shown a screen and is waiting for input.
    pub fn ready(&self) -> bool { let g = self.session.lock(); let s = &g.display.screen; g.status == Status::Connected && !s.locked && (0..s.rows).any(|r| !s.row_text(r).trim().is_empty()) }
    /// Why this terminal can't go on without someone doing something, if it can't.
    pub fn trouble(&self) -> Option<String> {
        match self.status() {
            Status::Closed(why) => Some(format!("The terminal is disconnected. {why}")),
            Status::Untrusted { reason, .. } => Some(format!("This system's certificate isn't trusted yet. Open a terminal in Halyard's window to check it. {reason}")),
            Status::Idle if self.entry.untrusted.is_some() || self.entry.weaker.is_some() => Some("Halyard needs you to check this system's security. Open a terminal in its window.".into()),
            Status::Idle => self.entry.error.clone(),
            _ => None,
        }
    }
    pub fn play(&mut self, name: &str) {
        self.want_focus = true;
        if self.recorder.is_some() { return self.note("Stop recording before playing a macro"); }
        let Some(m) = self.settings.macros.iter().find(|m| m.name == name) else { return self.note(&format!("There's no macro named {name}")) };
        self.player = Some(Player::new(m));
        self.queue.clear();
        self.notice = None;
    }
    /// Take the macro as far as it can go. Returns true when it has queued something.
    fn advance(&mut self, ctx: &Context) -> bool {
        let g = self.session.lock();
        let Some(p) = &mut self.player else { return false };
        let next = p.next(&g.display.screen);
        drop(g);
        match next {
            Next::Pause => false,
            Next::Wait => { ctx.request_repaint_after(Duration::from_millis(100)); false }
            Next::Done => { self.finish(Ok(())); false }
            Next::Stop(why) => { self.finish(Err(why)); false }
            Next::Do(s) => {
                match s {
                    Step::Type(t) => self.queue.extend(t.chars().map(Act::Char)),
                    Step::Paste(t) => self.queue.push_back(Act::Paste(t)),
                    Step::Cursor(r, c) => { let s = &mut self.session.lock().display.screen; if r < s.rows && c < s.cols { s.cursor = r * s.cols + c; } }
                    Step::Key(k) => match keys::act(&k) { Some(Do::Act(a)) => self.queue.push_back(a), Some(Do::Attention) => self.session.attention(), Some(Do::SystemRequest) => self.session.system_request(), Some(Do::Reset) => self.session.lock().display.reset(), _ => {} },
                    Step::Screen(_) | Step::Hidden => {}
                }
                true
            }
        }
    }
    fn run_queue(&mut self, ctx: &Context) {
        loop {
            let g = self.session.lock();
            let (locked, error) = (g.display.screen.locked, g.display.screen.error.is_some());
            drop(g);
            if error && self.queue.is_empty() && self.player.as_mut().is_some_and(Player::resets) { self.session.lock().display.reset(); continue; }
            if error { self.queue.clear(); if self.player.is_some() { self.finish(Err("Macro stopped: the system reported an error".into())); } }
            if locked { return; }
            let Some(a) = self.queue.pop_front() else { if self.advance(ctx) { continue; } return };
            self.apply(a);
        }
    }

    /// Run a command from the keyboard or a menu.
    fn command(&mut self, d: Do, ctx: &Context) {
        if let Some(p) = &mut self.player {
            match d {
                Do::Reset | Do::Attention => { self.queue.clear(); self.finish(Err("Macro stopped".into())); if d == Do::Reset { self.session.lock().display.reset(); } return; }
                // Enter says the hidden value is in; the macro goes on from there.
                Do::Act(Act::Send(Aid::Enter)) if p.paused => { p.paused = false; return; }
                Do::Act(Act::Send(_)) | Do::Macro(_) | Do::SystemRequest => return,
                _ if !p.paused => return,
                _ => {}
            }
        }
        match d {
            Do::Act(Act::Copy) => self.copy(ctx),
            Do::Act(a) => self.queue.push_back(a),
            Do::Reset => self.reset(),
            Do::Attention | Do::SystemRequest => {
                if let Some(r) = &mut self.recorder { r.add(&self.session.lock().display.screen, Step::Key(if d == Do::Attention { "attention" } else { "system-request" }.into()), true); }
                if d == Do::Attention { self.session.attention() } else { self.session.system_request() }
            }
            Do::Macro(n) => self.play(&n),
        }
    }
    fn keyboard(&mut self, ui: &Ui) {
        let events = ui.input(|i| i.events.clone());
        let ctx = ui.ctx().clone();
        for e in events {
            // Typing would get mixed up with a macro, except while it waits for some.
            let held = self.player.as_ref().is_some_and(|p| !p.paused);
            match e {
                Event::Text(_) if self.swallow || held => {}
                Event::Text(t) => self.queue.extend(t.chars().map(Act::Char)),
                Event::Paste(t) => if !held { self.queue.push_back(Act::Paste(t)) },
                Event::Copy | Event::Cut => { self.ctrl_alone = None; self.copy(&ctx); }
                // Tapping Ctrl by itself is Reset, as 5250 users expect.
                Event::Key { key: key @ (Key::ControlLeft | Key::ControlRight), pressed, .. } => {
                    if pressed { self.ctrl_alone = Some(key) } else if self.ctrl_alone.take() == Some(key) {
                        if let Some(d) = keys::lookup(&self.settings.keys, tapped(key)).and_then(|c| keys::act(&c)) { self.command(d, &ctx); }
                    }
                }
                Event::PointerButton { .. } | Event::MouseWheel { .. } => self.ctrl_alone = None,
                Event::Key { key, pressed: true, modifiers: m, .. } => {
                    self.ctrl_alone = None;
                    self.swallow = false;
                    if keys::types(key) && !m.ctrl && !m.alt { continue; }
                    let Some(d) = keys::lookup(&self.settings.keys, &keys::chord(key, m)).and_then(|c| keys::act(&c)) else { continue };
                    self.swallow = keys::types(key);
                    self.command(d, &ctx);
                }
                _ => {}
            }
        }
    }
    /// Turning the wheel presses Page Up or Page Down, once for each answer from the system.
    fn wheel(&mut self, ui: &Ui, over: bool) {
        let g = self.session.lock();
        let (locked, error) = (g.display.screen.locked, g.display.screen.error.clone());
        drop(g);
        if self.wheel.asked && (error.is_some() || !locked) {
            self.wheel.asked = false;
            // Not every screen has pages. It shouldn't take Reset to go on after turning a wheel. A macro being recorded needs to know, though.
            if let Some(e) = error.as_ref().filter(|_| self.recorder.is_none()) { self.session.lock().display.reset(); self.note(e.trim()); }
        }
        let (turned, down) = ui.input(|i| (i.events.iter().filter_map(|e| match e {
            // Momentum goes on long after the fingers have left.
            Event::MouseWheel { unit, delta, source, modifiers, .. } if *source != MouseWheelSource::Momentum && !modifiers.any() => Some(match unit { MouseWheelUnit::Point => delta.y / 80.0, _ => delta.y }),
            _ => None,
        }).sum::<f32>(), i.pointer.any_down()));
        if turned == 0.0 || !over || down { return; }
        if self.wheel.last.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) || self.wheel.turned * turned < 0.0 { self.wheel.turned = 0.0; }
        self.wheel.last = Some(Instant::now());
        self.wheel.turned += turned;
        // A little short of a whole turn, for what fractions add up to.
        if self.wheel.turned.abs() < 0.99 { return; }
        let back = self.wheel.turned > 0.0;
        self.wheel.turned = 0.0;
        if locked || self.player.is_some() || !self.queue.is_empty() { return; }
        let g = self.session.lock();
        let s = &g.display.screen;
        let (more, typed, sign_on) = (more(&(0..s.rows).map(|r| s.row_text(r)).collect::<Vec<_>>()), s.fields.iter().any(|f| !f.bypass() && f.mdt()), macros::hidden_anywhere(s));
        drop(g);
        if sign_on || more == Some(false) && !back { return; }
        // A page key also sends what's been typed, which is fine in a list but may not be elsewhere.
        if more.is_none() && typed { return self.note("Use Page Up or Page Down here, as they also send what's been typed"); }
        self.select = None;
        self.wheel.asked = true;
        self.apply(Act::Send(if back { Aid::PageUp } else { Aid::PageDown }));
        ui.ctx().request_repaint();
    }
    fn reset(&mut self) { self.queue.clear(); self.notice = None; self.session.lock().display.reset(); }
    fn copy(&mut self, ctx: &Context) {
        if let Some((a, b)) = self.select {
            ctx.copy_text(self.session.lock().display.screen.text_in(a, b));
            self.note("Copied");
        }
    }

    pub fn show(&mut self, ui: &mut Ui, settings: &TerminalSettings, look: &Look) -> Option<String> {
        self.settings.clone_from(settings);
        self.look.clone_from(look);
        let id = ui.scope_id().with("terminal");
        let status = self.session.lock().status.clone();
        let mut pin = None;
        if status == Status::Connected { Panel::bottom(id.with("keys")).exact_size(42.0).frame(Frame::new().fill(palette(ui.ctx()).bg).inner_margin(Margin::symmetric(12, 6))).show(ui, |ui| self.keys(ui)); }
        let bg = if status == Status::Connected { theme::tube(&palette(ui.ctx()), look).bg } else { palette(ui.ctx()).screen };
        self.name_macro(ui.ctx());
        CentralPanel::default().frame(Frame::new().fill(bg).inner_margin(12)).show(ui, |ui| match &status {
            Status::Idle => pin = self.enter(ui),
            Status::Connected => self.canvas(ui, id),
            Status::Connecting => centered(ui, |ui| { ui.spinner(); ui.label(format!("Connecting to {}", self.system.title())); }),
            Status::Closed(why) => {
                let why = why.clone();
                centered(ui, |ui| {
                    ui.heading("Disconnected");
                    theme::dim(ui, why);
                    if primary(ui, "Reconnect").clicked() { let ctx = ui.ctx().clone(); self.reopen(&ctx); }
                });
            }
            Status::Untrusted { fingerprint, reason } => pin = trust(ui, self.system.title(), fingerprint, reason),
        });
        if let Some(f) = pin.as_ref().filter(|_| !matches!(status, Status::Idle)) { self.system.pin = f.clone(); let ctx = ui.ctx().clone(); self.reopen(&ctx); }
        pin
    }
    /// Start again. The next frame offers the shared sign-on, if there is one.
    fn reopen(&mut self, ctx: &Context) { *self = Terminal::open(self.system.clone(), ctx); }

    fn canvas(&mut self, ui: &mut Ui, id: Id) {
        let t = theme::tube(&palette(ui.ctx()), &self.look);
        let area = ui.available_rect_before_wrap();
        let resp = ui.interact(area, id, Sense::click_and_drag());
        if std::mem::take(&mut self.want_focus) || resp.clicked() { resp.request_focus(); }
        ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true }));
        if resp.has_focus() {
            self.keyboard(ui);
            // The status bar is drawn first, so draw again to show the result of a key.
            if ui.input(|i| !i.events.is_empty()) { ui.ctx().request_repaint(); }
        }
        self.wheel(ui, resp.hovered());
        self.run_queue(ui.ctx());

        let mut g = self.session.lock();
        if std::mem::take(&mut g.display.screen.alarm) { ui.ctx().send_viewport_cmd(ViewportCommand::RequestUserAttention(UserAttentionType::Informational)); }
        let s = g.display.screen.clone();
        drop(g);
        let grid = Grid::fit(ui.ctx(), area, &s, self.look.size);
        let (origin, cell) = (grid.origin, grid.cell);
        let hit = |q: Pos2| {
            let v = (q - origin) / cell;
            ((v.y.max(0.0) as usize).min(s.rows - 1), (v.x.max(0.0) as usize).min(s.cols - 1))
        };
        if resp.drag_started() { if let Some(q) = ui.input(|i| i.pointer.press_origin()) { self.select = Some((hit(q), hit(q))); } }
        if resp.dragged() { if let (Some(sel), Some(q)) = (&mut self.select, resp.interact_pointer_pos()) { sel.1 = hit(q); } }
        if resp.clicked() {
            self.select = None;
            if let Some(q) = resp.interact_pointer_pos() { let (r, c) = hit(q); if self.player.is_none() { let g = &mut self.session.lock().display.screen; if let Some(rec) = &mut self.recorder { rec.add(g, Step::Cursor(r, c), false); } g.cursor = r * s.cols + c; } ui.ctx().request_repaint(); }
        }
        let paint = ui.painter_at(area);
        let any_blink = draw(&paint, &grid, &s, &t, self.look.cursor, resp.has_focus(), self.select);
        if any_blink { ui.ctx().request_repaint_after(Duration::from_millis(300)); }
        // Screen text for assistive technology.
        let all = || (0..s.rows).map(|r| s.row_text(r).trim_end().to_string()).collect::<Vec<_>>().join("\n");
        resp.widget_info(|| WidgetInfo::labeled(Role::Terminal, true, all()));
    }

    /// Actions the current screen offers.
    fn keys(&mut self, ui: &mut Ui) {
        let g = self.session.lock();
        let s = &g.display.screen;
        let rows: Vec<String> = (0..s.rows).map(|r| s.row_text(r)).collect();
        let (locked, error) = (s.locked, s.error.is_some());
        drop(g);
        ui.horizontal_centered(|ui| {
            if error {
                if ui.button("Reset").on_hover_text("Ctrl").clicked() { self.reset(); self.want_focus = true; }
                return;
            }
            ScrollArea::horizontal().id_salt("keys").show(ui, |ui| for (n, label) in key_legend(&rows) {
                let text = RichText::new(format!("F{n}  {label}")).size(13.0);
                if ui.add_enabled(!locked, Button::new(text).min_size(vec2(0.0, 28.0))).clicked() { let ctx = ui.ctx().clone(); self.command(Do::Act(Act::Send(Aid::F(n))), &ctx); self.run_queue(&ctx); self.want_focus = true; }
            });
        });
    }

    /// What is happening now, for the app's status bar.
    pub fn status_left(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        if self.notice.as_ref().is_some_and(|n| n.1.elapsed() > Duration::from_secs(4)) { self.notice = None; }
        let g = self.session.lock();
        let (status, locked, error) = (g.status.clone(), g.display.screen.locked, g.display.screen.error.is_some());
        drop(g);
        match status {
            Status::Idle => { theme::status(ui, if self.entry.checking.is_some() { "Signing on" } else { "Not signed on" }, p.dim); }
            Status::Connecting => { theme::status_busy(ui); theme::status(ui, "Connecting", p.dim); }
            Status::Closed(_) => { theme::status(ui, "Disconnected", p.bad); }
            Status::Untrusted { .. } => { theme::status(ui, "Certificate needs your approval", p.accent); }
            Status::Connected => if let Some((n, _)) = &self.notice {
                theme::status(ui, n, p.accent);
                ui.ctx().request_repaint_after(Duration::from_secs(1));
            } else if error { theme::status(ui, "Press Reset to continue", p.bad); }
            else if let Some(m) = &self.player { theme::status(ui, &if m.paused { format!("{} is waiting: type the hidden value, then press Enter", m.name) } else { format!("Playing {}", m.name) }, p.accent); }
            else if locked { theme::status_busy(ui); theme::status(ui, "Waiting for the system", p.dim); }
            else { theme::status(ui, "Ready", p.good); }
        }
    }
    pub fn recording(&self) -> bool { self.recorder.is_some() }
    pub fn stop_recording(&mut self) {
        let steps = self.recorder.take().map(|r| r.steps).unwrap_or_default();
        if steps.is_empty() { self.want_focus = true; self.note("Nothing was recorded"); } else { self.naming = Some((Macro { name: String::new(), steps }, false)); }
    }
    fn name_macro(&mut self, ctx: &Context) {
        let Some((mut m, focused)) = self.naming.take() else { return };
        let (mut go, mut no) = (false, false);
        Modal::new(Id::unique("name-macro")).frame(theme::dialog(ctx)).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.heading("Save macro");
            let r = theme::field(ui, "Name", &mut m.name, "", false);
            if !focused { r.request_focus(); }
            go = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if self.settings.macros.iter().any(|x| x.name == m.name.trim()) { theme::dim(ui, "A macro with this name exists. Saving replaces it."); }
            ScrollArea::vertical().max_height(220.0).show(ui, |ui| ui.add(Label::new(RichText::new(m.describe()).small()).wrap()));
            theme::dim(ui, "What you type is saved in Halyard's settings. Hidden input, such as passwords, is left out.");
            ui.horizontal(|ui| {
                go |= ui.add_enabled_ui(!m.name.trim().is_empty(), |ui| primary(ui, "Save")).inner.clicked();
                no = ui.button("Discard").clicked();
            });
        });
        if go && !m.name.trim().is_empty() { m.name = m.name.trim().into(); self.note(&format!("Saved macro {}", m.name)); self.recorded = Some(m); self.want_focus = true; }
        else if no { self.want_focus = true; } else { self.naming = Some((m, true)); }
    }
    /// Session facts, laid out from the right edge.
    pub fn status_right(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        let g = self.session.lock();
        let s = &g.display.screen;
        let live = g.status == Status::Connected;
        let (insert, waiting, rows, cols, (r, c)) = (s.insert, s.message_waiting, s.rows, s.cols, s.row_col(s.cursor));
        let device = g.device.clone();
        drop(g);
        if !live { return; }
        theme::status(ui, &format!("Row {}, column {}", r + 1, c + 1), p.dim);
        theme::status(ui, &format!("{rows} × {cols}"), p.dim).on_hover_text("Screen size");
        if !device.is_empty() { theme::status(ui, &device, p.dim).on_hover_text("Device name"); }
        theme::encryption(ui, self.tls);
        if self.recorder.is_some() { theme::status(ui, "Recording", p.bad); }
        if insert { theme::status(ui, "Insert", p.accent); }
        if waiting { theme::status(ui, "Message waiting", p.accent); }
    }

    pub fn menu(&mut self, ui: &mut Ui) {
        ui.set_min_width(250.0);
        let mut run = None;
        let all = keys::commands();
        let mut item = |ui: &mut Ui, c: &str| {
            let label = all.iter().find(|x| x.0 == c).map_or(c, |x| &x.1);
            if ui.add(Button::new(label).shortcut_text(keys::shown(&self.settings.keys, c))).clicked() { run = keys::act(c); }
        };
        for c in ["field-exit", "field-minus", "dup", "erase-eof", "erase-input", "help", "print", "clear"] { item(ui, c); }
        ui.separator();
        for c in ["reset", "attention", "system-request"] { item(ui, c); }
        if self.recorder.is_none() { ui.separator(); }
        if self.recorder.is_none() && self.player.is_none() && ui.button("Record macro").on_hover_text("Records what you type and press here, except hidden input").clicked() { self.recorder = Some(Recorder::start()); self.notice = None; self.want_focus = true; }
        if self.player.is_some() && ui.button("Stop macro").clicked() { run = Some(Do::Attention); }
        let names: Vec<String> = self.settings.macros.iter().map(|m| m.name.clone()).collect();
        if !names.is_empty() && self.recorder.is_none() {
            theme::dim(ui, "Play a macro");
            ScrollArea::vertical().max_height(240.0).show(ui, |ui| for n in names {
                let c = format!("macro:{n}");
                if ui.add(Button::new(&n).shortcut_text(keys::shown(&self.settings.keys, &c))).clicked() { run = Some(Do::Macro(n)); }
            });
        }
        if let Some(d) = run { let ctx = ui.ctx().clone(); self.command(d, &ctx); self.want_focus = true; }
    }
}
/// Where each character of a screen goes.
struct Grid { origin: Pos2, cell: Vec2, size: f32 }
impl Grid {
    /// Fit the screen to an area, keeping a comfortable cell shape.
    fn fit(ctx: &Context, area: Rect, s: &Screen, most: f32) -> Grid {
        let probe = ctx.fonts_mut(|f| f.glyph_width(&FontId::monospace(100.0), '0')) / 100.0;
        let size = (area.width() / s.cols as f32 / probe).min(area.height() / s.rows as f32 / 1.28).min(if most > 0.0 { most } else { 26.0 });
        let cell = vec2(size * probe, size * 1.28);
        Grid { origin: area.min + (area.size() - vec2(cell.x * s.cols as f32, cell.y * s.rows as f32)) * vec2(0.5, 0.5), cell, size }
    }
    fn at(&self, r: usize, c: usize) -> Rect { Rect::from_min_size(self.origin + vec2(c as f32 * self.cell.x, r as f32 * self.cell.y), self.cell) }
}
/// The colour of the line under a character, if the system asked for one.
/// Input fields have quieter lines than text, except the one being typed in.
fn underline(s: &Screen, t: &theme::Tube, i: usize, st: &crate::term::screen::Style, text: Color32) -> Option<Color32> {
    if !st.underline || st.hidden { return None; }
    Some(match s.field_at(i).map(|f| &s.fields[f]) {
        Some(f) if !f.bypass() && !st.reverse => if f.contains(s.cursor) { t.cursor } else { t.line },
        _ => text,
    })
}
/// Draw a screen. Returns whether anything on it blinks.
fn draw(paint: &Painter, grid: &Grid, s: &Screen, t: &theme::Tube, shape: Cursor, focused: bool, select: Option<((usize, usize), (usize, usize))>) -> bool {
    let at = |r, c| grid.at(r, c);
    let size = grid.size;
    for f in s.fields.iter().filter(|f| !f.bypass()) {
        let mut a = f.start;
        while a < f.end() {
            let (r, c) = s.row_col(a);
            let b = f.end().min((r + 1) * s.cols);
            let rect = at(r, c).union(at(r, c + b - a - 1)).shrink2(vec2(0.0, 1.0));
            paint.rect_filled(rect, 3, t.input);
            a = b;
        }
    }
    let styles = s.styles();
    let font = FontId::monospace(size);
    let blink = paint.ctx().input(|i| i.time) % 1.2 < 0.6;
    let mut any_blink = false;
    for (i, st) in styles.iter().enumerate() {
        let (r, c) = s.row_col(i);
        let rect = at(r, c);
        let mut color = t.host(st.color);
        if st.reverse && !st.hidden { paint.rect_filled(rect.expand2(vec2(0.4, 0.0)), 0, color); color = t.bg; }
        if let Some(line) = underline(s, t, i, st, color) {
            paint.line_segment([rect.left_bottom() - vec2(0.0, 1.5), rect.right_bottom() - vec2(0.0, 1.5)], Stroke::new(1.0, line));
        }
        any_blink |= st.blink;
        let ch = if st.hidden && s.cells[i] > 0x40 && s.field_at(i).is_some() { '•' } else if st.hidden { ' ' } else { s.glyph(i) };
        if ch != ' ' && !(st.blink && !blink) { paint.text(rect.center(), Align2::CENTER_CENTER, ch, font.clone(), color); }
    }
    if let Some((a, b)) = select {
        let r = at(a.0.min(b.0), a.1.min(b.1)).union(at(a.0.max(b.0), a.1.max(b.1)));
        paint.rect_filled(r, 2, t.cursor.gamma_multiply(0.25));
    }
    let (r, c) = s.row_col(s.cursor);
    let cur = at(r, c);
    let (color, at_cursor) = (if focused { t.cursor } else { t.line }, &styles[s.cursor]);
    let covers = cursor(shape, s.insert, cur);
    paint.rect_filled(covers, 1, color);
    // The character under a block shows through it.
    if shape == Cursor::Block && !s.insert && !at_cursor.hidden { paint.text(cur.center(), Align2::CENTER_CENTER, s.glyph(s.cursor), font.clone(), t.bg); }
    any_blink
}
/// A screen by itself, with a small margin, as large as its text needs.
pub fn picture(s: &Screen, look: &Look, theme: &str) -> Result<Vec<u8>, String> {
    let mut o = crate::paint::Offscreen::new(vec2(s.cols as f32 * 9.6 + 24.0, s.rows as f32 * 20.5 + 24.0), 2.0);
    theme::install(&o.ctx, theme);
    // The first frame only loads the fonts.
    for _ in 0..2 {
        o.frame(vec![], |ui| {
            let t = theme::tube(&palette(ui.ctx()), look);
            ui.painter().rect_filled(ui.max_rect().expand(100.0), 0, t.bg);
            let area = Rect::from_min_size(Pos2::ZERO, ui.ctx().content_rect().size()).shrink(12.0);
            draw(ui.painter(), &Grid::fit(ui.ctx(), area, s, 0.0), s, &t, look.cursor, true, None);
        });
    }
    o.png()
}
/// The part of a character cell the cursor covers. Insert mode always shows the lower half.
pub fn cursor(shape: Cursor, insert: bool, cell: Rect) -> Rect {
    match shape {
        _ if insert => Rect::from_min_max(pos2(cell.left(), cell.center().y), cell.max),
        Cursor::Bar => Rect::from_min_size(cell.min, vec2(2.0, cell.height())),
        Cursor::Block => cell,
        Cursor::Underline => Rect::from_min_max(pos2(cell.left(), cell.bottom() - (cell.height() * 0.14).max(2.0)), cell.max),
    }
}
fn tapped(k: Key) -> &'static str { if k == Key::ControlLeft { "LeftCtrl" } else { "RightCtrl" } }

pub fn centered<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let gap = (ui.available_height() * 0.32).max(0.0);
    ui.vertical_centered(|ui| { ui.add_space(gap); add(ui) }).inner
}
/// Ask whether to trust an unrecognised certificate. Returns the accepted fingerprint.
pub fn trust(ui: &mut Ui, system: &str, fingerprint: &str, reason: &str) -> Option<String> {
    centered(ui, |ui| {
        ui.set_max_width(620.0);
        ui.heading(format!("{system} has a certificate this computer doesn't trust"));
        theme::dim(ui, "Many IBM i systems use a self-signed certificate. Compare this SHA-256 fingerprint with your administrator before trusting it.");
        ui.monospace(fingerprint);
        theme::dim(ui, reason);
        ui.button("Trust this certificate").clicked().then(|| fingerprint.to_string())
    })
}

/// Ask before a password is protected less well than last time. `Some(true)` goes on.
pub fn weaker(ui: &mut Ui, system: &str, was: u8, now: u8) -> Option<bool> {
    centered(ui, |ui| {
        ui.set_max_width(620.0);
        ui.heading(format!("{system} asked for weaker password protection"));
        theme::dim(ui, format!("It used password level {was} before and now asks for level {now}. Your password hasn't been sent in any form."));
        theme::dim(ui, "This is expected if an administrator lowered the system's password level (QPWDLVL). If not, something may be posing as your system, so check before going on.");
        let no = theme::primary(ui, "Don't sign on").clicked();
        let yes = ui.button("Sign on anyway").clicked();
        if no { Some(false) } else { yes.then_some(true) }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::screen::Field;
    #[test]
    fn lists_say_whether_there_is_more() {
        let row = |at: usize, t: &str| format!("{:80}", format!("{}{t}", " ".repeat(at)));
        for (at, t, m) in [(70, "More...", Some(true)), (68, "Weitere ...", Some(true)), (78, "+", Some(true)), (72, "Bottom", Some(false)), (3, "More...", None), (40, "Name . . .", None), (60, "Total  1+", None), (0, "", None)] {
            assert_eq!(more(&[row(2, "Work with something"), row(at, t), row(1, "F3=Exit   F12=Cancel")]), m, "{t}");
        }
    }
    /// SEU's source lines are input fields without lines under them.
    #[test]
    fn input_fields_have_lines_only_when_asked() {
        let mut s = Screen::new(24, 80);
        for (start, attr, ffw) in [(81, 0x24, 0x4000), (161, 0x20, 0x4000), (241, 0x27, 0x4000), (321, 0x25, 0x4000), (401, 0x24, 0x6000)] {
            s.cells[start - 1] = attr;
            s.cells[start + 5] = 0x20;
            s.add_field(Field { start, len: 5, ffw, fcw: vec![], attr });
        }
        let t = theme::tube(&theme::DARK, &Look::default());
        let line = |s: &Screen, i: usize| underline(s, &t, i, &s.styles()[i], Color32::WHITE);
        assert_eq!([81, 161, 241, 321, 401].map(|i| line(&s, i)), [Some(t.line), None, None, Some(Color32::WHITE), Some(Color32::WHITE)]);
        s.cursor = 83;
        assert_eq!(line(&s, 81), Some(t.cursor));
        s.cursor = 163;
        assert_eq!(line(&s, 161), None);
        // An attribute inside a field changes the rest of it.
        s.cells[162] = 0x24;
        assert_eq!([161, 163].map(|i| line(&s, i)), [None, Some(t.cursor)]);
    }
    #[test]
    fn finds_function_keys() {
        let k = key_legend(&["PDF3=no".into(), " F3=Exit   F12=Cancel   F24=More keys".into()]);
        assert_eq!(k, [(3, "Exit".into()), (12, "Cancel".into()), (24, "More keys".into())]);
    }
}
