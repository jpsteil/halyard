//! A small fictional host for tests and for trying the app without a system.
//! It speaks the real wire protocols on loopback: TN5250E, sign-on, file and print.
use crate::ebcdic::{encode, encode_padded};
use crate::host::packet::{from_utf16, utf16, Packet, DATABASE, FILE, PRINT, SIGNON};
use crate::host::Ports;
use crate::term::{stream::record, telnet::frame};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};

pub struct Demo { pub telnet: u16, pub ssh: u16, pub ports: Ports }

fn serve(f: impl Fn(TcpStream) -> Option<()> + Send + Sync + Copy + 'static) -> std::io::Result<u16> {
    let l = TcpListener::bind(("127.0.0.1", 0))?;
    let port = l.local_addr()?.port();
    std::thread::spawn(move || for s in l.incoming().flatten() {
        #[cfg(test)]
        if let Ok(s) = s.try_clone() { OPEN.lock().unwrap_or_else(|e| e.into_inner()).push((port, s)); }
        std::thread::spawn(move || f(s));
    });
    Ok(port)
}
#[cfg(test)]
static OPEN: std::sync::Mutex<Vec<(u16, TcpStream)>> = std::sync::Mutex::new(vec![]);
/// Close all connections to these ports, as a restart does. How many there were.
#[cfg(test)]
pub fn restart(ports: &Ports) -> usize {
    let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    let (gone, left): (Vec<_>, Vec<_>) = open.drain(..).partition(|(p, _)| [ports.file, ports.print, ports.database].contains(p));
    *open = left;
    let n = gone.iter().filter(|(_, s)| s.shutdown(std::net::Shutdown::Both).is_ok()).count();
    // On a busy computer the other end can take a moment to hear of it.
    std::thread::sleep(std::time::Duration::from_millis(150));
    n
}
/// A port for a test to listen on later. Systems hand out higher ones by themselves, to other
/// tests' servers and connections too, so one of those could be taken again before it's used.
#[cfg(test)]
pub fn free() -> u16 {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    // Tests running in another process begin elsewhere.
    std::iter::repeat_with(|| 20_000 + ((std::process::id().wrapping_mul(64).wrapping_add(NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst))) % 12_000) as u16)
        .find(|p| TcpListener::bind(("127.0.0.1", *p)).is_ok()).unwrap()
}
#[cfg(test)]
static CUT: std::sync::Mutex<Vec<u16>> = std::sync::Mutex::new(vec![]);
/// Close the connection instead of answering, for the next so many requests to these ports.
#[cfg(test)]
pub fn cut(ports: &Ports, times: usize) { for p in [ports.file, ports.print, ports.database] { CUT.lock().unwrap_or_else(|e| e.into_inner()).extend(std::iter::repeat_n(p, times)); } }
/// How many files each of these ports searched with SQL, for the demos that have the service.
#[cfg(test)]
static SEARCHED: std::sync::Mutex<std::collections::BTreeMap<u16, usize>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
/// Have the SQL service for SPOOL files, which the demo lacks otherwise in tests.
#[cfg(test)]
pub fn searches(ports: &Ports) { SEARCHED.lock().unwrap_or_else(|e| e.into_inner()).insert(ports.database, 0); }
#[cfg(test)]
pub fn searched(ports: &Ports) -> usize { SEARCHED.lock().unwrap_or_else(|e| e.into_inner()).get(&ports.database).copied().unwrap_or(0) }
/// The SQL service that searches SPOOL files. Like the real one, it leaves out what it can't read.
fn search_spool(sql: &str, _port: u16) -> Plan {
    #[cfg(test)]
    if !SEARCHED.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&_port) { return Plan::Refuse(-204, "42704", "SPOOLED_FILE_DATA in SYSTOOLS type *N not found.".into()); }
    let want = sql.split_once("UPPER(D.T), '").and_then(|a| a.1.split_once("', '')")).map_or("", |a| a.0).replace("''", "'");
    let list = printed();
    let rows: Vec<Vec<Cell>> = sql.split("SELECT ").filter_map(|f| {
        let (n, f) = f.split_once(" AS N, '")?;
        let (job, f) = f.split_once("' AS J, '")?;
        let (name, f) = f.split_once("' AS S, ")?;
        let number: usize = f.split_once(" AS K")?.0.parse().ok()?;
        let x = list.iter().enumerate().find(|(i, x)| x.0 == name && job == format!("123456/{}/{}", x.5, x.1) && number == if name == "DAYEND" { *i } else { 1 })?.1;
        if name == "INVLIST" { return None; }
        std::thread::sleep(std::time::Duration::from_millis(5));
        let hits: usize = crate::host::scs::to_pages(&report(x.0, x.1, x.2)).iter().map(|p| p.to_uppercase().matches(&want).count()).sum();
        Some(vec![int(n.parse().ok()?), int(hits as i32)])
    }).collect();
    #[cfg(test)]
    if let Some(n) = SEARCHED.lock().unwrap_or_else(|e| e.into_inner()).get_mut(&_port) { *n += rows.len(); }
    Plan::Rows(Table { fields: vec![("N", 496, 4, 10, 0, 0), ("HITS", 496, 4, 10, 0, 0)], rows })
}
fn asked(s: &mut TcpStream) -> Option<Packet> {
    let r = Packet::receive(s).ok()?;
    #[cfg(test)]
    {
        let (port, mut cut) = (s.local_addr().ok()?.port(), CUT.lock().unwrap_or_else(|e| e.into_inner()));
        // Closing a cursor gets no answer. It can arrive late, and mustn't be taken for what's asked next.
        let silent = r.u16(6).ok()? == DATABASE && r.u32(20).ok()? & 0x8000_0000 == 0;
        if let Some(i) = cut.iter().position(|p| *p == port && !silent) { cut.remove(i); let _ = s.shutdown(std::net::Shutdown::Both); return None; }
    }
    Some(r)
}

/// Something that isn't IBM i but speaks its protocols.
#[cfg(test)]
pub fn another() -> std::io::Result<Demo> { let d = start()?; Ok(Demo { ports: Ports { database: serve(|s| { OTHER.set(true); database(s) })?, ..d.ports }, ..d }) }
/// One whose user has limited capability.
#[cfg(test)]
pub fn limited() -> std::io::Result<Demo> { let d = start()?; Ok(Demo { ports: Ports { database: serve(|s| { LIMITED.set(true); database(s) })?, ..d.ports }, ..d }) }
pub fn start() -> std::io::Result<Demo> {
    Ok(Demo { telnet: serve(terminal)?, ssh: serve(shell)?, ports: Ports { signon: serve(sign_on)?, file: serve(files)?, print: serve(print)?, database: serve(database)? } })
}

// ---- SSH ------------------------------------------------------------------

/// A shell with a few commands of its own. Nothing is really run.
struct Shell { user: String, line: String, folder: String, size: (u32, u32), /// Letters typed that weren't kept.
    long: usize, /// Channels that carry a port rather than the shell.
    ports: std::collections::HashSet<ChannelId> }
/// The same for as long as the demo is open.
fn host_key() -> Option<russh::keys::PrivateKey> {
    static SEED: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    let seed = SEED.get_or_init(|| { let mut b = [0; 32]; let _ = getrandom::fill(&mut b); b });
    russh::keys::PrivateKey::new(russh::keys::ssh_key::private::Ed25519Keypair::from_seed(seed).into(), "").ok()
}
fn shell(s: TcpStream) -> Option<()> {
    s.set_nonblocking(true).ok()?;
    let mut config = russh::server::Config::default();
    (config.keys, config.auth_rejection_time) = (vec![host_key()?], std::time::Duration::ZERO);
    tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?.block_on(async {
        let h = Shell { user: String::new(), line: String::new(), folder: "/home/demo".into(), size: (0, 0), long: 0, ports: Default::default() };
        russh::server::run_stream(std::sync::Arc::new(config), tokio::net::TcpStream::from_std(s).ok()?, h).await.ok()?.await.ok()
    })
}
use russh::{server::{Auth, Msg, Response, Session}, Channel, ChannelId, MethodKind, MethodSet, Pty};
type Went<T> = Result<T, russh::Error>;
fn reject(m: MethodKind) -> Auth { Auth::Reject { proceed_with_methods: Some(MethodSet::from(&[m][..])), partial_success: false } }
impl Shell {
    fn way(&self) -> MethodKind { match self.user.as_str() { "prompts" | "codes" => MethodKind::KeyboardInteractive, "keys" => MethodKind::PublicKey, _ => MethodKind::Password } }
    fn enter(&mut self) -> (String, Option<u32>) {
        let l = std::mem::take(&mut self.line);
        let long = std::mem::take(&mut self.long);
        let out = match l.trim() {
            _ if long > 0 => format!("{} letters\r\n", l.len() + long),
            "" => String::new(),
            "size" => format!("{} rows, {} columns\r\n", self.size.0, self.size.1),
            "where" => "\x1b[6n".into(),
            "ls" => "\x1b[1;34mbin\x1b[0m  \x1b[1;34mweb\x1b[0m  \x1b[32mstart.sh\x1b[0m  notes.txt  \x1b[31mold.tar.gz\x1b[0m\r\n".into(),
            "pwd" => format!("{}\r\n", self.folder),
            x if x.starts_with("cd ") => { self.folder = x[3..].replace(r"'\''", "\0").replace('\'', "").replace('\0', "'"); String::new() }
            // The old way, with letters for lines.
            "box" => "\x1b(0lqqqqqqqqqqwqqqqqqqqqqk\x1b(B\r\n\x1b(0x\x1b(B\x1b[33m Name     \x1b[0m\x1b(0x\x1b(B\x1b[33m Size     \x1b[0m\x1b(0x\x1b(B\r\n\x1b(0tqqqqqqqqqqnqqqqqqqqqqu\x1b(B\r\n\x1b(0x\x1b(B /..      \x1b(0x\x1b(B UP--DIR  \x1b(0x\x1b(B\r\n\x1b(0mqqqqqqqqqqvqqqqqqqqqqj\x1b(B\r\n".into(),
            "lines" => (1..=200).map(|n| format!("line {n}\r\n")).collect(),
            "full" => "\x1b[?1049h\x1b[2J\x1b[H\x1b[7m A full-screen program \x1b[0m".into(),
            "help" => "This is a pretend shell. It knows ls, cd, pwd, size, lines, box, full and exit.\r\n".into(),
            x if x == "exit" || x.starts_with("exit ") => return ("logout\r\n".into(), Some(x[4..].trim().parse().unwrap_or(0))),
            x => format!("{}: not found. Try help.\r\n", x.split(' ').next().unwrap_or(x)),
        };
        (if l.trim() == "full" || l.trim() == "where" { out } else { out + "$ " }, None)
    }
}
impl russh::server::Handler for Shell {
    type Error = russh::Error;
    async fn auth_none(&mut self, user: &str) -> Went<Auth> { self.user = user.into(); Ok(reject(self.way())) }
    async fn auth_password(&mut self, _: &str, p: &str) -> Went<Auth> { Ok(if p == "wrong" { reject(self.way()) } else { Auth::Accept }) }
    async fn auth_keyboard_interactive<'a>(&'a mut self, _: &str, _: &str, r: Option<Response<'a>>) -> Went<Auth> {
        let Some(mut r) = r else {
            let p = if self.user == "codes" { ("Code: ".into(), true) } else { ("Password: ".into(), false) };
            return Ok(Auth::Partial { name: "".into(), instructions: "".into(), prompts: vec![p].into() });
        };
        Ok(if r.next().is_some_and(|b| b.as_ref() == b"wrong") { reject(self.way()) } else { Auth::Accept })
    }
    async fn channel_open_session(&mut self, _: Channel<Msg>, reply: russh::server::ChannelOpenHandle, _: &mut Session) -> Went<()> { reply.accept().await; Ok(()) }
    /// Pretend programs: a web page, and the old echo and character generator services.
    async fn channel_open_direct_tcpip(&mut self, c: Channel<Msg>, _: &str, port: u32, _: &str, _: u32, reply: russh::server::ChannelOpenHandle, _: &mut Session) -> Went<()> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        if port == 22 { reply.reject(russh::ChannelOpenFailure::AdministrativelyProhibited).await; return Ok(()); }
        if !matches!(port, 3000 | 7 | 19) { reply.reject(russh::ChannelOpenFailure::ConnectFailed).await; return Ok(()); }
        self.ports.insert(c.id());
        reply.accept().await;
        tokio::spawn(async move {
            let (mut from, mut to) = tokio::io::split(c.into_stream());
            match port {
                7 => { tokio::io::copy(&mut from, &mut to).await?; }
                19 => while to.write_all(&[b'x'; 4096]).await.is_ok() {},
                _ => {
                    let _ = from.read(&mut [0; 4096]).await?;
                    let page = "<!doctype html><title>Halyard demo</title><body style='font:20px sans-serif;margin:3em'><h1>Hello from the demo</h1><p>This page came through SSH.";
                    to.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len()).as_bytes()).await?;
                }
            }
            to.shutdown().await
        });
        Ok(())
    }
    async fn pty_request(&mut self, _: ChannelId, _: &str, cols: u32, rows: u32, _: u32, _: u32, _: &[(Pty, u32)], _: &mut Session) -> Went<()> { self.size = (rows, cols); Ok(()) }
    async fn window_change_request(&mut self, _: ChannelId, cols: u32, rows: u32, _: u32, _: u32, _: &mut Session) -> Went<()> { self.size = (rows, cols); Ok(()) }
    async fn shell_request(&mut self, c: ChannelId, s: &mut Session) -> Went<()> {
        s.channel_success(c)?;
        s.data(c, b"Welcome to the demo. Type help to see what it can do.\r\n$ ".to_vec())
    }
    async fn data(&mut self, c: ChannelId, b: &[u8], s: &mut Session) -> Went<()> {
        if self.ports.contains(&c) { return Ok(()); }
        // The answer to "where".
        if b.starts_with(b"\x1b[") && b.ends_with(b"R") { return s.data(c, format!("cursor at {}\r\n$ ", String::from_utf8_lossy(&b[1..])).into_bytes()); }
        let mut out = String::new();
        for x in String::from_utf8_lossy(b).chars() {
            match x {
                '\r' => {
                    let (t, end) = self.enter();
                    out += "\r\n";
                    out += &t;
                    if let Some(n) = end { s.data(c, out.into_bytes())?; s.exit_status_request(c, n)?; return s.close(c); }
                }
                '\x7f' => if self.line.pop().is_some() { out += "\x08 \x08"; },
                // Leaves the full-screen program.
                'q' if self.line.is_empty() => out += "\x1b[?1049l$ ",
                '\x03' => { self.line.clear(); out += "^C\r\n$ "; }
                x if x < ' ' => {}
                x => { if self.line.len() < 10_000 { self.line.push(x); } else { self.long += 1; } out.push(x); }
            }
        }
        s.data(c, out.into_bytes())
    }
}

