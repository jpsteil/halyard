//! A shell over SSH: the connection, and the screen its output is drawn on.
//! The server's key is checked before the password goes anywhere.
use crate::host::secret::Secret;
use crate::net::{self, Error, Result, Stream};
use russh::client::{self, AuthResult, KeyboardInteractiveAuthResponse as Asked};
use russh::keys::{Algorithm, HashAlg};
use russh::{keys::PublicKeyOrCertificate, ChannelMsg, Disconnect, MethodKind, MethodSet, Preferred};
use std::num::NonZeroU16;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

/// How many lines that have scrolled away can be looked at again.
const KEPT: usize = 5_000;
const PATIENCE: Duration = Duration::from_secs(20);

pub struct Options { pub host: String, pub port: u16, pub user: String, pub password: Arc<Secret>, /// The key this server had before, as `describe` gives it; empty the first time.
    pub key: String, /// Keep the password once it has been used.
    pub keep: bool, pub size: (u16, u16) }
#[derive(Clone, Debug, PartialEq)]
pub enum Status { Connecting, /// Not the key that was expected, or none was.
    Key(String), Connected, Closed(String) }
enum Do { Send(Vec<u8>), Size(u16, u16) }

/// Answers to what programs ask their terminal.
#[derive(Default)]
pub struct Replies { out: Vec<u8>, bell: bool }
impl vt100::Callbacks for Replies {
    fn audible_bell(&mut self, _: &mut vt100::Screen) { self.bell = true; }
    fn unhandled_csi(&mut self, s: &mut vt100::Screen, i1: Option<u8>, _: Option<u8>, params: &[&[u16]], c: char) {
        match (i1, c, params.first().and_then(|p| p.first()).copied().unwrap_or(0)) {
            // Where the cursor is.
            (None, 'n', 6) => { let (r, c) = s.cursor_position(); self.out.extend(format!("\x1b[{};{}R", r + 1, c + 1).bytes()); }
            (None, 'n', 5) => self.out.extend(b"\x1b[0n"),
            // What kind of terminal this is: one like a VT100.
            (None, 'c', 0) => self.out.extend(b"\x1b[?1;2c"),
            (Some(b'>'), 'c', 0) => self.out.extend(b"\x1b[>0;0;0c"),
            _ => {}
        }
    }
}
pub struct State { pub status: Status, pub parser: vt100::Parser<Replies> }
impl State {
    /// Whether the bell has rung since last asked.
    pub fn rang(&mut self) -> bool { std::mem::take(&mut self.parser.callbacks_mut().bell) }
}
fn some(n: u16) -> NonZeroU16 { NonZeroU16::new(n).unwrap_or(NonZeroU16::MIN) }

/// Dropping it ends the connection.
pub struct Session { state: Arc<Mutex<State>>, tx: UnboundedSender<Do> }
impl Session {
    pub fn start(o: Options, repaint: impl Fn() + Send + 'static) -> Session {
        let parser = vt100::Parser::new_with_callbacks(some(o.size.0), some(o.size.1), KEPT, Replies::default());
        let state = Arc::new(Mutex::new(State { status: Status::Connecting, parser }));
        let ((tx, rx), shared) = (unbounded_channel(), state.clone());
        let weak = tx.downgrade();
        std::thread::spawn(move || {
            let r = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(Error::Io).and_then(|rt| rt.block_on(run(&o, &shared, rx, weak, &repaint)));
            let status = match r { Ok(why) => Status::Closed(why), Err(Error::Untrusted { fingerprint, .. }) => Status::Key(fingerprint), Err(e) => Status::Closed(e.to_string()) };
            shared.lock().unwrap_or_else(|e| e.into_inner()).status = status;
            repaint();
        });
        Session { state, tx }
    }
    pub fn lock(&self) -> MutexGuard<'_, State> { self.state.lock().unwrap_or_else(|e| e.into_inner()) }
    pub fn send(&self, b: impl Into<Vec<u8>>) { let _ = self.tx.send(Do::Send(b.into())); }
    pub fn resize(&self, rows: u16, cols: u16) {
        let mut g = self.lock();
        if g.parser.screen().size() == (some(rows), some(cols)) { return; }
        g.parser.set_size(some(rows), some(cols));
        let _ = self.tx.send(Do::Size(rows, cols));
    }
}

