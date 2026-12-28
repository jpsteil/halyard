//! One sign-on per system, shared by its spool, file and SQL tabs.
//! Passwords are held in memory only.
use super::terminal::centered;
use super::theme::{self, palette, primary};
use crate::config::System;
use crate::host::Login;
use crate::net::Error;
use eframe::egui::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// A user and password. Every tab using it holds the same one, so a refusal
/// anywhere stops all of them from trying it again.
pub struct Grant { pub user: String, password: String, refused: AtomicBool }
impl Grant {
    pub fn live(&self) -> bool { !self.refused.load(Ordering::SeqCst) }
    /// Reach a server with this sign-on, unless it was already turned down:
    /// repeated failures would disable the user's profile.
    pub fn using<T>(&self, connect: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
        if !self.live() { return Err(Error::Refused("The system turned this sign-on down. Sign on again".into())); }
        let r = connect();
        if matches!(r, Err(Error::Refused(_))) { self.refused.store(true, Ordering::SeqCst); }
        r
    }
}

/// A tab's own side of signing on.
pub struct Gate {
    pub user: String, password: String,
    /// Opened as someone else: neither shares its sign-on nor takes the shared one.
    pub private: bool,
    grant: Option<Arc<Grant>>,
    /// Signing on without having asked.
    quiet: bool, news: bool,
}
impl Gate {
    pub fn new(system: &System, private: bool) -> Gate { Gate { user: if private { String::new() } else { system.user.clone() }, password: String::new(), private, grant: None, quiet: false, news: false } }
    /// The sign-on that would be used if no password were typed.
    fn held(&self) -> Option<&Arc<Grant>> { self.grant.as_ref().filter(|g| g.live() && self.password.is_empty() && g.user.eq_ignore_ascii_case(self.user.trim())) }
    /// What to connect with: a typed password, else the sign-on already held.
    pub fn login(&mut self, s: &System) -> (Login, Arc<Grant>) {
        let held = self.held().cloned();
        self.quiet = held.is_some();
        let g = held.unwrap_or_else(|| Arc::new(Grant { user: self.user.trim().into(), password: std::mem::take(&mut self.password), refused: AtomicBool::new(false) }));
        self.grant = Some(g.clone());
        (Login { host: s.host.clone(), user: g.user.clone(), password: g.password.clone(), tls: s.tls, pin: s.pin.clone(), ports: s.host_ports() }, g)
    }
    pub fn connected(&mut self) { self.news = true; if let Some(g) = &self.grant { self.user = g.user.clone(); } }
    /// Take the shared sign-on, unless this tab is meant for someone else or
    /// the user has started typing.
    pub fn take(&mut self, g: &Arc<Grant>, system: &System) -> bool {
        let own = self.user.trim();
        if self.private || !g.live() || !self.password.is_empty() || !(own.is_empty() || own == system.user || own.eq_ignore_ascii_case(&g.user)) { return false; }
        self.user = g.user.clone();
        self.grant = Some(g.clone());
        true
    }

    /// Ask for a user and password. Returns true when they should be tried.
    pub fn form(&mut self, ui: &mut Ui, system: &System, busy: bool, error: Option<&str>, why: &str) -> bool {
        let p = palette(ui.ctx());
        let mut go = false;
        centered(ui, |ui| {
            ui.set_max_width(340.0);
            if busy && self.quiet {
                ui.spinner();
                theme::dim(ui, format!("Signing on to {} as {}", system.title(), self.user.trim().to_uppercase()));
                return;
            }
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.heading(format!("Sign on to {}", system.title()));
                theme::dim(ui, if self.private { format!("{why}, in this tab only") } else { why.into() });
                ui.add_space(6.0);
                let hint = if self.held().is_some() { "Leave empty to use your earlier sign-on" } else { "" };
                let u = theme::field(ui, "User", &mut self.user, "", false);
                let w = theme::field(ui, "Password", &mut self.password, hint, true);
                // Read Enter first: taking focus back would hide that it was just lost.
                let enter = (u.lost_focus() || w.lost_focus()) && ui.input(|i| i.key_pressed(Key::Enter));
                if ui.memory(|m| m.focused().is_none()) { if self.user.is_empty() { u.request_focus() } else { w.request_focus() } }
                if let Some(e) = error { ui.colored_label(p.bad, e); }
                if !system.tls { theme::dim(ui, "This connection isn't encrypted. Your password is sent hashed, but file contents and query results cross the network in the clear."); }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    go = (ui.add_enabled_ui(!busy, |ui| primary(ui, "Sign on")).inner.clicked() || enter) && !busy;
                    if busy { ui.spinner(); }
                });
            });
        });
        go
    }
}

