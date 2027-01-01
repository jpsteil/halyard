//! A shell over SSH: the connection, the screen its output is drawn on, and
//! ports of the system that can be reached from this computer.
//! The server's key is checked before the password goes anywhere.
use crate::config::Forward;
use crate::host::secret::Secret;
use crate::net::{self, Error, Result, Stream};
use russh::client::{self, AuthResult, KeyboardInteractiveAuthResponse as Asked};
use russh::keys::{Algorithm, HashAlg};
use russh::{keys::PublicKeyOrCertificate, ChannelMsg, ChannelOpenFailure, Disconnect, MethodKind, MethodSet, Preferred};
use std::net::Ipv4Addr;
use std::num::NonZeroU16;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio::sync::watch;

/// How many lines that have scrolled away can be looked at again.
const KEPT: usize = 5_000;
const PATIENCE: Duration = Duration::from_secs(20);
/// How long until a port that's in use is tried again.
const AGAIN: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 3 });

pub struct Options { pub host: String, pub port: u16, pub user: String, pub password: Arc<Secret>, /// The key this server had before, as `describe` gives it; empty the first time.
    pub key: String, /// Keep the password once it has been used.
    pub keep: bool, pub size: (u16, u16), pub forwards: Vec<Forward>, /// A folder to go to once the shell is there.
    pub folder: Option<String> }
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
/// What the letters from ` to ~ stand for in a VT100's line-drawing set. Lines at heights no font has are near enough.
const DRAWN: [&str; 31] = ["◆", "▒", "␉", "␌", "␍", "␊", "°", "±", "␤", "␋", "┘", "┐", "┌", "└", "┼", "▔", "─", "─", "─", "▁", "├", "┤", "┴", "┬", "│", "≤", "≥", "π", "≠", "£", "·"];
/// Where in the output this is: text, or some part of a code.
#[derive(Clone, Copy, Default, PartialEq)]
enum At { #[default] Text, Escape, /// Choosing one of the two character sets.
    Set(usize), Skip, Params, /// Words for the terminal itself, such as a title.
    Words }
/// Programs such as Midnight Commander switch to line drawing and then send
/// letters. vt100 leaves that out, so this puts the lines in their place.
#[derive(Default)]
struct Lines { at: At, /// Whether each set is line drawing, and whether the second is in use.
    now: ([bool; 2], bool), saved: ([bool; 2], bool) }
impl Lines {
    fn drawn(&mut self, b: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(b.len());
        for &x in b {
            if self.at == At::Text && self.now.0[self.now.1 as usize] && matches!(x, b'`'..=b'~') { out.extend(DRAWN[(x - b'`') as usize].bytes()); continue; }
            out.push(x);
            self.at = match (self.at, x) {
                (_, 0x1b) => At::Escape,
                (_, 0x18 | 0x1a) => At::Text,
                (At::Words, 7) => At::Text,
                (At::Words, _) => At::Words,
                (at, 0x0e | 0x0f) => { self.now.1 = x == 0x0e; at }
                (At::Escape, b'[') => At::Params,
                (At::Escape, b']' | b'P' | b'X' | b'^' | b'_') => At::Words,
                (At::Escape, b'(') => At::Set(0),
                (At::Escape, b')') => At::Set(1),
                (At::Escape, b' '..=b'/') => At::Skip,
                (At::Escape, b'7') => { self.saved = self.now; At::Text }
                (At::Escape, b'8') => { self.now = self.saved; At::Text }
                (At::Escape, b'c') => { *self = Lines::default(); At::Text }
                (At::Set(n), b'0'..=b'~') => { self.now.0[n] = x == b'0'; At::Text }
                (At::Escape | At::Skip, b'0'..=b'~') | (At::Params, b'@'..=b'~') => At::Text,
                (at, _) => at,
            };
        }
        out
    }
}
/// How a forwarded port is doing.
#[derive(Clone, Debug, PartialEq)]
pub struct Port { pub at: Forward, /// It can be connected to here.
    pub open: bool, pub trouble: Option<String> }
pub struct State { pub status: Status, pub parser: vt100::Parser<Replies>, pub ports: Vec<Port> }
impl State {
    /// Whether the bell has rung since last asked.
    pub fn rang(&mut self) -> bool { std::mem::take(&mut self.parser.callbacks_mut().bell) }
}
fn some(n: u16) -> NonZeroU16 { NonZeroU16::new(n).unwrap_or(NonZeroU16::MIN) }

