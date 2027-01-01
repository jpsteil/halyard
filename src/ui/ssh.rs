//! SSH tab: a shell on the system, drawn as a terminal.
use super::signon::Grant;
use super::terminal::{centered, Entry};
use super::theme::{self, mix, palette, primary, Tube};
use super::updates::{away, done, Wait};
use crate::config::{Cursor, Forward, Look, System};
use crate::ssh::{Options, Port, Session, Status};
use crate::term::screen::Color as Shown;
use eframe::egui::*;
use std::sync::Arc;
use vt100::Color;

pub struct SshTab { pub system: System, pub entry: Entry, private: bool, grant: Option<Arc<Grant>>, session: Option<Session>, /// Rows and columns that fit.
    size: (u16, u16), select: Option<((u16, u16), (u16, u16))>, /// Part of a line the wheel has turned.
    wheel: f32, /// Where the shell starts, if not at home.
    folder: Option<String>, want_focus: bool, /// Something to keep in the system's settings.
    pub learned: Option<Learned>, /// The list of forwarded ports, while it's shown.
    ports: Option<Ports> }
#[derive(Default)]
struct Ports { there: String, here: String, trouble: Option<String>, opening: Wait<()>, /// It has been drawn once.
    drawn: bool }
pub enum Learned { /// The server's key was accepted.
    Key(String), /// Hold on to the password from now on.
    Keep, /// Forward these ports.
    Ports(Vec<Forward>) }

/// What a key sends. `None` leaves it to the text it types.
fn sends(k: Key, m: Modifiers, app: bool) -> Option<Vec<u8>> {
    // How the other keys held change it, as xterm counts them.
    let with = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.ctrl as u8;
    let letter = |c: char| Some(if with > 1 { format!("\x1b[1;{with}{c}") } else if app { format!("\x1bO{c}") } else { format!("\x1b[{c}") }.into_bytes());
    let number = |n: u8| Some(if with > 1 { format!("\x1b[{n};{with}~") } else { format!("\x1b[{n}~") }.into_bytes());
    let alt = |b: &[u8]| Some(if m.alt { [b"\x1b", b].concat() } else { b.to_vec() });
    match k {
        Key::ArrowUp => letter('A'), Key::ArrowDown => letter('B'), Key::ArrowRight => letter('C'), Key::ArrowLeft => letter('D'), Key::End => letter('F'), Key::Home => letter('H'),
        Key::Insert => number(2), Key::Delete => number(3), Key::PageUp => number(5), Key::PageDown => number(6),
        Key::F1 | Key::F2 | Key::F3 | Key::F4 => { let c = [b'P', b'Q', b'R', b'S'][k as usize - Key::F1 as usize] as char; Some(if with > 1 { format!("\x1b[1;{with}{c}") } else { format!("\x1bO{c}") }.into_bytes()) }
        Key::F5 => number(15), Key::F6 => number(17), Key::F7 => number(18), Key::F8 => number(19), Key::F9 => number(20), Key::F10 => number(21), Key::F11 => number(23), Key::F12 => number(24),
        Key::Enter => alt(b"\r"), Key::Escape => alt(b"\x1b"), Key::Backspace => alt(if m.ctrl { b"\x08" } else { b"\x7f" }),
        Key::Tab => if m.shift { Some(b"\x1b[Z".to_vec()) } else { Some(b"\t".to_vec()) },
        // Ctrl with Alt is AltGr on some keyboards, which types a character.
        _ if m.ctrl && !m.alt => {
            let b = match k {
                Key::Space => 0, Key::OpenBracket => 0x1b, Key::Backslash => 0x1c, Key::CloseBracket => 0x1d, Key::Slash | Key::Minus => 0x1f,
                k => { let n = k.name().as_bytes(); if n.len() == 1 && n[0].is_ascii_uppercase() { n[0] & 0x1f } else { return None } }
            };
            Some(vec![b])
        }
        _ => None,
    }
}
/// Pasted text as typing. Nothing in it can end the paste early or act as a key.
fn pasted(t: &str, marked: bool) -> Vec<u8> {
    let t: String = t.replace("\r\n", "\n").chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).map(|c| if c == '\n' { '\r' } else { c }).collect();
    if marked { format!("\x1b[200~{t}\x1b[201~") } else { t }.into_bytes()
}
/// A program's colour, taken from the terminal's own look where it can be.
fn color(c: Color, t: &Tube, otherwise: Color32) -> Color32 {
    let n = match c { Color::Default => return otherwise, Color::Rgb(r, g, b) => return Color32::from_rgb(r, g, b), Color::Idx(n) => n };
    let own = |n: u8| match n { 1 => t.host(Shown::Red), 2 => t.host(Shown::Green), 3 => t.host(Shown::Yellow), 4 => t.host(Shown::Blue), 5 => t.host(Shown::Pink), 6 => t.host(Shown::Turquoise), _ => t.host(Shown::White) };
    match n {
        // Black must still show on a dark screen, so it's a little lighter.
        0 => mix(t.bg, own(7), 0.12), 8 => mix(t.bg, own(7), 0.5), 7 => mix(t.bg, own(7), 0.85),
        1..=6 => own(n), 9..=15 => mix(own(n - 8), own(7), 0.3),
        16..=231 => { let n = n - 16; let v = |x: u8| if x == 0 { 0 } else { 55 + 40 * x }; Color32::from_rgb(v(n / 36), v(n / 6 % 6), v(n % 6)) }
        _ => Color32::from_gray(8 + 10 * (n - 232)),
    }
}