/// A key's kind and fingerprint, as OpenSSH shows them.
fn describe(k: &PublicKeyOrCertificate) -> Option<String> {
    let PublicKeyOrCertificate::PublicKey { key, .. } = k else { return None };
    Some(format!("{} {}", family(&key.algorithm()), key.fingerprint(HashAlg::Sha256)))
}
/// RSA keys can sign in several ways, but are one kind of key.
fn family(a: &Algorithm) -> String { if matches!(a, Algorithm::Rsa { .. }) { "ssh-rsa".into() } else { a.as_str().into() } }

struct Check { want: String, seen: Arc<Mutex<Option<String>>> }
impl client::Handler for Check {
    type Error = russh::Error;
    async fn check_server_key(&mut self, k: &PublicKeyOrCertificate) -> std::result::Result<bool, russh::Error> {
        let Some(k) = describe(k) else { return Ok(false) };
        let ok = k == self.want;
        if !ok { *self.seen.lock().unwrap_or_else(|e| e.into_inner()) = Some(k); }
        Ok(ok)
    }
}
fn odd(e: russh::Error) -> Error { Error::Host(format!("The SSH connection failed. {e}")) }
async fn soon<T>(f: impl Future<Output = std::result::Result<T, russh::Error>>) -> Result<T> {
    tokio::time::timeout(PATIENCE, f).await.map_err(|_| Error::Host("The system stopped answering".into()))?.map_err(odd)
}

async fn run(o: &Options, state: &Mutex<State>, mut rx: tokio::sync::mpsc::UnboundedReceiver<Do>, me: tokio::sync::mpsc::WeakUnboundedSender<Do>, repaint: &(impl Fn() + Send)) -> Result<String> {
    let lock = || state.lock().unwrap_or_else(|e| e.into_inner());
    let Stream::Plain(sock) = net::connect(&o.host, o.port, None)? else { return Err(Error::Protocol("not a plain connection".into())) };
    sock.set_nonblocking(true)?;
    // A server has several keys, so ask for the kind that was checked before.
    let mut preferred = Preferred::default();
    preferred.key.to_mut().sort_by_key(|a| !o.key.starts_with(&format!("{} ", family(a))));
    let mut config = client::Config::default();
    (config.preferred, config.nodelay, config.keepalive_interval) = (preferred, true, Some(Duration::from_secs(30)));
    let seen = Arc::new(Mutex::new(None));
    let r = soon(client::connect_stream(Arc::new(config), tokio::net::TcpStream::from_std(sock)?, Check { want: o.key.clone(), seen: seen.clone() })).await;
    if let Some(k) = seen.lock().unwrap_or_else(|e| e.into_inner()).take() { return Err(Error::Untrusted { fingerprint: k, reason: String::new() }); }
    let mut h = r?;
    sign_on(&mut h, o).await?;
    if !o.keep { o.password.forget(); }

    let c = soon(h.channel_open_session()).await?;
    let (rows, cols) = { let g = lock(); let (r, c) = g.parser.screen().size(); (r.get(), c.get()) };
    // PASE knows this one without anything being installed.
    soon(c.request_pty(false, "xterm", cols.into(), rows.into(), 0, 0, &[])).await?;
    // Most servers ignore this, and use what the user's profile says.
    soon(c.set_env(false, "LANG", "EN_US.UTF-8")).await?;
    soon(c.request_shell(true)).await?;
    lock().status = Status::Connected;
    repaint();
    let (mut from, to) = c.split();
    // Apart from reading, as a long paste may have to wait while output arrives.
    let mut writer = tokio::spawn(async move {
        while let Some(d) = rx.recv().await {
            let r = match d { Do::Send(b) => to.data_bytes(b).await, Do::Size(r, c) => to.window_change(c.into(), r.into(), 0, 0).await };
            if r.is_err() { return; }
        }
        let _ = to.close().await;
    });
    let mut code = None;
    loop {
        let m = tokio::select! { m = from.wait() => m, _ = &mut writer => None };
        match m {
            Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => {
                let out = { let mut g = lock(); g.parser.process(&data); std::mem::take(&mut g.parser.callbacks_mut().out) };
                if !out.is_empty() && let Some(tx) = me.upgrade() { let _ = tx.send(Do::Send(out)); }
                repaint();
            }
            Some(ChannelMsg::ExitStatus { exit_status }) => code = Some(exit_status),
            Some(ChannelMsg::Failure) => return Err(Error::Host("The system didn't start a shell for this user".into())),
            Some(ChannelMsg::Close) | None => break,
            _ => {}
        }
    }
    writer.abort();
    let lost = h.is_closed() && code.is_none();
    let _ = tokio::time::timeout(Duration::from_secs(2), h.disconnect(Disconnect::ByApplication, "", "")).await;
    Ok(match code { Some(0) => "The shell ended.".into(), Some(n) => format!("The shell ended with exit code {n}."), None if lost => "The connection was lost.".into(), None => "The system ended the session.".into() })
}

