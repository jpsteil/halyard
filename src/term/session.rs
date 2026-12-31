//! A live terminal session: one I/O thread sharing a [`Display`] with the UI.
use super::{stream::{record, Aid, Display}, telnet::{frame, Event, Telnet}};
use crate::net::{self, Error};
use std::io::{ErrorKind, Read, Write};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status { /// Not started.
    Idle, Connecting, Connected, Closed(String), Untrusted { fingerprint: String, reason: String } }

#[derive(Clone, Debug, Default)]
pub struct Options { pub host: String, pub port: u16, pub tls: bool, pub pin: String, pub device: String, pub wide: bool, /// One of `ebcdic::TERMINALS` by its keyboard type; empty is US English.
    pub keyboard: String, /// Skip the sign-on screen, if the system allows it.
    pub sign_on: Option<crate::host::auth::Terminal> }

pub struct Shared { pub display: Display, pub status: Status, pub system: String, pub device: String }

pub struct Session { shared: Arc<Mutex<Shared>>, tx: mpsc::Sender<Vec<u8>> }

impl Session {
    /// Connected to nothing, until something replaces it.
    pub fn idle() -> Session { Session { shared: Arc::new(Mutex::new(Shared { display: Display::new(false), status: Status::Idle, system: String::new(), device: String::new() })), tx: mpsc::channel().0 } }
    /// `wake` runs on the I/O thread whenever something visible changes.
    pub fn start(o: Options, wake: impl Fn() + Send + 'static) -> Session {
        let shared = Arc::new(Mutex::new(Shared {
            display: Display::new(o.wide), status: Status::Connecting, system: String::new(), device: String::new() }));
        lock(&shared).display.screen.page = crate::ebcdic::terminal(&o.keyboard).0;
        let (tx, rx) = mpsc::channel();
        let s = shared.clone();
        std::thread::spawn(move || {
            let end = match run(&o, &s, &rx, &wake) {
                Ok(()) => Status::Closed("The system ended the session".into()),
                Err(Error::Untrusted { fingerprint, reason }) => Status::Untrusted { fingerprint, reason },
                Err(e) => Status::Closed(e.to_string()),
            };
            let mut g = lock(&s);
            g.status = end;
            g.display.screen.locked = true;
            drop(g);
            wake();
        });
        Session { shared, tx }
    }
    pub fn lock(&self) -> MutexGuard<'_, Shared> { lock(&self.shared) }
    pub fn press(&self, aid: Aid) -> bool {
        let rec = self.lock().display.press(aid);
        rec.map(|r| self.tx.send(r)).is_some()
    }
    pub fn attention(&self) { let _ = self.tx.send(record(0x40, 0, &[])); }
    pub fn system_request(&self) { let _ = self.tx.send(record(0x04, 0, &[])); }
}

fn lock(s: &Mutex<Shared>) -> MutexGuard<'_, Shared> { s.lock().unwrap_or_else(|e| e.into_inner()) }

fn run(o: &Options, s: &Mutex<Shared>, rx: &mpsc::Receiver<Vec<u8>>, wake: &impl Fn()) -> net::Result<()> {
    let mut c = net::connect(&o.host, o.port, o.tls.then_some(o.pin.as_str()))?;
    c.set_read_timeout(Some(Duration::from_millis(12)))?;
    let mut t = Telnet::new(o.wide, &o.device);
    t.sign_on = o.sign_on.clone();
    t.keyboard = o.keyboard.clone();
    let mut buf = [0u8; 16384];
    loop {
        loop {
            match rx.try_recv() {
                Ok(r) => { c.write_all(&frame(&r))?; c.flush()?; }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
            }
        }
        let n = match c.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => continue,
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        for ev in t.feed(&buf[..n]) {
            match ev {
                Event::Send(b) => c.write_all(&b)?,
                Event::Record(r) => {
                    let replies = { let mut g = lock(s); g.status = Status::Connected; g.display.receive(&r) };
                    for r in replies { c.write_all(&frame(&r))?; }
                }
                Event::Started { system, device } => { let mut g = lock(s); g.system = system; g.device = device; }
                Event::Endless => return Err(Error::Protocol("a message that never ends".into())),
                Event::Refused { code, reason } => return Err(Error::Host(format!("{reason} ({code})"))),
            }
        }
        c.flush()?;
        wake();
    }
}