fn number(s: &str) -> Option<u16> { s.trim().parse().ok().filter(|n| *n > 0) }
/// The ports as typed, if they can be added to the others.
fn added(list: &[Forward], there: &str, here: &str) -> Result<Forward, String> {
    let there = number(there).ok_or("Type the program's port on the system, from 1 to 65535")?;
    let here = if here.trim().is_empty() { Forward::usual(there) } else { number(here).ok_or("The port on this computer must be from 1 to 65535")? };
    if list.iter().any(|f| f.here == here) { return Err(format!("Port {here} on this computer is already in the list. Type another one for it")); }
    Ok(Forward { here, there })
}

impl SshTab {
    pub fn open(system: System, private: bool) -> SshTab {
        let mut entry = Entry::new(&system, private);
        if !system.keep_password { entry.gate.keep = Some(true); }
        SshTab { entry, system, private, grant: None, session: None, size: (24, 80), select: None, wheel: 0.0, folder: None, want_focus: true, learned: None, ports: None }
    }
    /// One that starts in this folder, for the user of the tab it came from.
    pub fn at(system: System, private: bool, user: &str, folder: String) -> SshTab {
        let mut t = SshTab { folder: Some(folder), ..SshTab::open(system, private) };
        if private { t.entry.gate.user = user.into(); }
        t
    }
    fn status(&self) -> Option<Status> { self.session.as_ref().map(|s| s.lock().status.clone()) }
    pub fn live(&self) -> bool { self.status() == Some(Status::Connected) }
    #[cfg(test)]
    pub fn asking(&self) -> bool { matches!(self.status(), Some(Status::Key(_))) }
    #[cfg(test)]
    pub fn open_ports(&self) -> usize { self.session.as_ref().map_or(0, |s| s.lock().ports.iter().filter(|p| p.open).count()) }
    #[cfg(test)]
    pub fn port_trouble(&self) -> bool { self.session.as_ref().is_some_and(|s| s.lock().ports.iter().any(|p| p.trouble.is_some())) }
    pub fn focus(&mut self) { self.want_focus = true; }
    /// What's on the screen.
    #[cfg(test)]
    pub fn text(&self) -> String { self.session.as_ref().map(|s| s.lock().parser.screen().contents()).unwrap_or_default() }
    /// Use the system's shared sign-on, if it still has the password: SSH can't do without.
    pub fn offer(&mut self, g: &Arc<Grant>, ctx: &Context) {
        if self.session.is_some() || self.private { return; }
        self.entry.gate.again = !g.plain();
        if g.plain() { self.entry.offer(g, &self.system, ctx); } else if self.entry.gate.user.is_empty() { self.entry.gate.user = g.user.clone(); }
    }
    pub fn poll(&mut self, ctx: &Context) {
        let Some(g) = self.entry.poll() else { return };
        if !g.plain() { self.entry.error = Some("SSH needs your password. Type it again".into()); return; }
        if self.entry.gate.keep == Some(true) { self.learned = Some(Learned::Keep); self.system.keep_password = true; }
        self.grant = Some(g.clone());
        self.connect(g, ctx);
    }
    /// The user signed off. An open shell stays, but opening another means signing on again.
    pub fn signed_off(&mut self) { self.grant = None; self.entry.gate.decline(); self.entry.gate.again = false; }
    fn connect(&mut self, g: Arc<Grant>, ctx: &Context) {
        let ctx = ctx.clone();
        // A Unix name, as people type it.
        let o = Options { host: self.system.host.clone(), port: self.system.ssh(), user: g.user.to_lowercase(), password: g.secret(), key: self.system.ssh_key.clone(), keep: self.system.keep_password, size: self.size, forwards: self.system.forwards.clone(), folder: self.folder.clone() };
        self.session = Some(Session::start(o, move || ctx.request_repaint()));
        self.want_focus = true;
    }
    /// The system's list of ports was changed, here or in another tab.
    pub fn forward(&mut self, v: &[Forward]) { self.system.forwards = v.to_vec(); if let Some(s) = &self.session { s.forward(v); } }
    pub fn show_ports(&mut self) { self.ports = Some(Ports::default()); }
    /// Start again, asking for the password only if it's gone. The next frame offers the shared sign-on, if there is one.
    fn reopen(&mut self, ctx: &Context) {
        if let Some(g) = self.grant.clone().filter(|g| g.plain()) { return self.connect(g, ctx); }
        let size = self.size; *self = SshTab { size, folder: self.folder.take(), learned: self.learned.take(), ..SshTab::open(self.system.clone(), self.private) };
    }

