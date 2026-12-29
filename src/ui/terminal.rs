//! Terminal tab: draws the display and turns input into operator actions.
use super::theme::{self, palette, primary};
use super::{keys::{self, Do}, macros::{self, Macro, Next, Player, Recorder, Step}};
use crate::config::{Cursor, Look, System, TerminalSettings};
use crate::term::{screen::KeyError, session::{Options, Session, Status}, stream::Aid};
use eframe::egui::*;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub enum Act { Copy, Char(char), Send(Aid), Move(isize, isize), Tab, BackTab, Home, End, Back, Del, EraseEof, EraseInput, Insert, FieldExit, FieldMinus, Dup, Paste(String) }

pub struct Terminal {
    pub system: System,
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
    want_focus: bool,
    recorder: Option<Recorder>, player: Option<Player>,
    /// A finished recording: its name so far, and whether the box has had focus.
    naming: Option<(Macro, bool)>,
    /// A macro to keep, for the app to save.
    pub recorded: Option<Macro>,
    settings: TerminalSettings, look: Look,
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
        let o = Options { host: system.host.clone(), port: system.port, tls: system.tls, pin: system.pin.clone(), device: system.device.clone(), wide: system.wide };
        let ctx = ctx.clone();
        Terminal { tls: o.tls, session: Session::start(o, move || ctx.request_repaint()), system, queue: VecDeque::new(), notice: None, select: None, ctrl_alone: None, swallow: false, want_focus: true, recorder: None, player: None, naming: None, recorded: None, settings: Default::default(), look: Default::default() }
    }
    pub fn focus(&mut self) { self.want_focus = true; }
    pub fn live(&self) -> bool { matches!(self.session.lock().status, Status::Connected) }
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
            Err(e) => { self.queue.clear(); self.note(e.message()); if self.player.take().is_some() { self.note(&format!("Macro stopped: {}", e.message())); } }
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
            Next::Done => { let n = p.name.clone(); self.player = None; self.note(&format!("Played {n}")); false }
            Next::Stop(why) => { self.player = None; self.note(&why); false }
            Next::Do(s) => {
                match s {
                    Step::Type(t) => self.queue.extend(t.chars().map(Act::Char)),
                    Step::Paste(t) => self.queue.push_back(Act::Paste(t)),
                    Step::Cursor(r, c) => { let s = &mut self.session.lock().display.screen; if r < s.rows && c < s.cols { s.cursor = r * s.cols + c; } }
                    Step::Key(k) => match keys::act(&k) { Some(Do::Act(a)) => self.queue.push_back(a), Some(Do::Attention) => self.session.attention(), Some(Do::SystemRequest) => self.session.system_request(), _ => {} },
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
            if error { self.queue.clear(); if self.player.take().is_some() { self.note("Macro stopped: the system reported an error"); } }
            if locked { return; }
            let Some(a) = self.queue.pop_front() else { if self.advance(ctx) { continue; } return };
            self.apply(a);
        }
    }

    /// Run a command from the keyboard or a menu.
    fn command(&mut self, d: Do, ctx: &Context) {
        if let Some(p) = &mut self.player {
            match d {
                Do::Reset | Do::Attention => { self.player = None; self.queue.clear(); self.note("Macro stopped"); if d == Do::Reset { self.session.lock().display.reset(); } return; }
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
                Event::PointerButton { .. } => self.ctrl_alone = None,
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
            Status::Connected => self.canvas(ui, id),
            Status::Connecting => centered(ui, |ui| { ui.spinner(); ui.label(format!("Connecting to {}", self.system.title())); }),
            Status::Closed(why) => {
                let why = why.clone();
                centered(ui, |ui| {
                    ui.heading("Disconnected");
                    theme::dim(ui, why);
                    if primary(ui, "Reconnect").clicked() { let ctx = ui.ctx().clone(); *self = Terminal::open(self.system.clone(), &ctx); }
                });
            }
            Status::Untrusted { fingerprint, reason } => pin = trust(ui, self.system.title(), fingerprint, reason),
        });
        if let Some(f) = &pin { self.system.pin = f.clone(); let ctx = ui.ctx().clone(); *self = Terminal::open(self.system.clone(), &ctx); }
        pin
    }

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
        self.run_queue(ui.ctx());

        let mut g = self.session.lock();
        if std::mem::take(&mut g.display.screen.alarm) { ui.ctx().send_viewport_cmd(ViewportCommand::RequestUserAttention(UserAttentionType::Informational)); }
        let s = g.display.screen.clone();
        drop(g);
        // Fit the character grid to the window, keeping a comfortable cell shape.
        let probe = ui.fonts_mut(|f| f.glyph_width(&FontId::monospace(100.0), '0')) / 100.0;
        let size = (area.width() / s.cols as f32 / probe).min(area.height() / s.rows as f32 / 1.28).min(if self.look.size > 0.0 { self.look.size } else { 26.0 });
        let cell = vec2(size * probe, size * 1.28);
        let origin = area.min + (area.size() - vec2(cell.x * s.cols as f32, cell.y * s.rows as f32)) * vec2(0.5, 0.5);
        let at = |r: usize, c: usize| Rect::from_min_size(origin + vec2(c as f32 * cell.x, r as f32 * cell.y), cell);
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
        for f in s.fields.iter().filter(|f| !f.bypass()) {
            let active = f.contains(s.cursor);
            let mut a = f.start;
            while a < f.end() {
                let (r, c) = s.row_col(a);
                let b = f.end().min((r + 1) * s.cols);
                let rect = at(r, c).union(at(r, c + b - a - 1)).shrink2(vec2(0.0, 1.0));
                paint.rect_filled(rect, 3, t.input);
                paint.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(1.0, if active { t.cursor } else { t.line }));
                a = b;
            }
        }
        let styles = s.styles();
        let font = FontId::monospace(size);
        let blink = ui.input(|i| i.time) % 1.2 < 0.6;
        let mut any_blink = false;
        for (i, st) in styles.iter().enumerate() {
            let (r, c) = s.row_col(i);
            let rect = at(r, c);
            let mut color = t.host(st.color);
            if st.reverse && !st.hidden { paint.rect_filled(rect.expand2(vec2(0.4, 0.0)), 0, color); color = t.bg; }
            if st.underline && !st.hidden && !s.field_at(i).is_some_and(|f| !s.fields[f].bypass()) {
                paint.line_segment([rect.left_bottom() - vec2(0.0, 1.5), rect.right_bottom() - vec2(0.0, 1.5)], Stroke::new(1.0, color));
            }
            any_blink |= st.blink;
            let ch = if st.hidden && s.cells[i] > 0x40 && s.field_at(i).is_some() { '•' } else if st.hidden { ' ' } else { s.glyph(i) };
            if ch != ' ' && !(st.blink && !blink) { paint.text(rect.center(), Align2::CENTER_CENTER, ch, font.clone(), color); }
        }
        if let Some((a, b)) = self.select {
            let r = at(a.0.min(b.0), a.1.min(b.1)).union(at(a.0.max(b.0), a.1.max(b.1)));
            paint.rect_filled(r, 2, t.cursor.gamma_multiply(0.25));
        }
        let (r, c) = s.row_col(s.cursor);
        let cur = at(r, c);
        let (color, at_cursor) = (if resp.has_focus() { t.cursor } else { t.line }, &styles[s.cursor]);
        let shape = cursor(self.look.cursor, s.insert, cur);
        paint.rect_filled(shape, 1, color);
        // The character under a block shows through it.
        if self.look.cursor == Cursor::Block && !s.insert && !at_cursor.hidden { paint.text(cur.center(), Align2::CENTER_CENTER, s.glyph(s.cursor), font.clone(), t.bg); }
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
    use super::key_legend;
    #[test]
    fn finds_function_keys() {
        let k = key_legend(&["PDF3=no".into(), " F3=Exit   F12=Cancel   F24=More keys".into()]);
        assert_eq!(k, [(3, "Exit".into()), (12, "Cancel".into()), (24, "More keys".into())]);
    }
}