// ---- terminal -------------------------------------------------------------

struct Panel(Vec<u8>);
impl Panel {
    fn new() -> Self { Panel(vec![0x04, 0x40, 0x04, 0x11, 0x20, 0x08, 0x01, 7, 0, 0, 0, 24, 0, 0, 0]) }
    fn text(mut self, r: u8, c: u8, attr: u8, s: &str) -> Self {
        self.0.extend([0x11, r, c, attr]);
        self.0.extend(encode(s));
        self.0.push(0x20);
        self
    }
    fn field(mut self, r: u8, c: u8, attr: u8, ffw: u16, len: u16) -> Self {
        self.0.extend([0x11, r, c, 0x1D]);
        self.0.extend(ffw.to_be_bytes());
        self.0.push(attr);
        self.0.extend(len.to_be_bytes());
        self
    }
    fn cursor(mut self, r: u8, c: u8) -> Vec<u8> {
        self.0.extend([0x13, r, c, 0x04, 0x52, 0, 0]);
        record(0, 3, &self.0)
    }
}
fn sign_on_panel() -> Vec<u8> {
    Panel::new().text(1, 34, 0x22, "Sign On").text(2, 48, 0x20, "System  . . . . . :").text(2, 69, 0x22, "DEMO")
        .text(6, 16, 0x20, "User  . . . . . . . . . . . . . .").field(6, 52, 0x24, 0x4020, 10)
        .text(7, 16, 0x20, "Password  . . . . . . . . . . . .").field(7, 52, 0x27, 0x4000, 10)
        .text(20, 16, 0x3A, "Demo host: any user and password will do.").cursor(6, 53)
}
fn menu(user: &str) -> Vec<u8> {
    let mut p = Panel::new().text(1, 2, 0x3A, "DEMOMENU").text(1, 31, 0x22, "Demo Main Menu").text(2, 61, 0x20, "User:").text(2, 68, 0x30, user)
        .text(3, 2, 0x20, "Select one of the following:");
    for (i, s) in ["Work with orders", "Work with customers", "Inventory inquiry", "Reports"].iter().enumerate() {
        p = p.text(5 + i as u8, 6, 0x20, &format!("{}. {s}", i + 1));
    }
    p.text(10, 5, 0x20, "90. Sign off").text(19, 2, 0x20, "Selection or command").text(20, 2, 0x22, "===>").field(20, 7, 0x24, 0x4000, 70)
        .text(22, 2, 0x3A, "F3=Exit   F12=Cancel").cursor(20, 8)
}
fn orders(second: bool) -> Vec<u8> {
    let mut rows = [("10231", "Alder & Finch", "Shipped", 0x20, "1,204.50"), ("10232", "Northway Tools", "Open", 0x32, "318.00"),
        ("10233", "Bracken Supply", "On hold", 0x28, "9,870.25"), ("10234", "Quill Stationers", "Open", 0x32, "45.99"),
        ("10235", "Harbour Lane Cafe", "Shipped", 0x20, "612.10")];
    if second {
        rows = [("10236", "Mill Street Books", "Shipped", 0x20, "89.50"), ("10237", "Tern & Sons", "Open", 0x32, "2,410.00"), ("10238", "Oakfield Nursery", "Shipped", 0x20, "157.25"), ("10239", "Lantern Supply", "On hold", 0x28, "730.00"), ("10240", "Pier Nine Marine", "Open", 0x32, "1,096.80")];
    }
    let mut p = Panel::new().text(1, 31, 0x22, "Work with Orders").text(3, 2, 0x3A, "Type options, press Enter.   2=Change   5=Display")
        .text(5, 2, 0x22, "Opt  Order  Customer              Status        Amount");
    for (i, (n, c, s, a, amt)) in rows.iter().enumerate() {
        let r = 6 + i as u8;
        p = p.field(r, 2, 0x24, 0x4500, 2).text(r, 7, 0x20, n).text(r, 14, 0x20, c).text(r, 36, *a, s).text(r, 48, 0x20, &format!("{amt:>10}"));
    }
    p.text(11, 70, 0x22, if second { "Bottom" } else { "More..." }).text(22, 2, 0x3A, "F3=Exit   F5=Refresh   F12=Cancel").cursor(6, 3)
}

fn terminal(mut s: TcpStream) -> Option<()> {
    const HELLO: [u8; 18] = [255, 253, 39, 255, 253, 24, 255, 253, 25, 255, 251, 25, 255, 253, 0, 255, 251, 0];
    s.write_all(&HELLO).ok()?;
    s.write_all(b"\xff\xfa\x27\x01\x03IBMRSEED\x07\x07\x07\x07\x07\x07\x07\x07\x03IBMSUBSPW\x00\x03\xff\xf0\xff\xfa\x18\x01\xff\xf0").ok()?;
    let mut buf = [0u8; 4096];
    let mut acc: Vec<u8> = vec![];
    // The answer may sign on straight away, as any user.
    let mut user = loop {
        let n = s.read(&mut buf).ok().filter(|&n| n > 0)?;
        acc.extend_from_slice(&buf[..n]);
        let Some(a) = acc.windows(4).position(|w| w == [255, 250, 39, 0]) else { continue };
        let Some(b) = acc[a..].windows(2).position(|w| w == [255, 240]) else { continue };
        let reply = &acc[a + 4..a + b];
        let name = reply.strip_prefix(b"\0USER\x01").filter(|_| reply.windows(10).any(|w| w == b"\x03IBMSUBSPW")).and_then(|r| r.split(|b| *b == 3).next());
        break name.map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default();
    };
    let mut boot = vec![0u8; 10];
    boot[..5].copy_from_slice(&[0, 0x49, 0x12, 0xA0, 0x90]);
    boot.resize(16, 0);
    boot.extend(encode("I902"));
    boot.extend(encode_padded("DEMO", 8));
    boot.extend(encode_padded("HALYARD1", 10));
    s.write_all(&frame(&boot)).ok()?;
    s.write_all(&frame(&if user.is_empty() { sign_on_panel() } else { menu(&user) })).ok()?;
    let mut at = if user.is_empty() { "signon" } else { "menu" };
    loop {
        let n = s.read(&mut buf).ok().filter(|&n| n > 0)?;
        acc.extend_from_slice(&buf[..n]);
        while let Some(end) = acc.windows(2).position(|w| w == [255, 239]) {
            let chunk: Vec<u8> = acc.drain(..end + 2).collect();
            // Negotiation replies precede the first record; skip to its header.
            let Some(h) = chunk.windows(2).position(|w| w == [0x12, 0xA0]).filter(|&h| h >= 2) else { continue };
            let r = &chunk[h - 2..chunk.len() - 2];
            let Some(&[_, _, aid]) = r.get(10..13) else { continue };
            let field = |k: usize| r[13..].split(|&b| b == 0x11).skip(1).nth(k).and_then(|f| f.get(2..)).map(|f| crate::ebcdic::decode(f).trim().to_string()).unwrap_or_default();
            let out = match (at, aid) {
                ("signon", 0xF1) if !field(0).is_empty() => { user = field(0); at = "menu"; menu(&user) }
                ("signon", _) => error("Enter a user name."),
                ("menu", 0x33) => { at = "signon"; sign_on_panel() }
                ("menu", 0xF1) => match field(0).as_str() {
                    "1" => { at = "orders"; orders(false) }
                    "90" => { at = "signon"; sign_on_panel() }
                    "" => menu(&user),
                    _ => error("That option isn't part of the demo."),
                },
                ("orders" | "orders2", 0x33 | 0x3C) => { at = "menu"; menu(&user) }
                ("orders" | "orders2", 0xF1 | 0x35) => orders(at == "orders2"),
                ("orders", 0xF5) => { at = "orders2"; orders(true) }
                ("orders2", 0xF4) => { at = "orders"; orders(false) }
                ("orders" | "orders2", 0xF4 | 0xF5) => error("There are no more orders that way."),
                _ => error("Function key not allowed."),
            };
            s.write_all(&frame(&out)).ok()?;
        }
    }
}
fn error(m: &str) -> Vec<u8> {
    let mut d = vec![0x04, 0x21, 0x22];
    d.extend(encode(m));
    d.extend([0x04, 0x52, 0, 0]);
    record(0, 3, &d)
}