/// The shared sign-ons, one for each system in the sidebar.
#[derive(Default)]
pub struct Shared(Vec<(System, Arc<Grant>)>);
/// Entries for one host under different names stay apart, as may their users.
fn same(a: &System, b: &System) -> bool { a.name == b.name && a.host.eq_ignore_ascii_case(&b.host) && a.tls == b.tls }
impl Shared {
    pub fn get(&self, s: &System) -> Option<Arc<Grant>> { self.0.iter().find(|(x, g)| same(x, s) && g.live()).map(|x| x.1.clone()) }
    /// A tab has just signed on. Returns the sign-on if other tabs may now use it.
    pub fn heard(&mut self, s: &System, gate: &mut Gate) -> Option<Arc<Grant>> {
        self.0.retain(|x| x.1.live());
        if !std::mem::take(&mut gate.news) || gate.private { return None; }
        let g = gate.grant.clone()?;
        match self.get(s) {
            // Someone else is signed on already, so this one stays with its tab.
            Some(old) if !old.user.eq_ignore_ascii_case(&g.user) => { gate.private = true; return None; }
            Some(old) if Arc::ptr_eq(&old, &g) => return None,
            _ => {}
        }
        self.0.retain(|x| !same(&x.0, s));
        self.0.push((s.clone(), g.clone()));
        Some(g)
    }
    /// Whether a tab depends on a system's shared sign-on.
    pub fn uses(&self, s: &System, tab: &System, gate: &Gate) -> bool {
        !gate.private && (same(s, tab) || self.get(s).is_some_and(|g| gate.grant.as_ref().is_some_and(|x| Arc::ptr_eq(x, &g))))
    }
    pub fn forget(&mut self, s: &System) { self.0.retain(|x| !same(&x.0, s)); }
    /// Settings changed. The sign-on carries over only to the same place and user.
    pub fn edited(&mut self, old: &System, new: &System) {
        if old.host.eq_ignore_ascii_case(&new.host) && old.tls == new.tls && old.user == new.user { for x in self.0.iter_mut().filter(|x| same(&x.0, old)) { x.0 = new.clone(); } } else { self.forget(old); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn system(name: &str) -> System { System { name: name.into(), host: "h.example".into(), user: "JIM".into(), ..Default::default() } }
    fn signed(s: &System, user: &str, private: bool) -> Gate {
        let mut g = Gate::new(s, private);
        g.user = user.into();
        g.password = "x".into();
        g.login(s);
        g.connected();
        g
    }
    #[test]
    fn one_sign_on_serves_the_system() {
        let (s, mut all) = (system("a"), Shared::default());
        let g = all.heard(&s, &mut signed(&s, "jim", false)).unwrap();
        let mut second = Gate::new(&s, false);
        assert!(second.take(&all.get(&s).unwrap(), &s));
        let (l, same_one) = second.login(&s);
        assert_eq!((l.user.as_str(), l.password.as_str()), ("jim", "x"));
        assert!(Arc::ptr_eq(&g, &same_one) && second.quiet);
        assert!(all.get(&system("b")).is_none());
        all.forget(&s);
        assert!(all.get(&s).is_none());
    }
    #[test]
    fn someone_else_stays_in_their_tab() {
        let (s, mut all) = (system("a"), Shared::default());
        assert!(all.heard(&s, &mut signed(&s, "QSECOFR", true)).is_none() && all.get(&s).is_none());
        all.heard(&s, &mut signed(&s, "JIM", false));
        let mut other = signed(&s, "QSECOFR", false);
        assert!(all.heard(&s, &mut other).is_none() && other.private);
        assert_eq!(all.get(&s).unwrap().user, "JIM");
        assert!(!all.uses(&s, &s, &other) && !Gate::new(&s, true).take(&all.get(&s).unwrap(), &s));
        // Half-typed details are left alone.
        let mut typing = Gate::new(&s, false);
        typing.password = "ab".into();
        assert!(!typing.take(&all.get(&s).unwrap(), &s));
    }
    #[test]
    fn a_refusal_stops_every_tab() {
        let (s, mut all) = (system("a"), Shared::default());
        let g = all.heard(&s, &mut signed(&s, "JIM", false)).unwrap();
        // A network failure says nothing about the password.
        assert!(g.using(|| Err::<(), _>(Error::Host("down".into()))).is_err() && all.get(&s).is_some());
        assert!(g.using(|| Err::<(), _>(Error::Refused("Incorrect password".into()))).is_err());
        assert!(all.get(&s).is_none());
        let mut tried = false;
        assert!(matches!(g.using(|| { tried = true; Ok(()) }), Err(Error::Refused(_))) && !tried);
    }
    #[test]
    fn edits_keep_the_sign_on_only_for_the_same_place() {
        let (s, mut all) = (system("a"), Shared::default());
        all.heard(&s, &mut signed(&s, "JIM", false));
        let new = System { production: true, ..system("b") };
        all.edited(&s, &new);
        assert!(all.get(&new).is_some() && all.get(&s).is_none());
        let moved = System { host: "other.example".into(), ..new.clone() };
        all.edited(&new, &moved);
        assert!(all.get(&new).is_none() && all.get(&moved).is_none());
    }
}