fn listed(m: &MethodSet) -> String { m.iter().map(|k| match k { MethodKind::PublicKey => "a key file".to_string(), MethodKind::HostBased => "the computer's own identity".into(), k => <&str>::from(k).to_string() }).collect::<Vec<_>>().join(" or ") }
/// Give the password once, in whichever way the server takes it. More tries could disable the user's profile.
async fn sign_on(h: &mut client::Handle<Check>, o: &Options) -> Result<()> {
    let refused = || Error::Host("SSH didn't accept this user and password, though the system's sign-on server did. The user may not be allowed to use SSH".into());
    let more = |m: &MethodSet| Error::Host(format!("SSH accepted the password but also wants {}, which Halyard can't give", listed(m)));
    // Asking how is itself a request to sign on with nothing, which isn't counted as a wrong password.
    let how = match soon(h.authenticate_none(&o.user)).await? { AuthResult::Success => return Ok(()), AuthResult::Failure { remaining_methods, .. } => remaining_methods };
    let Some(password) = o.password.plain() else { return Err(Error::Host("The password is no longer held. Sign on again".into())) };
    if how.contains(&MethodKind::Password) {
        return match soon(h.authenticate_password(&o.user, password.as_str())).await? {
            AuthResult::Success => Ok(()),
            AuthResult::Failure { partial_success: true, remaining_methods } => Err(more(&remaining_methods)),
            _ => Err(refused()),
        };
    }
    if !how.contains(&MethodKind::KeyboardInteractive) { return Err(Error::Host(format!("SSH on this system doesn't take passwords. It wants {}", listed(&how)))); }
    let mut r = soon(h.authenticate_keyboard_interactive_start(&o.user, None)).await?;
    let mut given = false;
    // A server may ask nothing at all once or twice, but not for ever.
    for _ in 0..5 {
        let answers = match r {
            Asked::Success => return Ok(()),
            Asked::Failure { partial_success: true, remaining_methods } => return Err(more(&remaining_methods)),
            Asked::Failure { .. } => return Err(refused()),
            Asked::InfoRequest { prompts, .. } => match &prompts[..] {
                [] => vec![],
                [p] if !p.echo && !given => { given = true; vec![password.to_string()] }
                p => return Err(Error::Host(format!("SSH asked for something Halyard can't answer: {}", p.iter().map(|p| p.prompt.trim()).collect::<Vec<_>>().join(", ")))),
            },
        };
        r = soon(h.authenticate_keyboard_interactive_respond(answers)).await?;
    }
    Err(refused())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wait(s: &Session, f: impl Fn(&State) -> bool) { for _ in 0..500 { if f(&s.lock()) { return; } std::thread::sleep(Duration::from_millis(10)); } let g = s.lock(); panic!("{:?}\n{}", g.status, g.parser.screen().contents()); }
    fn go(port: u16, user: &str, password: &str, key: &str, keep: bool) -> (Session, Arc<Secret>) {
        let p = Arc::new(Secret::typed(password.to_string()).keeping());
        (Session::start(Options { host: "127.0.0.1".into(), port, user: user.into(), password: p.clone(), key: key.into(), keep, size: (24, 80) }, || {}), p)
    }
    fn key(port: u16) -> String {
        let (s, p) = go(port, "jim", "x", "", true);
        wait(&s, |s| matches!(s.status, Status::Key(_)));
        assert!(p.plain().is_some());
        let Status::Key(k) = s.lock().status.clone() else { panic!() };
        k
    }
    #[test]
    fn a_shell_from_start_to_end() {
        let port = crate::demo::start().unwrap().ssh;
        let k = key(port);
        assert!(k.starts_with("ssh-ed25519 SHA256:"), "{k}");
        let (s, p) = go(port, "jim", "Purple7Fox", &k, false);
        wait(&s, |s| s.parser.screen().contents().contains("$"));
        // Used and not wanted again.
        assert!(s.lock().status == Status::Connected && p.plain().is_none());
        s.send("size\r");
        wait(&s, |s| s.parser.screen().contents().contains("24 rows, 80 columns"));
        s.resize(30, 100);
        s.send("size\r");
        wait(&s, |s| s.parser.screen().contents().contains("30 rows, 100 columns"));
        // The demo asks where the cursor is and shows the answer.
        s.send("where\r");
        wait(&s, |s| s.parser.screen().contents().contains("cursor at [7;1R"));
        // More than a server takes at once, with its echo coming back meanwhile.
        s.send("x".repeat(300_000));
        s.send("\r");
        wait(&s, |s| s.parser.screen().contents().contains("300000 letters"));
        s.send("exit 3\r");
        wait(&s, |s| s.status == Status::Closed("The shell ended with exit code 3.".into()));
    }
    #[test]
    fn another_key_stops_it_before_the_password() {
        let port = crate::demo::start().unwrap().ssh;
        let k = key(port);
        let (s, _) = go(port, "jim", "x", "ssh-ed25519 SHA256:other", true);
        wait(&s, |s| s.status == Status::Key(k.clone()));
    }
    /// Meets a real server and stops at its key. HALYARD_SSH is host:port and the kind of key to ask for; run with --ignored.
    #[test]
    #[ignore]
    fn a_real_server_shows_its_key() {
        let at = std::env::var("HALYARD_SSH").unwrap();
        let (host, rest) = at.split_once(':').unwrap();
        let (port, kind) = rest.split_once(' ').unwrap();
        let s = Session::start(Options { host: host.into(), port: port.parse().unwrap(), user: "x".into(), password: Arc::new(Secret::typed(String::new())), key: format!("{kind} SHA256:x"), keep: true, size: (24, 80) }, || {});
        for _ in 0..300 { if s.lock().status != Status::Connecting { break; } std::thread::sleep(Duration::from_millis(100)); }
        let status = s.lock().status.clone();
        println!("{status:?}");
        assert!(matches!(status, Status::Key(k) if k.starts_with(kind)));
    }
    #[test]
    fn the_ways_to_sign_on() {
        let port = crate::demo::start().unwrap().ssh;
        let k = key(port);
        let ends = |user: &str, password: &str| { let (s, _) = go(port, user, password, &k, true); wait(&s, |s| s.status != Status::Connecting); s.lock().status.clone() };
        assert_eq!(ends("prompts", "x"), Status::Connected);
        for (user, password, want) in [("jim", "wrong", "didn't accept"), ("prompts", "wrong", "didn't accept"), ("keys", "x", "doesn't take passwords. It wants a key file"), ("codes", "x", "can't answer: Code:")] {
            assert!(matches!(ends(user, password), Status::Closed(w) if w.contains(want)), "{user}");
        }
    }
}