// ---- host servers -----------------------------------------------------------

fn sign_on(mut s: TcpStream) -> Option<()> {
    Packet::receive(&mut s).ok()?;
    Packet::new(SIGNON, 0xF003, &[0; 4]).section(0x1101, &0x0007_0500u32.to_be_bytes()).section(0x1102, &[0, 10])
        .section(0x1103, &[7; 8]).section(0x1119, &[3]).send(&mut s).ok()?;
    let r = Packet::receive(&mut s).ok()?;
    // The user name "WRONG" exercises the failure path.
    let bad = r.sections_at(21).iter().any(|x| x.0 == 0x1104 && x.1.starts_with(&encode("WRONG ")));
    Packet::new(SIGNON, 0xF004, &if bad { [0, 3, 0, 0x0B] } else { [0; 4] }).send(&mut s).ok()
}
fn handshake(s: &mut TcpStream, id: u16) -> Option<()> {
    Packet::receive(s).ok()?;
    Packet::new(id, 0xF001, &[0, 0, 0, 0, 9, 9, 9, 9, 9, 9, 9, 9]).send(s).ok()?;
    let r = Packet::receive(s).ok()?;
    if r.sections_at(22).first().map(|x| x.1.len()) != Some(20) { return None; }
    Packet::new(id, 0xF002, &[0; 4]).send(s).ok()
}