    /// Returns a certificate the user accepted while signing on.
    pub fn show(&mut self, ui: &mut Ui, look: &Look) -> Option<String> {
        let id = ui.scope_id().with("ssh");
        let t = theme::tube(&palette(ui.ctx()), look);
        let status = self.status();
        let bg = if status == Some(Status::Connected) { t.bg } else { palette(ui.ctx()).screen };
        let mut pin = None;
        CentralPanel::default().frame(Frame::new().fill(bg).inner_margin(12)).show(ui, |ui| match status {
            None => pin = self.entry.enter(ui, &mut self.system, "To open a shell with SSH, and for this system's other tabs"),
            Some(Status::Connecting) => centered(ui, |ui| { ui.spinner(); ui.label(format!("Connecting to {} with SSH", self.system.title())); }),
            Some(Status::Connected) => self.canvas(ui, id, &t, look),
            Some(Status::Key(k)) => self.key(ui, &k),
            Some(Status::Closed(why)) => centered(ui, |ui| {
                ui.set_max_width(620.0);
                ui.heading("Disconnected");
                theme::dim(ui, why);
                if primary(ui, "Reconnect").clicked() { let ctx = ui.ctx().clone(); self.reopen(&ctx); }
            }),
        });
        self.port_list(ui.ctx());
        pin
    }
    fn port_list(&mut self, ctx: &Context) {
        let (true, Some(mut d)) = (self.live(), self.ports.take()) else { self.ports = None; return };
        if let Some(Err(e)) = done(&mut d.opening) { d.trouble = Some(format!("That couldn't be opened. {e}")); }
        let p = palette(ctx);
        let list: Vec<Port> = self.session.as_ref().map(|s| s.lock().ports.clone()).unwrap_or_default();
        let (mut add, mut remove, mut close) = (false, None, false);
        let r = Modal::new(Id::unique("ports")).frame(theme::dialog(ctx)).show(ctx, |ui| {
            ui.set_width(650.0);
            ui.heading(format!("Ports on {}", self.system.title()));
            theme::dim(ui, "Reach a program that's running on the system, such as a web server, from this computer. Ports work while this tab is connected, and come back when it connects again.");
            ScrollArea::vertical().max_height(260.0).show(ui, |ui| for x in &list {
                ui.push_id(x.at.here, |ui| {
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Remove").clicked() { remove = Some(x.at); }
                            if ui.add_enabled(x.open, Button::new("Open in browser")).clicked() { let u = x.at.address(); d.trouble = None; d.opening = away(ctx, move || crate::system::open(std::path::Path::new(&u)).map_err(|e| e.to_string())); }
                            if ui.button("Copy address").clicked() { ctx.copy_text(x.at.address()); }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(Label::new(format!("Port {} there is 127.0.0.1:{} here", x.at.there, x.at.here)).truncate()));
                        });
                    });
                    let (text, k) = match &x.trouble { Some(t) => (t.as_str(), p.bad), None if x.open => ("Open", p.good), None => ("Opening", p.dim) };
                    ui.label(RichText::new(text).small().color(k));
                });
            });
            ui.columns(2, |c| {
                let first = theme::field(&mut c[0], "Port on the system", &mut d.there, "3000", false);
                if !std::mem::replace(&mut d.drawn, true) { first.request_focus(); }
                let usual = number(&d.there).map_or("The same".into(), |n| Forward::usual(n).to_string());
                let second = theme::field(&mut c[1], "Port on this computer", &mut d.here, &usual, false);
                add = (first.lost_focus() || second.lost_focus()) && ctx.input(|i| i.key_pressed(Key::Enter));
            });
            if let Some(e) = &d.trouble { ui.label(RichText::new(e).color(p.bad)); }
            ui.horizontal(|ui| { add |= primary(ui, "Add").clicked(); close = ui.button("Close").clicked(); });
        });
        let mut list = self.system.forwards.clone();
        if let Some(f) = remove { list.retain(|x| *x != f); d.trouble = None; }
        if add {
            match added(&list, &d.there, &d.here) { Ok(f) => { list.push(f); (d.there, d.here, d.trouble) = (String::new(), String::new(), None); } Err(e) => d.trouble = Some(e) }
        }
        if list != self.system.forwards { self.forward(&list); self.learned = Some(Learned::Ports(list)); }
        if close || r.should_close() { self.want_focus = true; } else { self.ports = Some(d); }
    }
    /// Ask about a server key that isn't the one expected. The password hasn't been sent.
    fn key(&mut self, ui: &mut Ui, k: &str) {
        let (was, bad) = (self.system.ssh_key.clone(), palette(ui.ctx()).bad);
        let mut yes = false;
        centered(ui, |ui| {
            ui.set_max_width(620.0);
            if was.is_empty() {
                ui.heading(format!("First SSH connection to {}", self.system.title()));
                theme::dim(ui, "This is the system's key, which shows it's the same system each time. To be sure of it now, compare it with what the administrator says it is.");
                ui.monospace(k);
                yes = primary(ui, "Trust this key").clicked();
            } else {
                ui.heading(RichText::new(format!("{}'s SSH key has changed", self.system.title())).color(bad));
                theme::dim(ui, "Something may be posing as your system. It's also what you'd see if SSH was set up again there. Your password hasn't been sent. Check with the administrator before going on.");
                ui.label(RichText::new("The key you trusted").small());
                ui.monospace(&was);
                ui.label(RichText::new("The key it has now").small());
                ui.monospace(k);
                yes = ui.button("Trust the new key").clicked();
            }
        });
        if yes { self.system.ssh_key = k.into(); let ctx = ui.ctx().clone(); self.reopen(&ctx); self.learned = Some(Learned::Key(k.into())); }
    }

    fn canvas(&mut self, ui: &mut Ui, id: Id, t: &Tube, look: &Look) {
        let Some(session) = &self.session else { return };
        let area = ui.available_rect_before_wrap();
        let resp = ui.interact(area, id, Sense::click_and_drag());
        if std::mem::take(&mut self.want_focus) || resp.clicked() { resp.request_focus(); }
        ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true }));
        let font = FontId::monospace(if look.size > 0.0 { look.size } else { 15.0 });
        let cell = ui.ctx().fonts_mut(|f| vec2(f.glyph_width(&font, '0'), (f.row_height(&font) * 1.05).round()));
        let fit = |a: f32, b: f32, least: u16| ((a / b) as u16).clamp(least, 500);
        self.size = (fit(area.height(), cell.y, 3), fit(area.width(), cell.x, 20));
        session.resize(self.size.0, self.size.1);
        let (rows, cols) = self.size;
        let hit = |q: Pos2| { let v = (q - area.min) / cell; ((v.y.max(0.0) as u16).min(rows - 1), (v.x.max(0.0) as u16).min(cols - 1)) };
        if resp.drag_started() && let Some(q) = ui.input(|i| i.pointer.press_origin()) { self.select = Some((hit(q), hit(q))); }
        if resp.dragged() && let (Some(s), Some(q)) = (&mut self.select, resp.interact_pointer_pos()) { s.1 = hit(q); }
        if resp.clicked() { self.select = None; }
        if resp.hovered() { self.wheel += ui.input(|i| i.smooth_scroll_delta.y) / cell.y; }
        let lines = self.wheel.trunc();
        self.wheel -= lines;

        let mut g = session.lock();
        if g.rang() { ui.ctx().send_viewport_cmd(ViewportCommand::RequestUserAttention(UserAttentionType::Informational)); }
        let (app, marked, whole) = { let s = g.parser.screen(); (s.application_cursor(), s.bracketed_paste(), s.alternate_screen()) };
        if lines != 0.0 {
            // A full-screen program has nothing scrolled away, so it moves instead.
            if whole { for _ in 0..lines.abs() as usize { session.send(sends(if lines > 0.0 { Key::ArrowUp } else { Key::ArrowDown }, Modifiers::NONE, app).unwrap_or_default()); } }
            else { let s = g.parser.screen_mut(); let n = s.scrollback() as f32 + lines; s.set_scrollback(n.max(0.0) as usize); self.select = None; }
        }
        if resp.has_focus() {
            let (events, now) = ui.input(|i| (i.events.clone(), i.modifiers));
            let mut out: Vec<u8> = vec![];
            let text = |s: &vt100::Screen, (a, b): ((u16, u16), (u16, u16))| { let (a, b) = (a.min(b), a.max(b)); s.contents_between(a.0, a.1, b.0, (b.1 + 1).min(cols)) };
            for e in events {
                match e {
                    Event::Text(x) => { if now.alt && !now.ctrl && !cfg!(target_os = "macos") { out.push(0x1b); } out.extend(x.bytes()); }
                    Event::Paste(x) => out.extend(pasted(&x, marked)),
                    // Ctrl+C copies what's selected, and otherwise stops the program as usual.
                    Event::Copy => if let Some(s) = self.select.take() { ui.ctx().copy_text(text(g.parser.screen(), s)); } else if !now.mac_cmd && !now.shift { out.push(3); },
                    Event::Cut => if !now.mac_cmd { out.push(0x18); },
                    Event::Key { key: key @ (Key::PageUp | Key::PageDown), pressed: true, modifiers: m, .. } if m.shift && !whole => {
                        let s = g.parser.screen_mut();
                        let (at, page) = (s.scrollback(), rows as usize - 1);
                        s.set_scrollback(if key == Key::PageUp { at + page } else { at.saturating_sub(page) });
                        self.select = None;
                    }
                    Event::Key { key, pressed: true, modifiers: m, .. } => if let Some(b) = sends(key, m, app) { out.extend(b); },
                    _ => {}
                }
            }
            if !out.is_empty() { self.select = None; g.parser.screen_mut().set_scrollback(0); session.send(out); }
        }
        let s = g.parser.screen().clone();
        drop(g);
        draw(&ui.painter_at(area), area.min, cell, &font, &s, t, look.cursor, resp.has_focus(), self.select);
        resp.widget_info(|| WidgetInfo::labeled(Role::Terminal, true, s.contents()));
    }

    pub fn status_left(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        match self.status() {
            None => { theme::status(ui, if self.entry.busy() { "Signing on" } else { "Not signed on" }, p.dim); }
            Some(Status::Connecting) => { theme::status_busy(ui); theme::status(ui, "Connecting", p.dim); }
            Some(Status::Connected) => { let n = self.session.as_ref().map_or(0, |s| s.lock().parser.screen().scrollback()); if n > 0 { theme::status(ui, &format!("{n} lines back"), p.accent); } else { theme::status(ui, "Connected", p.good); } }
            Some(Status::Key(_)) => { theme::status(ui, "Key needs your approval", p.accent); }
            Some(Status::Closed(_)) => { theme::status(ui, "Disconnected", p.bad); }
        }
    }
    pub fn status_right(&mut self, ui: &mut Ui) {
        if !self.live() { return; }
        let p = palette(ui.ctx());
        theme::status(ui, &format!("{} × {}", self.size.0, self.size.1), p.dim).on_hover_text("Screen size");
        let ports = self.session.as_ref().map(|s| s.lock().ports.clone()).unwrap_or_default();
        if !ports.is_empty() {
            let bad = ports.iter().any(|p| p.trouble.is_some());
            theme::status(ui, &if ports.len() == 1 { "1 port".into() } else { format!("{} ports", ports.len()) }, if bad { p.bad } else { p.dim })
                .on_hover_text(ports.iter().map(|x| format!("Port {} there is 127.0.0.1:{} here{}", x.at.there, x.at.here, x.trouble.as_ref().map_or(String::new(), |t| format!(". {t}")))).collect::<Vec<_>>().join("\n"));
        }
        theme::status(ui, "Encrypted", p.dim).on_hover_text(&self.system.ssh_key);
        theme::status(ui, &self.entry.gate.user.to_uppercase(), p.dim);
    }
}