/// Dropping it ends the connection.
pub struct Session { state: Arc<Mutex<State>>, tx: UnboundedSender<Do>, forwards: watch::Sender<Vec<Forward>> }
impl Session {
    pub fn start(o: Options, repaint: impl Fn() + Send + 'static) -> Session {
        let parser = vt100::Parser::new_with_callbacks(some(o.size.0), some(o.size.1), KEPT, Replies::default());
        let state = Arc::new(Mutex::new(State { status: Status::Connecting, parser, ports: vec![] }));
        let ((tx, rx), shared) = (unbounded_channel(), state.clone());
        let weak = tx.downgrade();
        let (forwards, wanted) = watch::channel(o.forwards.clone());
        std::thread::spawn(move || {
            let r = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(Error::Io).and_then(|rt| rt.block_on(run(&o, &shared, rx, weak, wanted, &repaint)));
            let status = match r { Ok(why) => Status::Closed(why), Err(Error::Untrusted { fingerprint, .. }) => Status::Key(fingerprint), Err(e) => Status::Closed(e.to_string()) };
            let mut g = shared.lock().unwrap_or_else(|e| e.into_inner());
            (g.status, g.ports) = (status, vec![]);
            drop(g);
            repaint();
        });
        Session { state, tx, forwards }
    }
    pub fn lock(&self) -> MutexGuard<'_, State> { self.state.lock().unwrap_or_else(|e| e.into_inner()) }
    pub fn send(&self, b: impl Into<Vec<u8>>) { let _ = self.tx.send(Do::Send(b.into())); }
    /// Have these ports forwarded from now on, and no others.
    pub fn forward(&self, v: &[Forward]) { self.forwards.send_replace(v.to_vec()); }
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

async fn run(o: &Options, state: &Mutex<State>, mut rx: tokio::sync::mpsc::UnboundedReceiver<Do>, me: tokio::sync::mpsc::WeakUnboundedSender<Do>, mut wanted: watch::Receiver<Vec<Forward>>, repaint: &(impl Fn() + Send)) -> Result<String> {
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
    let (mut code, mut lines, mut folder) = (None, Lines::default(), o.folder.clone());
    let h = Arc::new(h);
    let (tell, mut news) = unbounded_channel::<Port>();
    let mut open: Vec<(Forward, tokio::task::JoinHandle<()>)> = vec![];
    wanted.mark_changed();
    loop {
        let m = tokio::select! {
            m = from.wait() => m,
            _ = &mut writer => None,
            Ok(()) = wanted.changed() => {
                let list = wanted.borrow_and_update().clone();
                open.retain(|(f, t)| { let keep = list.contains(f); if !keep { t.abort(); } keep });
                for f in &list { if !open.iter().any(|o| o.0 == *f) { open.push((*f, tokio::spawn(forward(h.clone(), *f, tell.clone())))); } }
                let mut g = lock();
                g.ports = list.iter().map(|f| g.ports.iter().find(|p| p.at == *f).cloned().unwrap_or(Port { at: *f, open: false, trouble: None })).collect();
                drop(g);
                repaint();
                continue;
            }
            Some(p) = news.recv() => { if let Some(x) = lock().ports.iter_mut().find(|x| x.at == p.at) { *x = p; } repaint(); continue; }
        };
        match m {
            Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => {
                let out = { let mut g = lock(); g.parser.process(&lines.drawn(&data)); std::mem::take(&mut g.parser.callbacks_mut().out) };
                if !out.is_empty() && let Some(tx) = me.upgrade() { let _ = tx.send(Do::Send(out)); }
                // Typed, as people do it, since any shell takes that. Waiting until it has started keeps the typing from showing twice.
                if let Some(f) = folder.take() {
                    let me = me.clone();
                    tokio::spawn(async move { tokio::time::sleep(Duration::from_millis(300)).await; if let Some(tx) = me.upgrade() { let _ = tx.send(Do::Send(format!("cd {}\r", crate::host::ifs::word(&f)).into_bytes())); } });
                }
                repaint();
            }
            Some(ChannelMsg::ExitStatus { exit_status }) => code = Some(exit_status),
            Some(ChannelMsg::Failure) => return Err(Error::Host("The system didn't start a shell for this user".into())),
            Some(ChannelMsg::Close) | None => break,
            _ => {}
        }
    }
    writer.abort();
    for (_, t) in open { t.abort(); }
    let lost = h.is_closed() && code.is_none();
    let _ = tokio::time::timeout(Duration::from_secs(2), h.disconnect(Disconnect::ByApplication, "", "")).await;
    Ok(match code { Some(0) => "The shell ended.".into(), Some(n) => format!("The shell ended with exit code {n}."), None if lost => "The connection was lost.".into(), None => "The system ended the session.".into() })
}

/// Pass on what connects to a port here. Ending it ends those connections too.
async fn forward(h: Arc<client::Handle<Check>>, at: Forward, tell: UnboundedSender<Port>) {
    let mut said = false;
    let listen = loop {
        // Only this computer can connect.
        match TcpListener::bind((Ipv4Addr::LOCALHOST, at.here)).await {
            Ok(l) => break l,
            Err(e) if !said => {
                let why = match e.kind() {
                    std::io::ErrorKind::AddrInUse => "In use on this computer, perhaps by another SSH tab. Halyard keeps trying".into(),
                    std::io::ErrorKind::PermissionDenied => "This computer doesn't let Halyard use that port. Try another above 1023".into(),
                    _ => format!("This port can't be used here. {e}"),
                };
                let _ = tell.send(Port { at, open: false, trouble: Some(why) });
                said = true;
            }
            Err(_) => {}
        }
        // Another tab may let go of it.
        tokio::time::sleep(AGAIN).await;
    };
    let _ = tell.send(Port { at, open: true, trouble: None });
    let mut busy = tokio::task::JoinSet::new();
    loop {
        let r = tokio::select! { r = listen.accept() => r, Some(_) = busy.join_next() => continue };
        let Ok((mut s, from)) = r else { tokio::time::sleep(Duration::from_millis(200)).await; continue };
        let (h, tell) = (h.clone(), tell.clone());
        busy.spawn(async move {
            let _ = s.set_nodelay(true);
            let r = h.channel_open_direct_tcpip("localhost", at.there.into(), "127.0.0.1", from.port().into()).await;
            let trouble = match &r {
                Ok(_) => None,
                Err(russh::Error::ChannelOpenFailure(ChannelOpenFailure::ConnectFailed)) => Some(format!("Nothing answered on port {} of the system. Is the program running?", at.there)),
                Err(russh::Error::ChannelOpenFailure(ChannelOpenFailure::AdministrativelyProhibited)) => Some("The system's SSH server doesn't allow this".into()),
                Err(e) => Some(format!("The system couldn't connect to it. {e}")),
            };
            let _ = tell.send(Port { at, open: true, trouble });
            if let Ok(c) = r { let _ = tokio::io::copy_bidirectional(&mut s, &mut c.into_stream()).await; }
        });
    }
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
        (Session::start(Options { host: "127.0.0.1".into(), port, user: user.into(), password: p.clone(), key: key.into(), keep, size: (24, 80), forwards: vec![], folder: None }, || {}), p)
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
    fn line_drawing_as_a_vt100_does_it() {
        // Whole and a byte at a time, as it may arrive in any pieces.
        let see = |s: &str| {
            let all = String::from_utf8(Lines::default().drawn(s.as_bytes())).unwrap();
            let mut l = Lines::default();
            assert_eq!(s.bytes().flat_map(|b| l.drawn(&[b])).collect::<Vec<_>>(), all.as_bytes());
            let mut p = vt100::Parser::new(some(4), some(20), 0);
            p.process(all.as_bytes());
            p.screen().contents()
        };
        assert_eq!(see("\x1b(0lqwqk\x1b(B\r\n\x1b(0x\x1b(B q \x1b(0x\x1b(B\r\n\x1b(0mqvqj\x1b(B done"), "┌─┬─┐\n│ q │\n└─┴─┘ done");
        // The second set, which two control characters switch to and from.
        assert_eq!(see("q\x1b)0q\x0eqqx\x0fqx"), "qq──│qx");
        // Colours, titles and other codes inside it are still codes, and accents are still text.
        assert_eq!(see("\x1b(0q\x1b[1;31mq\x1b]0;quick\x07q\x1b]0;xx\x1b\\q\x1b[Kq\x1b=qé"), "──────é");
        // Kept with the cursor, and ended by a reset or another set.
        assert_eq!(see("\x1b7\x1b(0\x1b8q\x1b(0\x1b(Aq\x1b(0\x1bcq"), "q");
        assert_eq!(see("\x1b(0`afg~"), "◆▒°±·");
    }
    fn free() -> u16 { std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port() }
    fn ports_say(s: &Session, open: bool, what: &str) { wait(s, |s| s.ports.first().is_some_and(|p| p.open == open && p.trouble.as_deref().unwrap_or_default().contains(what) && p.trouble.is_none() == what.is_empty())); }
    fn dial(port: u16) -> std::net::TcpStream { let s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap(); s.set_read_timeout(Some(Duration::from_secs(10))).unwrap(); s }
    #[test]
    fn ports_of_the_system_reached_from_here() {
        use std::io::{Read, Write};
        let port = crate::demo::start().unwrap().ssh;
        let (s, _) = go(port, "jim", "x", &key(port), true);
        wait(&s, |s| s.parser.screen().contents().contains('$'));
        let (web, echo, endless) = (Forward { here: free(), there: 3000 }, Forward { here: free(), there: 7 }, Forward { here: free(), there: 19 });
        s.forward(&[web, echo, endless]);
        wait(&s, |s| s.ports.len() == 3 && s.ports.iter().all(|p| p.open));
        // The page ends when the system closes it.
        let mut c = dial(web.here);
        c.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
        let mut page = String::new();
        c.read_to_string(&mut page).unwrap();
        assert!(page.starts_with("HTTP/1.1 200 OK") && page.contains("Hello from the demo"), "{page}");
        // One that isn't being read holds up neither the shell nor another.
        let mut stuck = dial(endless.here);
        stuck.write_all(b"x").unwrap();
        std::thread::sleep(Duration::from_millis(300));
        s.send("size\r");
        wait(&s, |s| s.parser.screen().contents().contains("24 rows, 80 columns"));
        // Much goes both ways at once, and all of it is back after this end stops sending.
        let sent: Vec<u8> = (0..5_000_000u32).map(|n| (n % 251) as u8).collect();
        let (c, mut back, part) = (dial(echo.here), vec![], sent.clone());
        let mut to = c.try_clone().unwrap();
        let t = std::thread::spawn(move || { to.write_all(&part).unwrap(); to.shutdown(std::net::Shutdown::Write).unwrap(); });
        (&c).read_to_end(&mut back).unwrap();
        t.join().unwrap();
        assert!(back == sent, "{} came back", back.len());
        // Taken off the list, it ends along with what it carried, and the others stay.
        s.forward(&[echo]);
        wait(&s, |s| s.ports.len() == 1 && s.ports[0].open);
        let mut rest = vec![];
        let _ = stuck.read_to_end(&mut rest);
        assert!(std::net::TcpStream::connect(("127.0.0.1", endless.here)).is_err());
        dial(echo.here).write_all(b"still").unwrap();
        // The end of the shell is the end of the ports.
        s.send("exit\r");
        wait(&s, |s| matches!(s.status, Status::Closed(_)) && s.ports.is_empty());
        assert!(std::net::TcpStream::connect(("127.0.0.1", echo.here)).is_err());
    }
    #[test]
    fn ports_that_dont_work_say_why() {
        use std::io::Read;
        let port = crate::demo::start().unwrap().ssh;
        let k = key(port);
        let (a, _) = go(port, "jim", "x", &k, true);
        for (there, why) in [(4000, "Nothing answered on port 4000"), (22, "doesn't allow")] {
            let f = Forward { here: free(), there };
            a.forward(&[f]);
            ports_say(&a, true, "");
            assert_eq!(dial(f.here).read(&mut [0; 9]).unwrap_or(0), 0);
            ports_say(&a, true, why);
        }
        // Two tabs with the same one: the second gets it once the first is gone.
        let f = Forward { here: free(), there: 3000 };
        a.forward(&[f]);
        ports_say(&a, true, "");
        let (b, _) = go(port, "jim", "x", &k, true);
        b.forward(&[f]);
        ports_say(&b, false, "In use on this computer");
        drop(a);
        ports_say(&b, true, "");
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
        let s = Session::start(Options { host: host.into(), port: port.parse().unwrap(), user: "x".into(), password: Arc::new(Secret::typed(String::new())), key: format!("{kind} SHA256:x"), keep: true, size: (24, 80), forwards: vec![], folder: None }, || {});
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