const NOTES: &str = "Demo notes\n==========\n\nThis file is served by the built-in demo host.\nBrowse, preview and download work the same way on a real system.\n";
const LONG: usize = 100_000;
/// Several blocks long, with no two lines alike.
fn long() -> &'static [u8] {
    static TEXT: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    TEXT.get_or_init(|| (0..LONG / 10).flat_map(|i| format!("line{i:05}\n").into_bytes()).collect())
}
/// What AI tools make, which every connection sees.
static SHARED: std::sync::Mutex<Tree> = std::sync::Mutex::new(Tree::new());
/// Whether a shell command left its folder behind.
#[cfg(test)]
pub fn leftovers() -> bool { SHARED.lock().unwrap_or_else(|e| e.into_inner()).keys().any(|k| k.starts_with("/tmp/halyard-")) }
/// Make a folder every connection sees.
#[cfg(test)]
pub fn folder(path: &str) { SHARED.lock().unwrap_or_else(|e| e.into_inner()).insert(path.into(), None); }
/// Make a file, and a member in a source file of its own, that outlast connections.
#[cfg(test)]
pub fn lasting(path: &str, member: &str) {
    SHARED.lock().unwrap_or_else(|e| e.into_inner()).insert(path.into(), Some(NOTES.into()));
    let (file, _) = member.split_once('/').unwrap();
    let mut all = sources();
    for n in [format!("{file}/"), member.into()] { all.insert(n, vec![(100, 240_115, "**free".into())]); }
}
fn shared(path: &str) -> bool { path.starts_with("/home/demo/ai") || path.starts_with("/tmp/halyard-") }
/// Paths to contents; `None` is a folder. Each connection starts afresh, except for what's shared.
type Tree = std::collections::BTreeMap<String, Option<Vec<u8>>>;
fn tree() -> Tree {
    let mut t = Tree::new();
    for d in ["", "/home", "/home/demo", "/home/demo/exports", "/tmp"] { t.insert(d.into(), None); }
    for (p, c) in [("/readme.txt", NOTES.as_bytes()), ("/home/demo/notes.txt", NOTES.as_bytes()), ("/home/demo/exports/history.log", long()), ("/home/demo/exports/stuck.log", b"This file starts again however far you read"),
        ("/home/demo/orders.csv", b"order,customer,amount\n10231,Alder & Finch,1204.50\n10232,Northway Tools,318.00\n10234,Q,1\n")] { t.insert(p.into(), Some(c.to_vec())); }
    t
}
fn above(path: &str) -> &str { path.rsplit_once('/').map_or("", |p| p.0) }
fn files(mut s: TcpStream) -> Option<()> {
    handshake(&mut s, FILE)?;
    let status = |rc: u8| Packet::new(FILE, 0x8001, &[0, 0, 0, rc]);
    let mut fs = tree();
    let mut open = String::new();
    // Like a current system: replies with the newest level it knows, but
    // speaks the one that was asked for.
    const NEWEST: u16 = 24;
    let mut level = 0u16;
    loop {
        let r = asked(&mut s)?;
        // Held until the change is kept, though the answer goes out before.
        let mut all = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        fs.retain(|k, _| !shared(k));
        fs.extend(all.clone());
        let names: Vec<String> = r.sections().iter().map(|x| from_utf16(x.1)).collect();
        let path = names.first().map(|n| n.trim_end_matches('/').to_string()).unwrap_or_default();
        // The name "locked" exercises a refusal.
        let locked = path.ends_with("/locked");
        let used = |fs: &Tree| fs.keys().any(|k| above(k) == path && !k.is_empty() && *k != path);
        match r.id() {
            0x0016 => { level = r.u16(22).ok()?.min(NEWEST); Packet::new(FILE, 0x8009, &[0, 0, 0, NEWEST as u8, 0, 0, 0, 0, 0x80, 0]).section(0x0A, &1200u16.to_be_bytes()).send(&mut s).ok()? }
            0x000A => {
                let dir = path.trim_end_matches("/*");
                // Without a * it's about one thing. Like PUB400, an empty folder gives the same code as a missing one.
                let all = path.ends_with("/*");
                let found: Vec<_> = fs.iter().filter(|(k, _)| if all { !k.is_empty() && above(k) == dir } else { **k == path }).collect();
                if found.is_empty() { status(2).send(&mut s).ok()?; continue; }
                for (name, c) in found {
                    let mut t = vec![0u8; 72];
                    t[1] = 1;
                    t[10..14].copy_from_slice(&1_798_000_000u32.to_be_bytes());
                    t[33] = if c.is_none() { 0x10 } else { 0 };
                    t[35] = if c.is_none() { 2 } else { 1 };
                    // Something made with this name is a link.
                    t[71] = name.ends_with("/shortcut") as u8;
                    t[61..69].copy_from_slice(&c.as_ref().map_or(0, |c| c.len() as u64).to_be_bytes());
                    Packet::new(FILE, 0x8005, &t).section(2, &utf16(name.rsplit('/').next().unwrap_or_default())).send(&mut s).ok()?;
                }
                status(18).send(&mut s).ok()?;
            }
            0x0002 => {
                let there = fs.get(&path).cloned();
                let rc = match (r.u16(30).ok()?, r.u16(36).ok()?) {
                    _ if locked => 5,
                    (1, 8) => if matches!(there, Some(Some(_))) { 0 } else { 2 },
                    (2, 4) if there.is_some() => 4,
                    (2, 2 | 4) if matches!(there, Some(None)) || !matches!(fs.get(above(&path)), Some(None)) => 3,
                    (2, 16) => match there { Some(Some(_)) => { fs.insert(path.clone(), Some(vec![])); 0 } _ => 2 },
                    (2, 2 | 4) => { fs.insert(path.clone(), Some(vec![])); 0 }
                    _ => 16,
                };
                if rc != 0 { status(rc).send(&mut s).ok()?; continue; }
                open = path;
                let mut t = vec![0u8; 77];
                t[5] = 1;
                Packet::new(FILE, 0x8002, &t).send(&mut s).ok()?
            }
            0x0003 => {
                let at = if open.ends_with("stuck.log") { 0 } else if level >= 16 { r.u64(50).ok()? as usize } else { r.u32(30).ok()? as usize };
                let most = r.u32(34).ok()? as usize;
                match fs.get(&open)?.as_ref()?.get(at..).filter(|d| !d.is_empty()) {
                    None => status(22).send(&mut s).ok()?,
                    Some(d) => Packet::new(FILE, 0x8003, &[0, 0, 0, 0]).section(0, &d[..d.len().min(most)]).send(&mut s).ok()?,
                }
            }
            0x0004 => {
                let at = if level >= 16 { r.u64(46).ok()? as usize } else { r.u32(30).ok()? as usize };
                let sec = r.sections();
                let &[(0x20, d)] = &sec[..] else { return None };
                let f = fs.get_mut(&open)?.as_mut()?;
                if at != f.len() || r.0.len() > 0x8000 { return None; }
                f.extend_from_slice(d);
                // Pretend to run out of space.
                let left = if open.ends_with("full.bin") { d.len() as u32 } else { 0 };
                Packet::new(FILE, 0x800B, &[&[0u8; 8][..], &left.to_be_bytes()].concat()).send(&mut s).ok()?
            }
            0x000D => { let rc = if fs.contains_key(&path) { 4 } else if !matches!(fs.get(above(&path)), Some(None)) { 3 } else { fs.insert(path, None); 0 }; status(rc).send(&mut s).ok()? }
            0x000C => { let rc = match fs.get(&path) { _ if locked => 5, Some(Some(_)) => { fs.remove(&path); 0 } _ => 2 }; status(rc).send(&mut s).ok()? }
            0x000E => { let rc = match fs.get(&path) { Some(None) if used(&fs) => 9, Some(None) => { fs.remove(&path); 0 } _ => 3 }; status(rc).send(&mut s).ok()? }
            0x000F => {
                let to = names.get(1)?.clone();
                let rc = if !fs.contains_key(&path) { 2 } else if fs.contains_key(&to) { 4 } else {
                    let moved: Vec<String> = fs.keys().filter(|k| **k == path || k.starts_with(&format!("{path}/"))).cloned().collect();
                    for k in moved { let v = fs.remove(&k)?; fs.insert(format!("{to}{}", &k[path.len()..]), v); }
                    0
                };
                status(rc).send(&mut s).ok()?
            }
            _ => status(0).send(&mut s).ok()?,
        }
        *all = fs.iter().filter(|(k, _)| shared(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
    }
}

/// Selection holds one entry: user (0x3E), null-terminated string (type 5), "*ALL".
fn wants_everyone(d: &[u8]) -> bool {
    d.get(4..8) == Some(&[0, 0x3E, 0, 5]) && d.get(16..) == Some(&[encode("*ALL"), vec![0]].concat())
}

/// Name, job, pages, status, time and user of each SPOOL file.
type Printed = (&'static str, &'static str, u32, &'static str, &'static str, &'static str);
fn printed() -> Vec<Printed> {
    let mut list = vec![("ORDERRPT", "NIGHTLY", 3u32, "*READY", "093005", "DEMO"), ("INVLIST", "STOCKJOB", 2, "*HELD", "081412", "DEMO"), ("QPJOBLOG", "QPADEV0001", 1, "*READY", "070155", "DEMO"), ("BACKUPLOG", "SAVEJOB", 1, "*READY", "020000", "OPERATOR")];
    // Enough of other people's files to watch the list arrive.
    list.extend((0..1500).map(|i| ("DAYEND", "BATCHJOB", 1 + i % 9, match i % 40 { 0 => "*MESSAGE", 1..4 => "*HELD", _ => "*READY" }, "013000", "OPERATOR")));
    list
}
fn print(mut s: TcpStream) -> Option<()> {
    handshake(&mut s, PRINT)?;
    let mut list = printed();
    let (mut open, mut sent) = (0usize, false);
    loop {
        let r = asked(&mut s)?;
        // The top flag bit means more replies follow; the request's ID is echoed.
        let reply = |rc: u8, last: bool| {
            let mut t = vec![0u8; 12];
            t[2] = if last { 0 } else { 0x80 };
            t[7] = rc;
            let mut p = Packet::new(PRINT, 0x8001, &t);
            p.0[12..16].copy_from_slice(&r.0[12..16]);
            p
        };
        let sec = r.sections();
        let pick = || sec.first().and_then(|x| x.1.try_into().ok()).map(|b| u32::from_be_bytes(b) as usize);
        match r.u16(20).ok()? {
            0x16 => {
                // Like a real server, ignore a mistyped filter and fall back to the current user.
                let everyone = sec.iter().find(|x| x.0 == 6).is_some_and(|x| wants_everyone(x.1));
                for (i, (name, job, pages, status, time, user)) in list.iter().enumerate() {
                    if !everyone && *user != "DEMO" { continue; }
                    if i % 50 == 49 { std::thread::sleep(std::time::Duration::from_millis(60)); }
                    let text = |id: u16, v: &str| (id, encode(v));
                    let vals = [text(0x68, name), (0x69, if *name == "DAYEND" { i as u32 } else { 1 }.to_be_bytes().to_vec()), text(0x3B, job), text(0x3E, user), text(0x3C, "123456"), text(0x4A, "QPRINT"),
                        text(0x49, "QGPL"), text(0x6A, status), (0x6F, pages.to_be_bytes().to_vec()), text(0x30, "*STD"), text(0x22, "1261228"), text(0x6E, time), text(0x5A, "*SCS")];
                    let mut head = vec![0, vals.len() as u8, 0, 12];
                    let mut body = vec![];
                    for (id, v) in &vals {
                        head.extend(id.to_be_bytes());
                        head.extend([0, if matches!(id, 0x69 | 0x6F) { 3 } else { 6 }]);
                        head.extend((v.len() as u32).to_be_bytes());
                        head.extend((10 + 12 * vals.len() as u32 + body.len() as u32).to_be_bytes());
                        body.extend_from_slice(v);
                    }
                    head.extend(body);
                    reply(0, false).section(1, &(i as u32).to_be_bytes()).section(8, &head).send(&mut s).ok()?;
                }
                reply(0x14, true).send(&mut s).ok()?;
            }
            // Time enough to see a search of them all, and to stop it.
            0x02 => { std::thread::sleep(std::time::Duration::from_millis(5)); open = pick()?; sent = false; reply(0, true).section(0x0C, &[0, 0, 0, 1]).send(&mut s).ok()? }
            0x03 if sent => reply(0x13, true).send(&mut s).ok()?,
            0x03 => { sent = true; let (name, job, pages, ..) = *list.get(open)?; reply(0, true).section(9, &report(name, job, pages)).send(&mut s).ok()? }
            a @ (0x06 | 0x07) => { list.get_mut(pick()?)?.3 = if a == 6 { "*HELD" } else { "*READY" }; reply(0, true).send(&mut s).ok()? }
            0x0A => { let i = pick()?; if i < list.len() { list.remove(i); } reply(0, true).send(&mut s).ok()? }
            _ => reply(0, true).send(&mut s).ok()?,
        }
    }
}
fn report(name: &str, job: &str, pages: u32) -> Vec<u8> {
    let mut d = vec![];
    for p in 1..=pages {
        let mut line = |row: u8, col: u8, s: &str| { d.extend([0x34, 0xC4, row, 0x34, 0xC0, col]); d.extend(encode(s)); };
        line(2, 2, name);
        line(2, 34, "Demo Company");
        line(2, 68, &format!("Page {p:>4}"));
        line(3, 2, &format!("Job {job}"));
        line(5, 2, "Item      Description                 On hand      Value");
        line(6, 2, "--------  ------------------------  ---------  ---------");
        for i in 0..18u32 {
            let k = p * 100 + i;
            line(7 + i as u8, 2, &format!("A-{k:05}   Sample part {k:<14}  {:>9}  {:>9}.00", k * 7 % 97, k * 13 % 890));
        }
        d.push(0x0C);
    }
    d
}

// ---- database ----------------------------------------------------------------

/// Jobs asked to stop.
static CANCELLED: std::sync::Mutex<Vec<Vec<u8>>> = std::sync::Mutex::new(vec![]);
static JOBS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
fn jobs() -> std::sync::MutexGuard<'static, Vec<Vec<u8>>> { CANCELLED.lock().unwrap_or_else(|e| e.into_inner()) }

/// LEDGER shows how transactions behave: rows everyone sees, and those one
/// connection has added but not committed. Each connection has its own thread.
static LEDGER: std::sync::Mutex<u32> = std::sync::Mutex::new(3);
thread_local! { static ADDED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) }; }
fn ledger() -> std::sync::MutexGuard<'static, u32> { LEDGER.lock().unwrap_or_else(|e| e.into_inner()) }

/// A column: name, SQL type, length, precision, scale, code page.
type Field = (&'static str, u16, u32, u16, u16, u16);
/// One encoded cell; `None` is null.
type Cell = Option<Vec<u8>>;
struct Table { fields: Vec<Field>, rows: Vec<Vec<Cell>> }

fn vary(s: &str, len: usize) -> Cell { let b = encode(s); let mut v = (b.len() as u16).to_be_bytes().to_vec(); v.extend(&b); v.resize(len, 0); Some(v) }
fn wide(s: &str, len: usize) -> Cell { let b = utf16(s); let mut v = (b.len() as u16 / 2).to_be_bytes().to_vec(); v.extend(&b); v.resize(len, 0); Some(v) }
fn packed(n: i64, len: usize) -> Cell {
    let s = format!("{:0>w$}", n.unsigned_abs(), w = len * 2 - 1);
    let mut nib: Vec<u8> = s.bytes().map(|b| b - b'0').collect();
    nib.push(if n < 0 { 0xD } else { 0xF });
    Some(nib.chunks(2).map(|c| c[0] << 4 | c[1]).collect())
}
fn int(n: i32) -> Cell { Some(n.to_be_bytes().to_vec()) }

fn table(name: &str) -> Option<Table> {
    let customers = ["Alder & Finch", "Northway Tools", "Bracken Supply", "Quill Stationers", "Harbour Lane Cafe", "Møller Optik"];
    Some(match name {
        "ORDERS" => Table {
            fields: vec![("ORDER_NO", 496, 4, 10, 0, 0), ("CUSTOMER", 449, 42, 0, 0, 37), ("STATUS", 452, 10, 0, 0, 37), ("AMOUNT", 485, 5, 9, 2, 0), ("ORDERED", 385, 10, 0, 0, 37), ("CHANGED", 393, 26, 0, 0, 37), ("NOTE", 465, 62, 0, 0, 1200)],
            rows: (0..5432).map(|i: i32| {
                let day = format!("2026-{:02}-{:02}", 1 + i % 12, 1 + i % 28);
                vec![int(10_000 + i), vary(customers[i as usize % 6], 42), Some(encode_padded(["Shipped", "Open", "On hold"][i as usize % 3], 10)),
                    if i % 11 == 5 { None } else { packed((i as i64 * 7919) % 999_999 - if i % 17 == 0 { 500_000 } else { 0 }, 5) },
                    Some(encode(&day)), Some(encode(&format!("{day}-{:02}.{:02}.05.123456", i % 24, i % 60))), if i % 4 == 0 { wide("Déjà vu, line\nsecond", 62) } else { None }]
            }).collect(),
        },
        "CUSTOMERS" => Table { fields: vec![("ID", 500, 2, 5, 0, 0), ("NAME", 448, 42, 0, 0, 37), ("NOTES", 965, 4, 0, 0, 1208)],
            rows: customers.iter().enumerate().map(|(i, c)| vec![Some((i as u16 + 1).to_be_bytes().to_vec()), vary(c, 42), int(i as i32 + 1)]).collect() },
        "EMPTY" => Table { fields: vec![("ID", 496, 4, 10, 0, 0)], rows: vec![] },
        "LEDGER" => Table { fields: vec![("ENTRY", 496, 4, 10, 0, 0)], rows: (1..=*ledger() + ADDED.get()).map(|n| vec![int(n as i32)]).collect() },
        // Stands for a file that isn't journaled.
        "OLDFILE" => Table { fields: vec![("ID", 496, 4, 10, 0, 0)], rows: vec![vec![int(1)]] },
        "SLOW" => Table { fields: vec![("ID", 496, 4, 10, 0, 0)], rows: vec![vec![int(1)]] },
        "SYSCOLUMNS" => Table { fields: vec![("TABLE_SCHEMA", 449, 130, 0, 0, 37), ("TABLE_NAME", 449, 130, 0, 0, 37), ("COLUMN_NAME", 449, 130, 0, 0, 37)],
            rows: ["ORDERS", "CUSTOMERS"].iter().flat_map(|t| table(t).unwrap().fields.into_iter().map(|f| vec![vary("DEMOLIB", 130), vary(t, 130), vary(f.0, 130)])).collect() },
        "SYSINDEXES" => Table { fields: vec![("INDEX_SCHEMA", 449, 130, 0, 0, 37), ("INDEX_NAME", 449, 130, 0, 0, 37), ("IS_UNIQUE", 452, 1, 0, 0, 37), ("COLUMN_NAME", 449, 130, 0, 0, 37), ("ORDERING", 453, 1, 0, 0, 37)],
            rows: [("ORDERS_PK", "U", "ORDER_NO"), ("ORDERS_BY_CUSTOMER", "D", "CUSTOMER"), ("ORDERS_BY_CUSTOMER", "D", "ORDERED")].iter().map(|(n, u, c)| vec![vary("DEMOLIB", 130), vary(n, 130), Some(encode(u)), vary(c, 130), Some(encode("A"))]).collect() },
        _ => return None,
    })
}
fn describe(t: &Table) -> Vec<u8> {
    let n = t.fields.len();
    let mut d = vec![0u8; 16 + n * 48];
    d[4..8].copy_from_slice(&(n as u32).to_be_bytes());
    let size: u32 = t.fields.iter().map(|f| f.2).sum();
    d[12..16].copy_from_slice(&size.to_be_bytes());
    for (i, f) in t.fields.iter().enumerate() {
        let at = 16 + i * 48;
        let name = [&37u16.to_be_bytes()[..], &encode(f.0)].concat();
        let var = [&(name.len() as u32 + 6).to_be_bytes()[..], &[0x38, 0x40], &name].concat();
        let off = (d.len() - at) as u32;
        d[at..at + 2].copy_from_slice(&[0, 48]);
        d[at + 2..at + 4].copy_from_slice(&f.1.to_be_bytes());
        d[at + 4..at + 8].copy_from_slice(&f.2.to_be_bytes());
        d[at + 8..at + 10].copy_from_slice(&f.4.to_be_bytes());
        d[at + 10..at + 12].copy_from_slice(&f.3.to_be_bytes());
        d[at + 12..at + 14].copy_from_slice(&f.5.to_be_bytes());
        d[at + 32..at + 36].copy_from_slice(&off.to_be_bytes());
        d[at + 36..at + 40].copy_from_slice(&(var.len() as u32).to_be_bytes());
        d.extend(var);
    }
    d
}
fn encode_rows(t: &Table, rows: &[Vec<Cell>]) -> Vec<u8> {
    let size: usize = t.fields.iter().map(|f| f.2 as usize).sum();
    let mut d = vec![0u8; 4];
    d.extend((rows.len() as u32).to_be_bytes());
    d.extend((t.fields.len() as u16).to_be_bytes());
    d.extend([0, 2, 0, 0, 0, 0]);
    d.extend((size as u32).to_be_bytes());
    for c in rows.iter().flatten() { d.extend(if c.is_some() { [0, 0] } else { [0xFF, 0xFF] }); }
    for r in rows { for (c, f) in r.iter().zip(&t.fields) { match c { Some(b) => d.extend(b), None => d.resize(d.len() + f.2 as usize, 0) } } }
    d
}

fn catalog(sql: &str) -> Table {
    let text = |n: &[&'static str]| n.iter().map(|n| (*n, 449, 130, 0, 0, 37)).collect::<Vec<Field>>();
    let rows = |v: &[&[&str]]| v.iter().map(|r| r.iter().map(|s| vary(s, 130)).collect()).collect::<Vec<Vec<Cell>>>();
    if sql.contains("SYSSCHEMAS") { return Table { fields: text(&["SCHEMA_NAME", "SCHEMA_TEXT"]), rows: rows(&[&["DEMOLIB", "Demo data"], &["QSYS2", "System catalog"]]) }; }
    if sql.contains("SYSTABLES") {
        return Table { fields: text(&["TABLE_NAME", "TABLE_TYPE", "TABLE_TEXT"]), rows: if sql.contains("'DEMOLIB'") { rows(&[&["CUSTOMERS", "T", "Customers"], &["EMPTY", "T", "A table with no rows"], &["LEDGER", "T", "Try INSERT with Auto-commit off"], &["OLDFILE", "P", "A file that isn't journaled"], &["ORDERS", "P", "Customer orders"], &["SLOW", "V", "Takes ten seconds"]]) } else { vec![] } };
    }
    let name = ["CUSTOMERS", "ORDERS", "EMPTY", "LEDGER", "OLDFILE", "SLOW"].into_iter().find(|n| sql.contains(&format!("'{n}'"))).unwrap_or("EMPTY");
    let kind = |f: &Field| match f.1 & !1 { 496 => "INTEGER", 500 => "SMALLINT", 448 => "VARCHAR", 452 => "CHAR", 484 => "DECIMAL", 384 => "DATE", 392 => "TIMESTMP", 464 => "VARG", _ => "CLOB" };
    let list = table(name).map(|t| t.fields).unwrap_or_default();
    Table { fields: text(&["COLUMN_NAME", "DATA_TYPE", "LENGTH", "NUMERIC_SCALE", "IS_NULLABLE", "COLUMN_TEXT"]),
        rows: list.iter().map(|f| [f.0, kind(f), &if f.3 > 0 { f.3 as u32 } else { f.2 }.to_string(), &f.4.to_string(), if f.1 & 1 == 1 { "Y" } else { "N" }, ""].iter().map(|s| vary(s, 130)).collect()).collect() }
}
/// How many rows a cell-edit condition finds, by the tables' first column.
fn keyed(sql: &str) -> Option<u32> {
    let (_, w) = sql.split_once("\nWHERE ")?;
    let n: i64 = w.strip_prefix("ORDER_NO = ").or_else(|| w.strip_prefix("ID = "))?.split_whitespace().next()?.parse().ok()?;
    Some(((1..=6).contains(&n) || (10_000..15_432).contains(&n)) as u32)
}

/// What the demo makes of a statement: an error, rows to return, or a count.
enum Plan { Refuse(i32, &'static str, String), Rows(Table), Change(u32), Results(Vec<Table>) }
fn plan(sql: &str, answered: &mut Vec<String>) -> Plan {
    use crate::sql;
    if let Some(p) = console(sql) { return p; }
    if let Some(c) = sql.strip_prefix("CALL QSYS2.QCMDEXC('").and_then(|c| c.strip_suffix("')")) { return command(&c.replace("''", "'"), answered); }
    if let Some(p) = compiling(sql).or_else(|| source(sql)) { return p; }
    if sql.contains("QSYS2.MESSAGE_QUEUE_INFO") { return Plan::Rows(inquiries(answered)); }
    let words: Vec<String> = sql.split(|c: char| c.is_whitespace() || c == '(' || c == ')').filter(|w| !w.is_empty()).map(str::to_uppercase).collect();
    let after = |w: &str| words.iter().rposition(|x| x == w).and_then(|i| words.get(i + 1)).and_then(|n| n.parse::<usize>().ok());
    match sql::verb(sql).as_str() {
        "SELECT" | "WITH" => {
            // The schema browser's lookups, then the check before a cell is changed.
            if sql.contains("QSYS2.SYSSCHEMAS") || sql.contains("QSYS2.SYSTABLES") || sql.contains("ORDINAL_POSITION") && sql.contains("DATA_TYPE") { return Plan::Rows(catalog(sql)); }
            if let Some(n) = keyed(sql) { return Plan::Rows(Table { fields: vec![("00001", 496, 4, 10, 0, 0)], rows: vec![vec![int(n as i32)]] }); }
            let Some((schema, name)) = sql::tables(sql).into_iter().next() else { return Plan::Refuse(-104, "42601", "Token <END-OF-STATEMENT> was not valid.".into()) };
            let Some(mut t) = table(&name) else { return Plan::Refuse(-204, "42704", format!("{name} in {} type *FILE not found.", schema.unwrap_or("DEMO".into()))) };
            if sql.contains("nosuch") { return Plan::Refuse(-206, "42703", "Column NOSUCH not in specified tables.".into()); }
            let counting = words.iter().take(3).map(String::as_str).eq(["SELECT", "COUNT", "*"]) || words.iter().take(2).map(String::as_str).eq(["SELECT", "COUNT*"]);
            if let Some(n) = after("OFFSET") { t.rows.drain(..n.min(t.rows.len())); }
            if let Some(n) = after("FIRST").or(after("LIMIT")) { t.rows.truncate(n); }
            if counting { t = Table { fields: vec![("00001", 496, 4, 10, 0, 0)], rows: vec![vec![int(t.rows.len() as i32)]] }; }
            Plan::Rows(t)
        }
        "VALUES" => Plan::Rows(Table { fields: vec![("00001", 481, 8, 53, 0, 0), ("00002", 997, 16, 34, 0, 0), ("00003", 453, 4, 0, 0, 65535)], rows: vec![vec![Some(2.5f64.to_be_bytes().to_vec()), Some(vec![0xA2, 7, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0xD0]), Some(vec![0, 1, 0xFE, 0xFF])]] }),
        "INSERT" => Plan::Change(1),
        "UPDATE" if keyed(sql).is_some() => Plan::Change(keyed(sql).unwrap_or(0)),
        "UPDATE" | "DELETE" => match sql::tables(sql).first().and_then(|t| table(&t.1)) { Some(t) => Plan::Change(if words.contains(&"WHERE".into()) { 3 } else { t.rows.len() as u32 }), None => Plan::Refuse(-204, "42704", "That table was not found.".into()) },
        "CALL" => Plan::Results(["CUSTOMERS", "EMPTY"].iter().filter_map(|n| table(n)).collect()),
        "CREATE" | "DROP" | "SET" | "ALTER" | "DECLARE" | "COMMENT" | "LABEL" => Plan::Change(0),
        _ => Plan::Refuse(-104, "42601", format!("Token {} was not valid.", words.first().cloned().unwrap_or_default())),
    }
}

/// A macro to try, which signs on and shows the orders.
pub fn example() -> crate::ui::macros::Macro {
    use crate::ui::macros::{Macro, Step::*};
    let key = |k: &str| Key(k.into());
    Macro { name: "Show orders".into(), steps: vec![Screen("Sign On".into()), Type("DEMO".into()), key("tab"), Hidden, key("enter"), Screen("DEMOMENU Demo Main Menu".into()), Type("1".into()), key("enter"), Screen("Work with Orders".into())] }
}

thread_local! {
    /// What this connection's commands left: lines printed, and messages.
    static PRINTED: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(vec![]) };
    static LOG: std::cell::RefCell<Vec<[String; 5]>> = const { std::cell::RefCell::new(vec![]) };
    /// Whether it isn't IBM i.
    static OTHER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Whether its user has limited capability.
    static LIMITED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
/// The web console's questions.
fn console(sql: &str) -> Option<Plan> {
    let table = |rows: Vec<Vec<String>>, n: usize| Plan::Rows(Table { fields: (0..n).map(|_| ("X", 449, 502, 0, 0, 37)).collect(), rows: rows.iter().map(|r| r.iter().map(|s| vary(s, 502)).collect()).collect() });
    if sql.contains("SYSIBMADM.ENV_SYS_INFO") { return Some(if OTHER.get() { Plan::Refuse(-204, "42704", "ENV_SYS_INFO in SYSIBMADM type *FILE not found.".into()) } else { table(vec![vec!["IBM i".into()]], 1) }); }
    if sql.contains("MAX(ORDINAL_POSITION), 0) FROM") { return Some(table(vec![vec![LOG.with_borrow(Vec::len).to_string()]], 1)); }
    if sql.contains("MAX(ORDINAL_POSITION)") { return Some(table(vec![vec![LOG.with_borrow(Vec::len).to_string(), "2026-12-28-09.30.00.000000".into()]], 2)); }
    if let Some((_, from)) = sql.split_once("WHERE ORDINAL_POSITION > ").filter(|_| sql.starts_with("SELECT ORDINAL_POSITION,")) { let n: usize = from.split(' ').next()?.parse().ok()?; return Some(table(LOG.with_borrow(|l| l.iter().enumerate().skip(n).map(|(i, m)| vec![(i + 1).to_string(), m[0].clone()]).collect()), 2)); }
    if sql.starts_with("SELECT LIMIT_CAPABILITIES") { return Some(table(vec![vec![if LIMITED.get() { "*YES" } else { "*NO" }.into()]], 1)); }
    if sql.starts_with("SELECT ALLOW_LIMITED_USER") { return Some(table(vec![vec![if sql.contains("'DSPLIBL'") { "YES" } else { "NO" }.into()]], 1)); }
    // Names for a prompt: what's asked for, and how each starts.
    let named = [("'*ALL', '*LIB')", "DEMOLIB||Things to try;QGPL||General purpose library;APPLIB||Orders and invoices;SHARED||Used by everyone"), (", '*PGM'", "CUS001|DEMOLIB|Customers;ORD100|DEMOLIB|Orders;QCMD|QSYS|Command entry;QCMDEXC|QSYS|Run a command"), (", '*SBSD'", "QBATCH|QSYS|Batch subsystem;QINTER|QSYS|Interactive subsystem"),
        (", '*FILE'", "CUSTOMER|DEMOLIB|Customers;ORDERS|DEMOLIB|Orders"), (", '*JOBD'", "QBATCH|QGPL|Batch jobs;QDFTJOBD|QGPL|Default job description"), (", '*USRPRF'", "DEMO||Demo user;MGARCIA||;RPATEL||Rina's orders desk"), ("ACTIVE_JOB_INFO()", "418230/WEBSHOP/ORDENTRY||RUN in QBATCH;418295/MGARCIA/QPADEV0004||DSPW in QINTER"), ("COALESCE(PARTITION_TEXT", "ORDERS||Orders")];
    if let Some((_, l)) = named.iter().find(|n| sql.contains(n.0) && sql.contains(", COALESCE(") | sql.contains(", TRIM(JOB_STATUS)")) {
        let start = sql.split_once("UPPER(LEFT(").and_then(|s| s.1.split('\'').nth(1)).unwrap_or_default();
        let own = sql.contains("'*USRLIBL'") || sql.contains("'DEMOLIB'");
        return Some(table(l.split(';').map(|r| r.split('|').map(String::from).collect::<Vec<_>>()).filter(|r| r[0].contains(start) && !(own && r[1] == "QSYS")).collect(), 3));
    }
    if let Some(of) = sql.strip_prefix("SELECT * FROM QSYS2.USER_INFO WHERE AUTHORIZATION_NAME = ") {
        let fields = ["STATUS", "INITIAL_PROGRAM_LIBRARY_NAME", "INITIAL_PROGRAM_NAME", "TEXT_DESCRIPTION", "PASSWORD_EXPIRATION_INTERVAL", "SPECIAL_AUTHORITIES"];
        let of = of.trim_matches('\'');
        let row = (|t: &String| match of { "NOBODY" => None, "RPATEL" => Some(["*ENABLED", "APPLIB", "CUS001", "Rina's orders desk", "0", "*JOBCTL   *SPLCTL"].map(String::from)), _ => Some(["*DISABLED".into(), String::new(), "*NONE".into(), t.clone(), "90".into(), String::new()]) })(&TEXTS.lock().unwrap_or_else(|e| e.into_inner()));
        return Some(Plan::Rows(Table { fields: fields.iter().map(|n| (*n, 449, 502, 0, 0, 37)).collect(), rows: row.iter().map(|r| r.iter().map(|s| vary(s, 502)).collect()).collect() }));
    }
    if sql.starts_with("SELECT OBJOWNER FROM") { return Some(table(vec![vec![if sql.contains("'APPLIB'") { "OPERATOR" } else if sql.contains("'SHARED'") { "MGARCIA" } else { "DEMO" }.into()]], 1)); }
    if sql.starts_with("SELECT COALESCE(SPECIAL_AUTHORITIES") { return Some(table(vec![vec!["*SPLCTL".into(), "*NONE".into()]], 2)); }
    if let Some((_, from)) = sql.split_once("WHERE ORDINAL_POSITION > ") { let n = from.split(' ').next()?.parse().ok()?; return Some(table(LOG.with_borrow(|l| l.iter().skip(n).map(|m| m.to_vec()).collect()), 5)); }
    if sql.starts_with("SELECT SPOOLED_DATA FROM") { return Some(table(PRINTED.with_borrow(|p| p.iter().map(|l| vec![l.to_string()]).collect()), 1)); }
    if sql.contains("STARTING_TIMESTAMP => TIMESTAMP(") { return Some(table(if PRINTED.with_borrow(Vec::is_empty) { vec![] } else { vec![["QPRTLIBL", "123456/DEMO/QPRTJOB", "12", "1"].map(String::from).to_vec()] }, 4)); }
    let (name, columns) = crate::live::which(sql)?;
    let part = include_str!("demo-lists.txt").split("@ ").find(|p| p.lines().next() == Some(name));
    Some(table(part.map(|p| p.lines().skip(1).map(|l| l.split('|').map(String::from).collect()).collect()).unwrap_or_default(), columns))
}
/// The text of everyone's profile but one, for every connection.
static TEXTS: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
/// The commands that only the web console runs.
fn by_hand(cl: &str) -> Option<Plan> {
    let say = |id: &str, text: String| { LOG.with_borrow_mut(|l| l.push([id.into(), "COMPLETION".into(), "0".into(), text, String::new()])); Some(Plan::Change(0)) };
    if let Some(p) = cl.strip_prefix("CALL PGM(QSYS/QCDRCMDD) PARM('") {
        let name = p.get(..10)?.trim();
        let Some(xml) = include_str!("demo-commands.txt").lines().find(|l| l.contains(&format!("CmdName=\"{name}\""))) else { return Some(Plan::Refuse(-443, "38501", format!("Command {name} in library *LIBL not found."))) };
        let hex = p.split_once("6140")?.1.get(20..)?.split('\'').next()?;
        let path: Vec<u8> = (0..hex.len() / 2).filter_map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()).collect();
        SHARED.lock().unwrap_or_else(|e| e.into_inner()).insert(crate::host::database::decode(&path, 37), Some(xml.as_bytes().to_vec()));
        return Some(Plan::Change(0));
    }
    if cl.starts_with("CHKOBJ OBJ(") {
        // Only its owner may delete this one.
        if !cl.contains("/APPLIB)") || !cl.contains("*OBJEXIST") { return Some(Plan::Change(0)); }
        LOG.with_borrow_mut(|l| l.push(["CPF9802".into(), "ESCAPE".into(), "40".into(), "Not authorized to object APPLIB in QSYS.".into(), String::new()]));
        return Some(Plan::Refuse(-443, "38501", "Not authorized to object APPLIB in QSYS.".into()));
    }
    if cl == "DSPLIBL" { PRINTED.set(vec![" 5770SS1 V7R5M0  220415                    Library List                    12/28/26  09:30:00        Page    1", "   Library     Type       Device      Text Description", "   QSYS        SYS                    System Library", "   DEMOLIB     USR                    Things to try", "   QGPL        USR                    General Purpose Library"]); return Some(Plan::Change(0)); }
    if cl.starts_with("DLTSPLF FILE(QPRTLIBL) ") { PRINTED.take(); return Some(Plan::Change(0)); }
    let lib = |c: &str| cl.strip_prefix(c)?.strip_prefix(" LIB(")?.split(')').next().map(String::from);
    if cl.starts_with("CHGUSRPRF USRPRF(") { if let Some(t) = cl.split_once(" TEXT(").and_then(|t| t.1.split(')').next()) { *TEXTS.lock().unwrap_or_else(|e| e.into_inner()) = t.trim_matches('\'').replace("''", "'"); } return say("CPC2205", "User profile changed.".into()); }
    if let Some(l) = lib("CRTLIB") { return say("CPC2102", format!("Library {l} created.")); }
    if let Some(l) = lib("DLTLIB") { return say("CPC2110", format!("Library {l} deleted.")); }
    None
}
/// The commands Halyard sends. A queue named NOWHERE exercises a refusal.
fn command(cl: &str, answered: &mut Vec<String>) -> Plan {
    let part = |k: &str| cl.split_once(&format!(" {k}(")).and_then(|c| c.1.split_once(')')).map(|c| c.0.to_string());
    let refuse = |t: &str| Plan::Refuse(-443, "38501", t.into());
    if let Some(p) = by_hand(cl) { return p; }
    if cl.starts_with("CHGSPLFA FILE(") && part("JOB").is_some_and(|j| j.split('/').count() == 3) && part("SPLNBR").is_some() {
        return if part("OUTQ").is_some_and(|q| q.ends_with("/NOWHERE")) { refuse("Output queue NOWHERE in library *LIBL not found.") } else { Plan::Change(0) };
    }
    if cl.starts_with("SNDRPY MSGKEY(X'") && part("MSGQ").is_some() {
        let key = cl[16..24].to_string();
        if !cl.contains(" RPY('G')") && !cl.contains(" RPY('C')") { return refuse("Reply not valid."); }
        answered.push(key);
        return Plan::Change(0);
    }
    if cl.starts_with("CRTSRCPF FILE(QTEMP/HALYARDNEW)") { NEW.set(vec![]); return Plan::Change(0); }
    if cl.starts_with("CPYF FROMFILE(QTEMP/HALYARDNEW)") {
        let name = format!("{}/{}", part("TOFILE").unwrap_or_default().trim_start_matches("DEMOLIB/"), part("TOMBR").unwrap_or_default());
        if name.ends_with("/LOCKED") { return refuse("Member LOCKED file QRPGLESRC in library DEMOLIB in use."); }
        sources().insert(name, NEW.take());
        return Plan::Change(0);
    }
    if let Some(p) = cl.strip_prefix("MKDIR DIR('").and_then(|c| c.strip_suffix("') DTAAUT(*EXCLUDE) OBJAUT(*NONE)")) { SHARED.lock().unwrap_or_else(|e| e.into_inner()).insert(p.into(), None); return Plan::Change(0); }
    if cl.starts_with("ADDENVVAR ENVVAR(") || cl.starts_with("RMVENVVAR ENVVAR(") { return Plan::Change(0); }
    if let Some(p) = cl.strip_prefix("QSH CMD('exec /QOpenSys/usr/bin/sh ").and_then(|c| c.strip_suffix("/run')")) {
        // Nothing is really run: it says what it was asked, and "exit 3" ends with 3.
        let mut all = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        let text = |n: &str| all.get(&format!("{p}/{n}")).cloned().flatten().map(|b| String::from_utf8_lossy(&b).into_owned());
        let (Some(c), Some(_)) = (text("command"), text("run")) else { return refuse("The script was not found.") };
        let code = c.lines().rev().find_map(|l| l.strip_prefix("exit ")).unwrap_or("0").to_string();
        all.insert(format!("{p}/output"), Some(format!("The demo was asked to run:\n{c}").into_bytes()));
        all.insert(format!("{p}/status"), Some(code.into_bytes()));
        return Plan::Change(0);
    }
    if cl.starts_with("RMVLIBLE LIB(") { return Plan::Change(0); }
    if let Some(l) = cl.strip_prefix("ADDLIBLE LIB(") { return if l.starts_with("GONE)") { refuse("Library GONE not found.") } else { Plan::Change(0) }; }
    if let Some(made) = compile(cl) { return if made { Plan::Change(0) } else { refuse("Compilation stopped. Severity 30 errors found in program.") }; }
    // Renaming and deleting members and source files in DEMOLIB.
    let gone = |yes: bool| if yes { Plan::Change(0) } else { refuse("It isn't there, or the new name is taken.") };
    if let Some(f) = part("FILE").and_then(|f| f.strip_prefix("DEMOLIB/").map(String::from)) {
        let mut all = sources();
        let from = format!("{f}/{}", part("MBR").unwrap_or_default());
        if cl.starts_with("RMVM ") { return gone(all.remove(&from).is_some()); }
        if cl.starts_with("DLTF ") { let n = all.len(); all.retain(|k, _| !k.starts_with(&from)); return gone(all.len() < n); }
        if cl.starts_with("RNMM ") { let to = format!("{f}/{}", part("NEWMBR").unwrap_or_default()); if all.contains_key(&to) { return gone(false); } let old = all.remove(&from); return gone(old.map(|m| all.insert(to, m)).is_some()); }
    }
    if let (true, Some(a), Some(b)) = (cl.starts_with("RNMOBJ "), part("OBJ").and_then(|f| f.strip_prefix("DEMOLIB/").map(|f| format!("{f}/"))), part("NEWOBJ")) {
        let mut all = sources();
        let old: Vec<_> = all.keys().filter(|k| k.starts_with(&a)).cloned().collect();
        if old.is_empty() || all.contains_key(&format!("{b}/")) { return gone(false); }
        for k in old { if let Some(m) = all.remove(&k) { all.insert(format!("{b}/{}", &k[a.len()..]), m); } }
        return gone(true);
    }
    // What's said about each, for the lists.
    let about = || (part("SRCTYPE").map(|k| if k == "*NONE" { String::new() } else { k }), cl.split_once(" TEXT('").and_then(|t| t.1.replace("''", "\0").split_once('\'').map(|t| t.0.replace('\0', "'"))).unwrap_or_default());
    if let (true, Some(f)) = (cl.starts_with("CHGSRCPF ") || cl.starts_with("CHGPFM "), part("FILE").and_then(|f| f.strip_prefix("DEMOLIB/").map(String::from))) {
        let n = format!("{f}/{}", part("MBR").unwrap_or_default());
        if !sources().contains_key(&n) { return gone(false); }
        let (kind, text) = about();
        let kind = kind.unwrap_or_else(|| said(&n).0);
        ABOUT.lock().unwrap_or_else(|e| e.into_inner()).insert(n, (kind, text));
        return gone(true);
    }
    let new = part("FILE").and_then(|f| Some(f.strip_prefix("DEMOLIB/")?.to_string()));
    let made = match new { Some(f) if cl.starts_with("CRTSRCPF ") => Some((format!("{f}/"), true)), Some(f) if cl.starts_with("ADDPFM ") => { let there = sources().contains_key(&format!("{f}/")); part("MBR").map(|m| (format!("{f}/{m}"), there)) } _ => None };
    match made {
        Some((n, true)) if !sources().contains_key(&n) => { sources().insert(n, vec![]); Plan::Change(0) }
        Some(_) => refuse("It wasn't created: the name is taken, or its file isn't there."),
        None => refuse("Command not found in library *LIBL."),
    }
}

/// What was compiled, and what was last said about each, as the compilers' events files have it.
static MADE: std::sync::Mutex<std::collections::BTreeSet<String>> = std::sync::Mutex::new(std::collections::BTreeSet::new());
static EVENTS: std::sync::Mutex<std::collections::BTreeMap<String, Vec<String>>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
fn now() -> String { let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_secs()); format!("{t:014}") }
/// Pretend to compile: free-form statements must end with a semicolon. `None` if the command isn't a compile.
fn compile(cl: &str) -> Option<bool> {
    let made = crate::host::compile::makes(cl).ok()?;
    let part = |k: &str| cl.split_once(&format!(" {k}(")).and_then(|c| c.1.split_once(')')).map(|c| c.0.to_string()).unwrap_or_default();
    let (file, member) = (part("SRCFILE"), part("SRCMBR"));
    let mut v = vec![format!("TIMESTAMP  0 {}", now()), "PROCESSOR  0 000 1".into(), format!("FILEID     0 001 000000 026 {file}({member}) 20260115093000 0")];
    let lines = sources().get(&format!("{}/{member}", file.trim_start_matches("DEMOLIB/"))).cloned();
    let mut good = lines.is_some();
    let lines = lines.unwrap_or_default();
    for (i, l) in lines.iter().enumerate().map(|(i, l)| (i + 1, l.2.trim_end())) {
        let mut say = |id: &str, sev: &str, at: usize, text: &str| v.push(format!("ERROR      0 001 1 {i:06} {i:06} {at:03} {i:06} {at:03} {id} {sev} {:03} {text}", text.len()));
        if !l.is_empty() && !l.starts_with("**") && !l.trim_start().starts_with("//") && !l.ends_with(';') { good = false; say("DEM0001", "S 30", l.chars().count(), "The statement doesn't end with a semicolon."); }
        if l.starts_with("dcl-f") { say("DEM0002", "I 00", 1, "The file is described by the system."); }
    }
    v.push(format!("FILEEND    0 001 {:06}", lines.len()));
    if good { MADE.lock().unwrap_or_else(|e| e.into_inner()).insert(made.to_string()); }
    EVENTS.lock().unwrap_or_else(|e| e.into_inner()).insert(made.to_string(), v);
    Some(good)
}
/// Statements used around a compile.
fn compiling(sql: &str) -> Option<Plan> {
    let list = |v: Vec<String>| Plan::Rows(Table { fields: vec![("EVFEVENT", 449, 400, 0, 0, 37)], rows: v.iter().map(|s| vec![vary(s, 400)]).collect() });
    if sql.starts_with("VALUES VARCHAR_FORMAT(CURRENT TIMESTAMP, 'YYYYMMDDHH24MISS')") { return Some(list(vec![now()])); }
    if sql.starts_with("SELECT SYSTEM_SCHEMA_NAME FROM QSYS2.LIBRARY_LIST_INFO WHERE") { return Some(list(vec![])); }
    if let Some(q) = sql.strip_prefix("SELECT OBJNAME FROM TABLE(QSYS2.OBJECT_STATISTICS('") {
        let p: Vec<&str> = q.split('\'').collect();
        return Some(list(p.get(4).filter(|n| MADE.lock().unwrap_or_else(|e| e.into_inner()).contains(&format!("{}/{n}", p[0]))).map(|n| n.to_string()).into_iter().collect()));
    }
    if let Some(a) = sql.strip_prefix("CREATE OR REPLACE ALIAS QTEMP.HALYARDEVF FOR ") {
        let name = a.replace("\".\"EVFEVENT\"(\"", "/").replace(['"', ')'], "");
        return Some(if EVENTS.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&name) { ALIAS.set(name); Plan::Change(0) } else { Plan::Refuse(-204, "42704", "EVFEVENT was not found.".into()) });
    }
    sql.starts_with("SELECT EVFEVENT FROM QTEMP.HALYARDEVF").then(|| list(EVENTS.lock().unwrap_or_else(|e| e.into_inner()).get(&ALIAS.with_borrow(String::clone)).cloned().unwrap_or_default()))
}

/// A source line: sequence number in hundredths, date and text.
type SourceLine = (i64, i64, String);
type Members = std::collections::BTreeMap<String, Vec<SourceLine>>;
/// Everyone sees the same members in DEMOLIB, by `FILE/MEMBER`. `FILE/` is the file itself.
static SOURCES: std::sync::Mutex<Option<Members>> = std::sync::Mutex::new(None);
/// The type and text of those that have been changed.
static ABOUT: std::sync::Mutex<std::collections::BTreeMap<String, (String, String)>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
fn said(n: &str) -> (String, String) { ABOUT.lock().unwrap_or_else(|e| e.into_inner()).get(n).cloned().unwrap_or_else(|| if n.ends_with('/') { (String::new(), "Source".into()) } else { ("RPGLE".into(), "Totals the orders".into()) }) }
/// Hands over the members; they're made the first time.
struct Sources(std::sync::MutexGuard<'static, Option<Members>>);
impl std::ops::Deref for Sources { type Target = Members; fn deref(&self) -> &Members { self.0.as_ref().expect("made") } }
impl std::ops::DerefMut for Sources { fn deref_mut(&mut self) -> &mut Members { self.0.as_mut().expect("made") } }
fn sources() -> Sources {
    let mut g = SOURCES.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(|| {
        let text = |s: &str| s.lines().enumerate().map(|(i, l)| ((i as i64 + 1) * 100, 240_115, l.to_string())).collect::<Vec<SourceLine>>();
        let orders = "**free\nctl-opt dftactgrp(*no) actgrp(*caller);\n\ndcl-f orders usage(*input) keyed;\ndcl-s total packed(11:2);\n\nsetll *start orders;\nread orders;\ndow not %eof(orders);\n  total += amount;\n  read orders;\nenddo;\n\ndsply ('Total: ' + %char(total));\n*inlr = *on;";
        ["", "ORDERS", "INVOICE", "LOCKED", "TEAMWORK"].iter().map(|n| (format!("QRPGLESRC/{n}"), text(orders))).collect()
    });
    Sources(g)
}
thread_local! {
    /// The member this connection's alias stands for, and the version it is building.
    static ALIAS: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    static NEW: std::cell::RefCell<Vec<SourceLine>> = const { std::cell::RefCell::new(vec![]) };
}
/// Statements used for source members.
fn source(sql: &str) -> Option<Plan> {
    let text = |n: &[&'static str], rows: Vec<Vec<String>>| Plan::Rows(Table { fields: n.iter().map(|n| (*n, 449, 130, 0, 0, 37)).collect(), rows: rows.iter().map(|r| r.iter().map(|s| vary(s, 130)).collect()).collect() });
    let list = |v: &[[&str; 5]]| text(&["NAME", "KIND", "TEXT", "LINES", "CHANGED"], v.iter().map(|r| r.map(String::from).to_vec()).collect());
    if sql.contains("QSYS2.JOBLOG_INFO('*')") { return Some(text(&["ID", "TEXT"], [["CPF0006", "Errors occurred in command."], ["CPD0043", "Keyword NOSUCH not valid for this command."], ["CPF2104", "Library not removed from the library list."]].map(|l| l.map(String::from).to_vec()).to_vec())); }
    if sql.contains("QSYS2.LIBRARY_LIST_INFO") { return Some(list(&[["DEMOLIB", "", "Demo data", "0", ""], ["QGPL", "", "General purpose library", "0", ""]])); }
    if sql.starts_with("SELECT SYSTEM_SCHEMA_NAME, SCHEMA_TEXT") { return Some(text(&["NAME", "TEXT"], [["DEMOLIB", "Demo data"], ["DEMOTEST", "Demo programs being tested"], ["QGPL", "General purpose library"]].iter().filter(|l| sql.contains(&format!("'{}'", l[0]))).map(|l| l.map(String::from).to_vec()).collect())); }
    if sql.starts_with("SELECT SYSTEM_SCHEMA_NAME FROM QSYS2.SYSSCHEMAS") { return Some(text(&["NAME"], ["DEMOLIB", "DEMOTEST", "QGPL"].iter().filter(|l| sql.contains(&format!("'{l}'"))).map(|l| vec![l.to_string()]).collect())); }
    if sql.contains("SYSTEM_COLUMN_NAME = 'SRCDTA'") { return Some(text(&["NAME", "LENGTH"], if sql.contains("'DEMOLIB'") { sources().keys().filter_map(|k| k.strip_suffix('/')).filter(|f| !sql.contains(" SYSTEM_TABLE_NAME = ") || sql.ends_with(&format!("'{f}'"))).map(|f| vec![f.to_string(), "80".into()]).collect() } else { vec![] })); }
    if sql.contains("FILE_TYPE = 'S'") { return Some(text(&["NAME", "KIND", "TEXT", "LINES", "CHANGED"], if sql.contains("'DEMOLIB'") { sources().keys().filter_map(|k| k.strip_suffix('/')).map(|f| vec![f.to_string(), String::new(), said(&format!("{f}/")).1, "0".into(), String::new()]).collect() } else { vec![] })); }
    if sql.contains("QSYS2.SYSPARTITIONSTAT") {
        return Some(text(&["NAME", "KIND", "TEXT", "LINES", "CHANGED"], if let Some(f) = sql.split_once("SYSTEM_TABLE_NAME = '").and_then(|a| a.1.split_once('\'')).map(|f| format!("{}/", f.0)) { sources().iter().filter_map(|(n, l)| Some((n.strip_prefix(&f)?, l))).filter(|m| !m.0.is_empty()).map(|(n, l)| { let (kind, about) = said(&format!("{f}{n}")); vec![n.to_string(), kind, about, l.len().to_string(), "2026-01-15 09:30:00.000000".into()] }).collect() } else { vec![] }));
    }
    if let Some(a) = sql.strip_prefix("CREATE OR REPLACE ALIAS QTEMP.HALYARDSRC FOR ") {
        let name = a.strip_prefix("\"DEMOLIB\".\"").and_then(|a| a.strip_suffix("\")")).map(|a| a.replace("\"(\"", "/")).filter(|n| sources().contains_key(n));
        return Some(match name { Some(n) => { ALIAS.set(n); Plan::Change(0) } None => Plan::Refuse(-204, "42704", "That member was not found.".into()) });
    }
    let now = || sources().get(&ALIAS.with_borrow(String::clone)).cloned().unwrap_or_default();
    if sql.starts_with("SELECT S.*, RRN(S) FROM QTEMP.HALYARDSRC S") {
        let zoned = |n: i64| Some(encode(&format!("{n:06}")));
        return Some(Plan::Rows(Table { fields: vec![("SRCSEQ", 488, 6, 6, 2, 0), ("SRCDAT", 488, 6, 6, 0, 0), ("SRCDTA", 452, 80, 0, 0, 37), ("00004", 492, 8, 19, 0, 0)],
            rows: now().iter().enumerate().map(|(i, l)| vec![zoned(l.0), zoned(l.1), Some(encode_padded(&l.2, 80)), Some((i as i64 + 1).to_be_bytes().to_vec())]).collect() }));
    }
    let add = sql.strip_prefix("INSERT INTO QTEMP.HALYARDNEW (SRCSEQ, SRCDAT, SRCDTA) ")?;
    let mut lines: Vec<SourceLine> = vec![];
    if let Some(mut v) = add.strip_prefix("VALUES ") {
        while let Some((seq, rest)) = v.strip_prefix('(').and_then(|r| r.split_once(", CAST(VARCHAR_FORMAT(CURRENT TIMESTAMP, 'YYMMDD') AS NUMERIC(6, 0)), '")) {
            let (mut s, mut it, mut end) = (String::new(), rest.char_indices().peekable(), 0);
            while let Some((i, c)) = it.next() { if c != '\'' { s.push(c); } else if it.next_if(|n| n.1 == '\'').is_some() { s.push(c); } else { end = i + 1; break; } }
            lines.push((seq.replace('.', "").parse().ok()?, 261_229, s));
            v = rest[end..].strip_prefix(')')?.trim_start_matches(", ");
        }
    } else {
        let (from, to) = add.split_once(" BETWEEN ")?.1.split_once(" ORDER BY")?.0.split_once(" AND ")?;
        lines = now().get(from.parse::<usize>().ok()? - 1..to.parse().ok()?)?.to_vec();
        // Numbering everything again.
        if let Some((start, step)) = add.strip_prefix("SELECT CAST((").and_then(|a| Some((a.split_once(' ')?.0.parse::<i64>().ok()?, a.split_once(" * ")?.1.split_once(' ')?.0.replace('.', "").parse::<i64>().ok()?))) { for (i, l) in lines.iter_mut().enumerate() { l.0 = (start + i as i64 + 1) * step; } }
    }
    let n = lines.len() as u32;
    NEW.with_borrow_mut(|v| v.extend(lines));
    Some(Plan::Change(n))
}
fn inquiries(answered: &[String]) -> Table {
    let names = ["MESSAGE_QUEUE_LIBRARY", "MESSAGE_QUEUE_NAME", "00003", "00004", "MESSAGE_TYPE", "MESSAGE_ID", "MESSAGE_TEXT", "MESSAGE_SECOND_LEVEL_TEXT", "MESSAGE_TIMESTAMP", "FROM_USER", "FROM_JOB"];
    let line = |q: &str, key: &str, to: Option<&str>, id: &str, text: &str, job: &str| -> Vec<Cell> {
        ["QSYS", q, key, to.unwrap_or(""), if to.is_some() { "REPLY" } else { "INQUIRY" }, id, text, "&N Cause . . . . . :   The printer needs different forms. &N Recovery  . . . :   Load the forms, then type G to go on or C to cancel.", "2026-12-28-09.30.05.000000", "OPERATOR", job]
            .iter().enumerate().map(|(i, s)| if i == 3 && to.is_none() { None } else { vary(s, 302) }).collect()
    };
    let mut rows = vec![line("QSYSOPR", "00000A40", None, "CPA0702", "Job SAVEJOB ended with an error. (C G)", "123400/OPERATOR/SAVEJOB"),
        line("QSYSOPR", "00000B80", None, "CPA3394", "Load form type 'LABELS' device QPRINT writer QPRINT. (C G)", "123456/QSPLJOB/QPRINT"),
        line("QSYSOPR", "00000C00", None, "CPA3394", "Answered long ago. (C G)", "123456/QSPLJOB/QPRINT"), line("QSYSOPR", "00000C40", Some("00000C00"), "", "G", "123456/QSPLJOB/QPRINT")];
    rows.extend(answered.iter().map(|k| line("QSYSOPR", "00000D00", Some(k), "", "G", "1/DEMO/HALYARD")));
    Table { fields: names.iter().map(|n| (*n, 449, 302, 0, 0, 37)).collect(), rows }
}

fn database(mut s: TcpStream) -> Option<()> {
    handshake(&mut s, DATABASE)?;
    let mut answered: Vec<String> = vec![];
    let mut manual = false;
    let job = encode(&format!("{:<10}{:<10}{:06}", "QZDASOINIT", "QUSER", JOBS.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    let (mut open, mut left, mut at, mut slow): (Option<Table>, Vec<Table>, usize, bool) = (None, vec![], 0, false);
    let (mut change, mut last): (u32, (i32, &str, String)) = (0, (0, "00000", String::new()));
    loop {
        let r = asked(&mut s)?;
        let bitmap = r.u32(20).ok()?;
        let reply = |class: u16, code: i32| {
            let mut t = [0u8; 20];
            t[10..12].copy_from_slice(&r.id().to_be_bytes());
            t[14..16].copy_from_slice(&class.to_be_bytes());
            t[16..20].copy_from_slice(&code.to_be_bytes());
            let mut p = Packet::new(DATABASE, 0x2800, &t);
            p.0[12..16].copy_from_slice(&r.0[12..16]);
            p
        };
        let ca = |state: &str, changed: u32, sets: u32| { let mut b = vec![0u8; 136]; b[100..104].copy_from_slice(&sets.to_be_bytes()); b[104..108].copy_from_slice(&changed.to_be_bytes()); b[131..136].copy_from_slice(&encode_padded(state, 5)); b };
        let sec = r.sections();
        // A request must say how many parameters it carries.
        if r.u16(38).ok()? as usize != sec.len() { return None; }
        let get = |cp: u16| sec.iter().find(|x| x.0 == cp).map(|x| x.1);
        // Without the reply bit, the server says nothing at all.
        let answer = bitmap & 0x8000_0000 != 0;
        let p = match r.id() {
            // Without auto-commit the isolation level must be *CHG.
            0x1F80 if get(0x3824) == Some(&[0xD5]) && get(0x380E) != Some(&[0, 2]) => reply(7, -1),
            0x1F80 => { manual = get(0x3824) == Some(&[0xD5]); let mut a = vec![0u8; 2 + 120]; a[90..116].copy_from_slice(&job); reply(0, 0).section(0x3804, &a) }
            0x1D00 => reply(0, 0),
            0x1807 | 0x1808 if manual && get(0x380F) == Some(&[1]) => { let n = ADDED.take(); if r.id() == 0x1807 { *ledger() += n; } reply(0, 0) }
            0x1803 => {
                let sql = from_utf16(get(0x3831)?.get(6..)?);
                slow = sql.to_uppercase().contains("SLOW");
                (open, left, change) = (None, vec![], 0);
                let on = |t: &str| crate::sql::may_change(&sql) && crate::sql::tables(&sql).first().is_some_and(|x| x.1 == t);
                let plan = if manual && on("OLDFILE") { Plan::Refuse(-7008, "55019", "OLDFILE in DEMOLIB not valid for operation.".into()) } else if sql.contains("SYSTOOLS.SPOOLED_FILE_DATA") && !sql.starts_with("SELECT SPOOLED_DATA") { search_spool(&sql, s.local_addr().ok()?.port()) } else { plan(&sql, &mut answered) };
                if on("LEDGER") && matches!(plan, Plan::Change(1)) { if manual { ADDED.set(ADDED.get() + 1); } else { *ledger() += 1; } }
                match plan {
                    Plan::Refuse(code, state, text) => { last = (code, state, text); reply(1, code).section(0x3807, &ca(state, 0, 0)) }
                    Plan::Rows(t) => { let f = describe(&t); open = Some(t); reply(0, 0).section(0x3812, &f).section(0x3807, &ca("00000", 0, 0)) }
                    Plan::Change(n) => { change = n; reply(0, 0).section(0x3812, &[]).section(0x3807, &ca("00000", 0, 0)) }
                    Plan::Results(v) => { left = v; reply(0, 0).section(0x3807, &ca("00000", 0, 0)) }
                }
            }
            0x1805 => reply(0, 0).section(0x3807, &ca("00000", change, left.len() as u32)),
            0x1804 => {
                at = 0;
                if !left.is_empty() { open = Some(left.remove(0)); }
                let mut stopped = false;
                for _ in 0..if slow { 200 } else { 0 } {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    let mut c = jobs();
                    if let Some(i) = c.iter().position(|j| *j == job) { c.remove(i); stopped = true; break; }
                }
                if stopped { last = (-952, "57014", "Processing of the SQL statement ended. Reason code 1.".into()); reply(1, -952) }
                else { let p = reply(0, 0).section(0x3807, &ca("00000", 0, 0)); match (&open, bitmap & 0x0800_0000 != 0) { (Some(t), true) => p.section(0x3812, &describe(t)), _ => p } }
            }
            0x180B => {
                let t = open.as_ref()?;
                let n = u32::from_be_bytes(get(0x380C)?.try_into().ok()?) as usize;
                let rows = &t.rows[at.min(t.rows.len())..(at + n).min(t.rows.len())];
                at += rows.len();
                let end = rows.len() < n;
                let p = if end { reply(1, 100) } else { reply(0, 0) };
                if rows.is_empty() { p } else { p.section(0x380E, &encode_rows(t, rows)) }
            }
            0x1816 => {
                let k = u32::from_be_bytes(get(0x3818)?.try_into().ok()?);
                let text = format!("Customer {k}: préfère le matin. ").repeat(if k == 2 { 40_000 } else { 1 });
                let ask = u32::from_be_bytes(get(0x3819)?.try_into().ok()?) as usize;
                let b = &text.as_bytes()[..text.len().min(ask)];
                reply(0, 0).section(0x380F, &[&1208u16.to_be_bytes()[..], &(b.len() as u32).to_be_bytes(), b].concat()).section(0x3810, &[&[0, 4][..], &(text.len() as u32).to_be_bytes()].concat())
            }
            0x1F00 => {
                let msg = |s: &str| { let b = encode(s); [&37u16.to_be_bytes()[..], &(b.len() as u16).to_be_bytes(), &b].concat() };
                reply(0, 0).section(0x3801, &[&37u16.to_be_bytes()[..], &encode(&format!("SQL{:04}", -last.0))].concat()).section(0x3802, &msg(&last.2))
                    .section(0x3803, &msg("&N Cause . . . . . :   This is the demo host. &N Recovery  . . . :   Check the statement and try again.")).section(0x3807, &ca(last.1, 0, 0))
            }
            0x1818 => { jobs().push(get(0x3826)?.get(4..)?.to_vec()); reply(0, 0) }
            0x180A => reply(0, 0),
            _ => reply(3, -1),
        };
        if answer { p.send(&mut s).ok()?; }
    }
}