/// Which ways a line goes from the middle of its cell: up, down, left and right.
fn arms(s: &str) -> Option<[bool; 4]> {
    let (_, a) = [("─", "lr"), ("│", "ud"), ("┌", "dr"), ("┐", "dl"), ("└", "ur"), ("┘", "ul"), ("├", "udr"), ("┤", "udl"), ("┬", "dlr"), ("┴", "ulr"), ("┼", "udlr")].into_iter().find(|x| x.0 == s)?;
    Some(['u', 'd', 'l', 'r'].map(|c| a.contains(c)))
}
#[allow(clippy::too_many_arguments)]
fn draw(paint: &Painter, origin: Pos2, cell: Vec2, font: &FontId, s: &vt100::Screen, t: &Tube, shape: Cursor, focused: bool, select: Option<((u16, u16), (u16, u16))>) {
    let (rows, cols) = (s.size().0.get(), s.size().1.get());
    let at = |r: u16, c: u16, n: usize| Rect::from_min_size(origin + vec2(c as f32 * cell.x, r as f32 * cell.y), vec2(cell.x * n as f32, cell.y));
    let plain = t.host(Shown::White);
    let select = select.map(|(a, b)| (a.min(b), a.max(b)));
    let cursor = (!s.hide_cursor() && s.scrollback() == 0).then(|| s.cursor_position());
    for r in 0..rows {
        // Neighbours that look the same are drawn together.
        let mut run: Option<(u16, usize, String, Color32)> = None;
        let flush = |run: &mut Option<(u16, usize, String, Color32)>| if let Some((c, _, x, k)) = run.take() && !x.trim().is_empty() { paint.text(at(r, c, 1).left_center(), Align2::LEFT_CENTER, x, font.clone(), k); };
        for c in 0..cols {
            let Some(x) = s.cell(r, c).filter(|x| !x.is_wide_continuation()) else { continue };
            let wide = 1 + x.is_wide() as usize;
            let fore = match x.fgcolor() { Color::Idx(n @ 0..=7) if x.bold() => Color::Idx(n + 8), k => k };
            let (mut fg, mut bg) = (color(fore, t, plain), color(x.bgcolor(), t, t.bg));
            if x.dim() { fg = mix(fg, bg, 0.4); }
            if x.inverse() { std::mem::swap(&mut fg, &mut bg); }
            if select.is_some_and(|(a, b)| (a..=b).contains(&(r, c))) { bg = mix(t.bg, t.cursor, 0.35); }
            let block = focused && shape == Cursor::Block && cursor == Some((r, c));
            if block { (fg, bg) = (t.bg, t.cursor); }
            let place = at(r, c, wide);
            if bg != t.bg { paint.rect_filled(place.expand2(vec2(0.3, 0.0)), 0, bg); }
            if x.underline() { paint.line_segment([place.left_bottom() - vec2(0.0, 1.5), place.right_bottom() - vec2(0.0, 1.5)], Stroke::new(1.0, fg)); }
            let text = if x.has_contents() { x.contents() } else { " " };
            // Others may come from a font with another width, so each keeps to its own cell.
            if let Some([up, down, left, right]) = arms(text) {
                // Drawn to the cell's edges, where a font's own would leave gaps between rows.
                flush(&mut run);
                let w = (cell.y / 14.0).round().max(1.0);
                let m = pos2((place.center().x - w / 2.0).round(), (place.center().y - w / 2.0).round());
                if up || down { paint.rect_filled(Rect::from_min_max(pos2(m.x, if up { place.top() } else { m.y }), pos2(m.x + w, if down { place.bottom() } else { m.y + w })), 0, fg); }
                if left || right { paint.rect_filled(Rect::from_min_max(pos2(if left { place.left() } else { m.x }, m.y), pos2(if right { place.right() } else { m.x + w }, m.y + w)), 0, fg); }
                continue;
            }
            if !text.is_ascii() { flush(&mut run); paint.text(place.left_center(), Align2::LEFT_CENTER, text, font.clone(), fg); continue; }
            match &mut run { Some((start, n, had, k)) if *k == fg && *start as usize + *n == c as usize => { had.push_str(text); *n += 1; } _ => { flush(&mut run); run = Some((c, 1, text.into(), fg)); } }
        }
        flush(&mut run);
    }
    if let Some((r, c)) = cursor {
        let q = at(r, c.min(cols - 1), 1);
        if !focused { paint.rect_stroke(q, 0, Stroke::new(1.0, t.cursor), StrokeKind::Inside); }
        else { match shape { Cursor::Bar => { paint.rect_filled(Rect::from_min_size(q.min, vec2(2.0, q.height())), 0, t.cursor); } Cursor::Underline => { paint.rect_filled(Rect::from_min_max(q.left_bottom() - vec2(0.0, 2.0), q.max), 0, t.cursor); } Cursor::Block => {} } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys_as_a_terminal_sends_them() {
        let k = |k, m, app| sends(k, m, app).map(|b| String::from_utf8(b).unwrap());
        let (none, ctrl, alt, shift) = (Modifiers::NONE, Modifiers::CTRL, Modifiers::ALT, Modifiers::SHIFT);
        for (key, m, app, want) in [(Key::ArrowUp, none, false, "\x1b[A"), (Key::ArrowUp, none, true, "\x1bOA"), (Key::ArrowLeft, ctrl, true, "\x1b[1;5D"), (Key::Delete, none, false, "\x1b[3~"), (Key::F1, none, false, "\x1bOP"), (Key::F4, shift, false, "\x1b[1;2S"), (Key::F12, none, false, "\x1b[24~"),
            (Key::Backspace, none, false, "\x7f"), (Key::Backspace, alt, false, "\x1b\x7f"), (Key::Tab, shift, false, "\x1b[Z"), (Key::D, ctrl, false, "\x04"), (Key::Z, ctrl, false, "\x1a"), (Key::Space, ctrl, false, "\0")] { assert_eq!(k(key, m, app).as_deref(), Some(want), "{key:?}"); }
        for (key, m) in [(Key::D, none), (Key::D, ctrl | alt), (Key::Num1, ctrl), (Key::Space, none)] { assert_eq!(k(key, m, false), None); }
    }
    #[test]
    fn ports_as_typed() {
        let list = [Forward { here: 3000, there: 3000 }];
        assert_eq!(added(&list, " 3001 ", ""), Ok(Forward { here: 3001, there: 3001 }));
        assert_eq!(added(&list, "80", ""), Ok(Forward { here: 8080, there: 80 }));
        assert_eq!(added(&list, "3000", "5000"), Ok(Forward { here: 5000, there: 3000 }));
        assert_eq!(added(&list, "443", "").unwrap().address(), "https://127.0.0.1:8443");
        for (there, here) in [("", ""), ("0", ""), ("70000", ""), ("web", ""), ("80", "x"), ("3000", ""), ("80", "3000")] { assert!(added(&list, there, here).is_err(), "{there} {here}"); }
    }
    #[test]
    fn a_paste_is_only_text() {
        assert_eq!(pasted("ls\r\necho \x1b[201~é\t\x03x", false), "ls\recho [201~é\tx".as_bytes());
        assert_eq!(pasted("a\nb", true), b"\x1b[200~a\rb\x1b[201~");
    }
}
