//! Spooled file, IFS and source member tabs. Network work runs on one worker thread per tab.
mod compile;
mod editor;
mod find;
mod inside;
mod recent;
mod sets;
mod source;
use editor::{Doc, Editor, Target};
pub use editor::{no_outline, set_no_outline};
use super::icons::{self, Icon};
use super::search::{Row, Search, Tally};
use super::signon::{Gate, Grant};
use super::terminal::{trust, weaker};
use super::theme::{self, col, palette, primary, row, Col};
use crate::host::{command::{self, Change, Message}, database::{Database, Failure}, files::{Entry, Files}, source::{self as members, Item}, spool::{Action, Spool, Spooled}, Login};
use crate::net::Error;
use crate::{config::System, ebcdic, pdf, printing, system};
use eframe::egui::*;
use std::path::PathBuf;
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind { Spool, Files, Source }

enum Ask { Connect(Login, Arc<Grant>), Spool(u64, String), Pages(Spooled), Act(Spooled, Action), Change(Spooled, Change), Messages(Vec<String>), Answer(Message, String, Vec<String>), Dir(String), Peek(String, Option<u64>), Download(String, Option<u64>, PathBuf), Upload(Vec<Sending>), MakeFolder(String), /// Make something empty and open it.
    MakeFile(String), MakeSource(String, String, u16, String), MakeMember(members::Member, String, String), Rename(String, String), Remove(String, bool), Sources(String), /// List these libraries.
    Set(Vec<String>), /// These work on a name in a library or source file.
    RenameSource(String, String, String), RemoveSource(String, String), /// A place, a name in it, its type if that changes, and its text.
    Describe(String, String, Option<String>, String), SaveSource(members::Member, PathBuf), Edit(Target), /// The command, more libraries to search, and whether it may replace what's there.
    Compile(members::Member, String, Vec<String>, bool), /// Save this text, even over a newer version if true.
    Store(Box<Doc>, String, bool), /// Look for text inside SPOOL files.
    Inside(inside::Job), Reconnect }
impl Ask {
    /// The same again, if it only reads, so that doing it twice changes nothing.
    fn again(&self) -> Option<Ask> {
        Some(match self {
            Ask::Spool(n, u) => Ask::Spool(*n, u.clone()), Ask::Pages(f) => Ask::Pages(f.clone()), Ask::Messages(q) => Ask::Messages(q.clone()), Ask::Dir(d) => Ask::Dir(d.clone()),
            Ask::Peek(p, n) => Ask::Peek(p.clone(), *n), Ask::Sources(p) => Ask::Sources(p.clone()), Ask::Set(v) => Ask::Set(v.clone()), Ask::Edit(t) => Ask::Edit(t.clone()),
            _ => return None,
        })
    }
}
/// One file to send: where it is here, where it goes, and whether it may replace one there.
struct Sending { from: PathBuf, to: String, replace: bool }
enum Got { Compiled(members::Member, crate::host::compile::Compiled), /// Nothing was done, as this is there already.
    Exists(members::Member, String, crate::host::compile::Object), Sources(String, Vec<Item>), Opened(Box<Doc>, String), Stored(Box<Doc>), Conflict, Connected(String), Batch(u64, Vec<Spooled>), Listed(u64), Acted(Spooled, Action), Altered(Spooled, Change), Messages(Vec<Message>, Option<String>), Pages(Vec<String>, bool), Printers(Result<printing::Printers, String>), Printed(Result<String, String>), Dir(String, Vec<Entry>), Peek(Vec<u8>, bool), Note(String), Picked(Vec<PathBuf>), Progress(String), /// The folder on screen changed: what was done, what
    /// went wrong, and a path that is now another one.
    Changed(String, Option<String>, Option<(String, String)>), Untrusted(String, String), Weaker(u8, u8), SignOnFailed(String), /// Why, and whether there's no connection any more.
    Failed(String, bool), Reconnected, /// A search has its own connection now.
    Searching }

const PEEK: usize = 256 * 1024;

pub struct HostTab { /// The error is that there's no connection any more.
    lost: bool, /// A folder to open an SSH tab in.
    pub shell: Option<String>,
    pub system: System, pub kind: Kind,
    ask: Sender<Ask>, got: Receiver<Got>, tx: Sender<Got>,
    print: Option<PrintDialog>, printing: bool,
    busy: bool, connected: bool, pub gate: Gate, error: Option<String>, note: Option<String>, untrusted: Option<(String, String)>, weaker: Option<(u8, u8)>,
    search: Search,
    stop: Arc<Stopper>,
    /// Identifies the current list request; anything from an older one is ignored.
    listing: u64, version: String, loading: bool, partial: bool,
    /// Column and descending, for whichever list this tab shows.
    sort: (usize, bool),
    tally: Tally, stale: bool,
    owner: String, spool: Vec<Spooled>, chosen: Option<Spooled>, pages: Vec<String>, page: usize, cut: bool, confirm: bool,
    dir: String, path_edit: String, entries: Vec<Entry>, file: Option<Entry>, peek: Option<(Vec<u8>, bool)>, as_ebcdic: bool,
    task: Option<Task>, picking: bool, sending: bool,
    change: Option<ChangeDialog>, inbox: Option<Inbox>,
    /// Libraries, source files or members, and the text to look for in them.
    items: Vec<Item>, filter: String,
    /// Shown instead of the list while something is open in it.
    pub editor: Option<Editor>,
    recent: crate::history::Recent, /// A folder just added to it, dropped again if it only led to the next one.
    passing: Option<String>, /// A file to show once its folder is listed.
    wanted: Option<String>, /// The row clicked once, when opening takes two.
    marked: Option<String>, /// Compile the member being opened.
    compile_next: bool,
    find: find::Find, inside: inside::Inside,
    sets: crate::history::Kept<crate::history::Sets>, /// The one being worked with, if not the library list.
    set: Option<String>, set_dialog: Option<sets::SetDialog>,
}

struct ChangeDialog { file: Spooled, queue: String, form: String, copies: String, next: bool, focused: bool, wrong: Option<String> }
/// Messages waiting for a reply. `list` is empty until they arrive.
struct Inbox { queues: Vec<String>, words: Vec<String>, list: Option<Vec<Message>>, at: usize, reply: String, wrong: Option<String>, focus: bool }

/// A question about files that is waiting for an answer.
enum Task { NewFolder { name: String, focused: bool }, NewFile { name: String, focused: bool }, NewSource { name: String, focused: bool, width: u16, about: String }, Describe { name: String, focused: bool, was: String, kind: String, about: String }, NewMember { name: String, focused: bool, kind: String, about: String }, Rename { from: String, name: String, focused: bool }, Remove { path: String, folder: bool, link: bool }, Replace { files: Vec<PathBuf>, there: Vec<String> } }
/// Why this can't be the name of a file or folder.
fn bad_name(n: &str) -> Option<&'static str> {
    if n.contains(['/', '\0']) { Some("A name can't contain /") } else if matches!(n, "." | "..") { Some("That name is reserved") } else if n.chars().count() > 255 { Some("That name is too long") } else { None }
}
/// The code page to label an uploaded file with. The bytes are never changed.
fn encoding(start: &[u8]) -> u16 {
    let utf8 = match std::str::from_utf8(start) { Ok(_) => true, Err(e) => e.error_len().is_none() };
    if utf8 && !start.contains(&0) { 1208 } else { 1252 }
}

struct PrintDialog { printers: Option<Result<printing::Printers, String>>, printer: Option<String>, copies: u32, filter: String, focused: bool }
/// Whether a click marked a row without opening it.
fn marks(r: &Response) -> bool { theme::double(&r.ctx) && (r.clicked() || r.secondary_clicked()) }
fn last_printer() -> Id { Id::unique("last-printer") }
fn title(f: &Spooled) -> String { format!("{} {}/{}/{} #{}", f.name, f.job_number, f.user, f.job, f.number) }

/// Lets the UI thread interrupt a list that is still arriving.
#[derive(Default)]
struct Stopper { flag: AtomicBool, sock: Mutex<Option<TcpStream>> }
impl Stopper {
    fn stop(&self) {
        self.flag.store(true, Ordering::SeqCst);
        if let Some(s) = self.sock.lock().unwrap_or_else(|e| e.into_inner()).as_ref() { let _ = s.shutdown(Shutdown::Both); }
    }
}

const SPOOL_HEADINGS: [&str; 6] = ["File", "Job", "Status", "Pages", "Queue", "Created"];
const CREATED: usize = 5;
/// Sort by a column of `SPOOL_HEADINGS`; ties are newest first.
fn sort_spool(v: &mut [Spooled], (col, desc): (usize, bool)) {
    v.sort_by(|a, b| {
        let o = match col {
            0 => a.name.cmp(&b.name),
            1 => (&a.user, &a.job).cmp(&(&b.user, &b.job)),
            2 => a.status.cmp(&b.status),
            3 => a.pages.cmp(&b.pages),
            4 => (&a.library, &a.queue).cmp(&(&b.library, &b.queue)),
            _ => (&a.date, &a.time, a.number).cmp(&(&b.date, &b.time, b.number)),
        };
        (if desc { o.reverse() } else { o }).then_with(|| (&b.date, &b.time, b.number).cmp(&(&a.date, &a.time, a.number)))
    });
}
/// Sort by name, size or date. Folders always come first.
fn sort_entries(v: &mut [Entry], (col, desc): (usize, bool)) {
    v.sort_by_cached_key(|e| e.name.to_lowercase());
    v.sort_by(|a, b| {
        let o = match col { 1 if !a.directory && !b.directory => a.size.cmp(&b.size), 2 => a.modified.cmp(&b.modified), 0 => a.name.to_lowercase().cmp(&b.name.to_lowercase()), _ => std::cmp::Ordering::Equal };
        b.directory.cmp(&a.directory).then(if desc { o.reverse() } else { o })
    });
}
/// Clicking the active heading flips it; a new one starts in its natural order.
fn next_sort(now: (usize, bool), col: usize, starts_desc: bool) -> (usize, bool) { if now.0 == col { (col, !now.1) } else { (col, starts_desc) } }

pub fn status_label(s: &str) -> String {
    if s == "*MESSAGE" { return "Needs reply".into(); }
    let s = s.trim_start_matches('*').to_lowercase();
    let mut c = s.chars();
    c.next().map_or("Unknown".into(), |f| f.to_uppercase().collect::<String>() + c.as_str())
}
pub fn commas(n: u64) -> String {
    let d = n.to_string();
    d.chars().enumerate().flat_map(|(i, c)| (i > 0 && (d.len() - i) % 3 == 0).then_some(',').into_iter().chain([c])).collect()
}
pub fn count(n: u64, one: &str) -> String { format!("{} {one}{}", commas(n), if n == 1 { "" } else { "s" }) }
fn summary(shown: usize, total: usize, pages: u64, loading: bool, partial: bool) -> String {
    let files = if shown == total { count(total as u64, "file") } else { format!("{} of {}", commas(shown as u64), count(total as u64, "file")) };
    if loading { return if total == 0 { "Waiting for the system's list".into() } else { format!("Loading, {files} so far") }; }
    let all = format!("{files}, {}", count(pages, "page"));
    if partial { format!("Incomplete list: {all}") } else { all }
}

fn folder_summary(v: &[Entry], busy: bool) -> String {
    if busy && v.is_empty() { return "Loading".into(); }
    let folders = v.iter().filter(|e| e.directory).count() as u64;
    let bytes: u64 = v.iter().filter(|e| !e.directory).map(|e| e.size).sum();
    format!("{}, {}, {}", count(folders, "folder"), count(v.len() as u64 - folders, "file"), size(bytes))
}

fn unsure(e: &Error) -> String { format!("{e}, so check whether this worked") }
/// One connection, reopened on demand after a network failure.
struct Worker { stop: Arc<Stopper>, tx: Sender<Got>, ctx: Context, kind: Kind, login: Option<(Login, Arc<Grant>, u8)>, spool: Option<Spool>, files: Option<Files>, db: Option<Database>, /// The system cut off what was asked last, and part of its answer had been shown.
    cut: bool, begun: bool, /// What's asked changes nothing.
    reads: bool }
impl Worker {
    fn spool(&mut self) -> Result<&mut Spool, Error> {
        if self.spool.is_none() { let (l, g, n) = self.login.as_ref().ok_or(Error::Host("Sign on first".into()))?; let s = g.using(|| Spool::connect(l, *n))?;
            *self.stop.sock.lock().unwrap_or_else(|e| e.into_inner()) = s.socket().ok();
            self.spool = Some(s);
        }
        Ok(self.spool.as_mut().unwrap())
    }
    fn files(&mut self) -> Result<&mut Files, Error> {
        if self.files.is_none() { let (l, g, n) = self.login.as_ref().ok_or(Error::Host("Sign on first".into()))?; self.files = Some(g.using(|| Files::connect(l, *n))?); }
        Ok(self.files.as_mut().unwrap())
    }
    /// Use the database server, which runs commands the print server can't.
    fn with_db<T>(&mut self, f: impl FnOnce(&mut Database) -> Result<T, Failure>) -> Result<T, Error> {
        if self.db.is_none() {
            let (l, g, n) = self.login.as_ref().ok_or(Error::Host("Sign on first".into()))?;
            self.db = Some(g.using(|| Database::connect(l, *n)).map_err(|e| match e { e @ Error::Io(_) => Error::Host(format!("This needs the database server, which didn't answer. {e}")), e => e })?);
        }
        f(self.db.as_mut().unwrap()).map_err(|e| match e {
            Failure::Sql(e) => Error::Host(e.to_string()),
            Failure::Link(e) => { self.db = None; self.cut = e.cut(); Error::Host(match (self.cut, self.reads) { (true, true) => e.to_string(), (true, false) => unsure(&e), (_, true) => format!("The connection was lost. {e}"), _ => format!("The connection was lost, so check whether this worked. {e}") }) }
        })
    }
    fn live(&self) -> bool { match self.kind { Kind::Spool => self.spool.is_some(), Kind::Files => self.files.is_some(), Kind::Source => self.db.is_some() } }
    /// Do what's asked on a connection that's still there, also if the system restarted meanwhile.
    fn answer(&mut self, a: Ask) -> Result<Got, Error> {
        if self.spool.as_mut().is_some_and(Spool::ended) { self.spool = None; }
        if self.files.as_mut().is_some_and(Files::ended) { self.files = None; }
        if self.db.as_mut().is_some_and(Database::ended) { self.db = None; }
        let (again, had) = (a.again(), self.spool.is_some() || self.files.is_some() || self.db.is_some());
        let calls = matches!(a, Ask::Connect(..) | Ask::Reconnect);
        (self.cut, self.begun, self.reads) = (false, false, again.is_some());
        let mut r = self.handle(a);
        let clear = |w: &mut Worker, r: &Result<Got, Error>| if r.as_ref().is_err_and(|e| !matches!(e, Error::Host(_))) { w.spool = None; w.files = None; };
        clear(self, &r);
        // Some networks only say so when something is sent
        if let (Err(e), Some(a), true) = (&r, again, had) { if (e.cut() || self.cut) && !self.begun { r = self.handle(a); clear(self, &r); } }
        r.map_err(|e| if e.cut() && !calls && !self.reads { Error::Host(unsure(&e)) } else { e })
    }
    fn open(&mut self) -> Result<(), Error> { match self.kind { Kind::Spool => { self.spool()?; } Kind::Files => { self.files()?; } Kind::Source => { self.with_db(|_| Ok(()))?; } } Ok(()) }
    fn handle(&mut self, a: Ask) -> Result<Got, Error> {
        Ok(match a {
            Ask::Connect(l, g) => {
                (self.login, self.spool, self.files, self.db) = (None, None, None, None);
                let info = g.sign_on(&l)?;
                self.login = Some((l, g, info.password_level));
                self.open()?;
                Got::Connected(info.version)
            }
            Ask::Reconnect => { self.open()?; Got::Reconnected }
            Ask::Spool(n, u) => {
                let (tx, ctx, stop) = (self.tx.clone(), self.ctx.clone(), self.stop.clone());
                let mut begun = false;
                let r = self.spool()?.list(&u, |b| { begun = true; let ok = tx.send(Got::Batch(n, b)).is_ok(); ctx.request_repaint(); ok && !stop.flag.load(Ordering::SeqCst) });
                self.begun = begun;
                // A stopped list leaves replies in flight, so start afresh.
                if self.stop.flag.swap(false, Ordering::SeqCst) || matches!(r, Ok(false)) { self.spool = None; } else { r?; }
                Got::Listed(n)
            }
            Ask::Pages(f) => { let (p, cut) = self.spool()?.pages(&f)?; Got::Pages(p, cut) }
            Ask::Inside(j) => { j.start(self.login.clone().ok_or(Error::Host("Sign on first".into()))?, self.ctx.clone()); Got::Searching }
            Ask::Act(f, a) => { self.spool()?.act(&f, a)?; Got::Acted(f, a) }
            Ask::Change(f, c) => { let cl = c.command(&f).map_err(Error::Host)?; self.with_db(|d| command::run(d, &cl))?; Got::Altered(f, c) }
            Ask::Messages(q) => Got::Messages(self.with_db(|d| command::messages(d, &q))?, None),
            Ask::Answer(m, text, q) => {
                let cl = m.answer(&text).map_err(Error::Host)?;
                self.with_db(|d| command::run(d, &cl))?;
                self.reads = true;
                let left = self.with_db(|d| command::messages(d, &q)).map_err(|e| Error::Host(format!("The reply was sent, but the list couldn't be read again. {e}")))?;
                Got::Messages(left, Some(format!("Answered {} with {}", if m.id.is_empty() { "the message" } else { &m.id }, text.trim())))
            }
            Ask::Sources(p) => { let (p, v) = self.with_db(|d| members::list(d, &p).map_err(Failure::Link))?; Got::Sources(p, v) }
            Ask::Set(v) => Got::Sources(String::new(), self.with_db(|d| members::libraries(d, &v).map_err(Failure::Link))?),
            Ask::Edit(t) => self.fetch(t)?,
            Ask::Compile(m, cl, libraries, replace) => match crate::host::compile::run(&mut self.alone()?, &m, &cl, &libraries, replace)? { crate::host::compile::Ran::Exists(o) => Got::Exists(m, cl, o), crate::host::compile::Ran::Done(c) => Got::Compiled(m, c) },
            Ask::Store(d, text, force) => self.store(*d, &text, force)?,
            Ask::Dir(d) => { let v = self.files()?.list(&d)?; Got::Dir(d, v) }
            Ask::Peek(p, size) => {
                let mut v = vec![];
                self.files()?.read(&p, size, |b| { v.extend_from_slice(b); Ok(v.len() < PEEK) })?;
                let cut = v.len() > PEEK;
                v.truncate(PEEK);
                Got::Peek(v, cut)
            }
            Ask::MakeFolder(p) => { self.files()?.make_folder(&p)?; Got::Changed(format!("Created {}", leaf(&p)), None, None) }
            // Text typed here is written as UTF-8, so the system is told so.
            Ask::MakeFile(p) => { self.files()?.write(&p, false, 1208, &[][..], |_| {})?; self.fetch(Target::File(p, None))? }
            Ask::MakeSource(l, f, width, about) => { members::create_file(&mut self.alone()?, &l, &f, width, &about)?; let (p, v) = self.with_db(|d| members::list(d, &format!("{l}/{f}")).map_err(Failure::Link))?; Got::Sources(p, v) }
            Ask::MakeMember(m, kind, about) => { members::create_member(&mut self.alone()?, &m, &kind, &about)?; self.fetch(Target::Member(m))? }
            Ask::Rename(a, b) => { self.files()?.rename(&a, &b)?; Got::Changed(format!("Renamed {} to {}", leaf(&a), leaf(&b)), None, Some((a, b))) }
            Ask::Remove(p, folder) => { let f = self.files()?; if folder { f.delete_folder(&p)? } else { f.delete_file(&p)? } Got::Changed(format!("Deleted {}", leaf(&p)), None, Some((p.clone(), parent(&p)))) }
            Ask::RenameSource(place, a, b) => { members::rename(&mut self.alone()?, &place, &a, &b)?; Got::Changed(format!("Renamed {a} to {b}"), None, None) }
            Ask::Describe(place, n, kind, about) => { members::describe(&mut self.alone()?, &place, &n, kind.as_deref(), &about)?; Got::Changed(format!("Changed {n}"), None, None) }
            Ask::RemoveSource(place, n) => { members::remove(&mut self.alone()?, &place, &n)?; Got::Changed(format!("Deleted {n}"), None, None) }
            Ask::SaveSource(m, to) => {
                let text = members::Source::load(&mut self.alone()?, &m)?.text() + "\n";
                let (path, mut f) = create_new(to)?;
                if let Err(e) = std::io::Write::write_all(&mut f, text.as_bytes()) { let _ = std::fs::remove_file(&path); return Err(e.into()); }
                Got::Note(format!("Saved to {}", path.display()))
            }
            Ask::Upload(list) => {
                let (total, mut done, mut failed) = (list.len(), 0, None);
                for s in list {
                    match self.upload(&s, done, total) {
                        Ok(()) => done += 1,
                        Err(e) => { if !matches!(e, Error::Host(_)) { self.files = None; } failed = Some(format!("Couldn't upload {}: {e}", leaf(&s.to))); break; }
                    }
                }
                Got::Changed(if done == 0 { String::new() } else { format!("Uploaded {}", count(done as u64, "file")) }, failed, None)
            }
            Ask::Download(p, size, to) => {
                let (path, mut f) = create_new(to)?;
                let r = self.files()?.read(&p, size, |b| std::io::Write::write_all(&mut f, b).map(|_| true));
                if let Err(e) = r { let _ = std::fs::remove_file(&path); return Err(e); }
                Got::Note(format!("Saved to {}", path.display()))
            }
        })
    }
}
/// Reads a local file until someone presses Stop.
struct Stoppable<R>(R, Arc<Stopper>);
impl<R: std::io::Read> std::io::Read for Stoppable<R> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> { if self.1.flag.load(Ordering::SeqCst) { Err(std::io::Error::other("stopped")) } else { self.0.read(b) } }
}
impl Worker {
    fn upload(&mut self, s: &Sending, done: usize, total: usize) -> Result<(), Error> {
        use std::io::Read;
        let here = |e: std::io::Error| Error::Host(format!("{e}"));
        if s.from.is_dir() { return Err(Error::Host("folders can't be uploaded, only files".into())); }
        let mut f = std::fs::File::open(&s.from).map_err(here)?;
        let all = f.metadata().map_err(here)?.len();
        let mut start = vec![];
        f.by_ref().take(65536).read_to_end(&mut start).map_err(here)?;
        let ccsid = encoding(&start);
        let (tx, ctx, stop, name) = (self.tx.clone(), self.ctx.clone(), self.stop.clone(), leaf(&s.to).to_string());
        let mut told = std::time::Instant::now();
        let of = if total > 1 { format!(" ({} of {total})", done + 1) } else { String::new() };
        let _ = tx.send(Got::Progress(format!("Uploading {name}{of}")));
        ctx.request_repaint();
        self.files()?.write(&s.to, s.replace, ccsid, Stoppable(std::io::Cursor::new(start).chain(f), stop), |n| {
            if told.elapsed().as_millis() < 150 { return; }
            told = std::time::Instant::now();
            let _ = tx.send(Got::Progress(format!("Uploading {name}{of}, {} of {}", size(n), size(all))));
            ctx.request_repaint();
        }).map(|_| ())
    }
}
/// Create a file without ever replacing an existing one.
pub fn create_new(p: PathBuf) -> std::io::Result<(PathBuf, std::fs::File)> {
    let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    for n in 0..1000 {
        let q = if n == 0 { p.clone() } else { p.with_file_name(format!("{stem} ({n}){ext}")) };
        match std::fs::File::create_new(&q) { Ok(f) => return Ok((q, f)), Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {} Err(e) => return Err(e) }
    }
    Err(std::io::Error::other("Too many copies of this file already exist"))
}
pub fn downloads(name: &str) -> PathBuf { system::downloads_folder().join(system::file_name(name)) }
/// Whether a folder can be typed in a shell. Some characters in a name would act as keys there.
fn typable(path: &str) -> bool { path.starts_with('/') && !path.chars().any(char::is_control) }
/// The size to expect when reading. A link's own size isn't its target's.
fn listed(e: &Entry) -> Option<u64> { (!e.link).then_some(e.size) }
fn size(n: u64) -> String {
    match n { 0..=1023 => format!("{n} B"), 1024..=1_048_575 => format!("{:.1} KB", n as f64 / 1024.0), 1_048_576..=1_073_741_823 => format!("{:.1} MB", n as f64 / 1_048_576.0), _ => format!("{:.2} GB", n as f64 / 1_073_741_824.0) }
}
/// "Everyone" was asked for, but only the signed-on user's files came back.
fn only_own(owner: &str, user: &str, files: &[Spooled]) -> bool {
    owner == "*ALL" && !files.is_empty() && files.iter().all(|f| f.user.eq_ignore_ascii_case(user.trim()))
}
/// Civil date from Unix seconds, in UTC.
fn day(t: i64) -> String {
    if t <= 0 { return String::new(); }
    let z = t.div_euclid(86400) + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{}-{m:02}-{:02}", yoe + era * 400 + (m <= 2) as i64, doy - (153 * mp + 2) / 5 + 1)
}

impl HostTab {
    pub fn open(system: System, kind: Kind, keep: bool, private: bool, ctx: &Context) -> HostTab {
        let (ask, rx) = channel::<Ask>();
        let (tx, got) = channel();
        let local = tx.clone();
        let ctx = ctx.clone();
        let stop = Arc::new(Stopper::default());
        let stopper = stop.clone();
        std::thread::spawn(move || {
            let mut w = Worker { stop: stopper.clone(), tx: tx.clone(), ctx: ctx.clone(), kind, login: None, spool: None, files: None, db: None, cut: false, begun: false, reads: false };
            for a in rx {
                // Stop was pressed just as the last list finished: its socket is closed.
                if stopper.flag.swap(false, Ordering::SeqCst) { w.spool = None; }
                let connecting = matches!(a, Ask::Connect(..));
                let r = w.answer(a).unwrap_or_else(|e| {
                    match e {
                        Error::Untrusted { fingerprint, reason } => Got::Untrusted(fingerprint, reason),
                        Error::Weaker { was, now } => Got::Weaker(was, now),
                        e if connecting || matches!(e, Error::Refused(_)) => Got::SignOnFailed(e.to_string()),
                        e => Got::Failed(e.to_string(), !w.live()),
                    }
                });
                if tx.send(r).is_err() { break; }
                ctx.request_repaint();
            }
        });
        let mut error = None;
        let file = |n: &str| if keep && kind != Kind::Spool { crate::config::folder().map(|d| d.join(n)) } else { None };
        let recent = crate::history::Recent::open(file("recent.json"), &system.host).unwrap_or_else(|e| { error = Some(format!("The recent list can't be read. {e}")); Default::default() });
        let sets = if kind == Kind::Source { crate::history::Kept::<crate::history::Sets>::open(file("library-sets.json"), &system.host).unwrap_or_else(|e| { error = Some(format!("The library sets can't be read. {e}")); Default::default() }) } else { Default::default() };
        let set = sets.now.chosen.clone().filter(|s| sets.now.sets.contains_key(s));
        let start = if kind == Kind::Files { "/home" } else { "" };
        HostTab { gate: Gate::new(&system, private), system, kind, ask, got, tx: local, print: None, printing: false, busy: false, connected: false, error, recent, passing: None, wanted: None, marked: None, compile_next: false, find: Default::default(), inside: Default::default(), sets, set, set_dialog: None, note: None, untrusted: None, weaker: None, lost: false, shell: None, search: Search::default(),
            stop, listing: 0, version: String::new(), loading: false, partial: false, sort: match kind { Kind::Spool => (CREATED, true), _ => (0, false) }, tally: Tally::default(), stale: true,
            owner: "*CURRENT".into(), spool: vec![], chosen: None, pages: vec![], page: 0, cut: false, confirm: false,
            dir: start.into(), path_edit: start.into(), items: vec![], filter: String::new(), editor: None, entries: vec![], file: None, peek: None, as_ebcdic: false, task: None, picking: false, sending: false, change: None, inbox: None }
    }
    #[cfg(test)]
    pub fn marked(&self) -> Option<&str> { self.marked.as_deref() }
    #[cfg(test)]
    pub fn reading(&self) -> bool { self.chosen.is_some() && !self.pages.is_empty() }
    #[cfg(test)]
    pub fn trouble(&self) -> Option<(&str, bool)> { self.error.as_deref().map(|e| (e, self.lost)) }
    #[cfg(test)]
    pub fn place(&self) -> &str { &self.dir }
    #[cfg(test)]
    pub fn waiting(&self) -> bool { self.busy }
    pub fn connected(&self) -> bool { self.connected }
    /// Adopt edited settings; a signed-on tab keeps the connection it has.
    pub fn update(&mut self, s: &System) {
        if self.connected { return; }
        if self.gate.user == self.system.user && !self.gate.private { self.gate.user = s.user.clone(); }
        (self.untrusted, self.weaker) = (None, None);
        self.error = None;
        self.system = s.clone();
    }
    fn send(&mut self, a: Ask) { self.busy = true; self.error = None; self.lost = false; self.note = None; let _ = self.ask.send(a); }
    fn sign_on(&mut self) {
        let (l, g) = self.gate.login(&self.system);
        self.send(Ask::Connect(l, g));
    }
    /// Sign on with the system's shared sign-on, if this tab is waiting for one.
    pub fn offer(&mut self, g: &Arc<Grant>) { if !self.connected && !self.busy && self.untrusted.is_none() && self.weaker.is_none() && self.gate.take(g, &self.system) { self.sign_on(); } }
    /// Stop loading and keep what has arrived.
    fn stop_loading(&mut self) {
        if !self.loading { return; }
        self.stop.stop();
        self.listing += 1;
        (self.loading, self.busy, self.partial) = (false, false, true);
    }
    fn load_spool(&mut self) -> Ask {
        self.stop_loading();
        self.listing += 1;
        self.spool.clear();
        (self.loading, self.partial, self.stale) = (true, false, true);
        Ask::Spool(self.listing, self.owner.trim().into())
    }
    fn refresh(&mut self) { let a = match self.kind { Kind::Spool => self.load_spool(), Kind::Files => Ask::Dir(self.dir.clone()), Kind::Source => self.sources(self.dir.clone()) }; self.send(a); }

    pub fn poll(&mut self) {
        self.inside_poll();
        while let Ok(g) = self.got.try_recv() {
            match g {
                Got::Batch(n, b) => {
                    if n != self.listing { continue; }
                    if let Some(c) = &mut self.chosen { if let Some(s) = b.iter().find(|s| s.same(c)) { *c = s.clone(); } }
                    self.spool.extend(b);
                    sort_spool(&mut self.spool, self.sort);
                    self.stale = true;
                    continue;
                }
                Got::Listed(n) if n != self.listing => continue,
                Got::Progress(s) => { self.note = Some(s); continue; }
                Got::Picked(v) => { self.picking = false; self.consider(v); continue; }
                // Printing is separate from the host connection, so it leaves `busy` alone.
                Got::Printers(r) => {
                    if let Some(d) = &mut self.print {
                        if let Ok(p) = &r { d.printer = d.printer.take().filter(|n| p.names.contains(n)).or_else(|| p.default.clone()); }
                        d.printers = Some(r);
                    }
                    continue;
                }
                Got::Printed(r) => {
                    self.printing = false;
                    match r { Ok(n) => self.note = Some(n), Err(e) => { self.note = None; self.error = Some(format!("Couldn't print: {e}")); } }
                    continue;
                }
                _ => self.busy = false,
            }
            match g {
                Got::Connected(v) => { self.connected = true; self.version = v; self.gate.connected(); self.refresh(); }
                Got::Listed(_) => {
                    self.loading = false;
                    self.note = None;
                    if self.chosen.as_ref().is_some_and(|c| !self.spool.iter().any(|s| s.same(c))) { self.chosen = None; self.pages.clear(); }
                }
                // Update the row in place; reloading a long list would lose the user's position.
                Got::Acted(f, a) => {
                    let (verb, now) = match a { Action::Hold => ("Held", "*HELD"), Action::Release => ("Released", "*READY"), Action::Delete => ("Deleted", "") };
                    if a == Action::Delete { self.spool.retain(|s| !s.same(&f)); self.chosen = None; self.pages.clear(); }
                    else { for s in self.spool.iter_mut().chain(self.chosen.as_mut()).filter(|s| s.same(&f)) { s.status = now.into(); } }
                    self.stale = true;
                    self.note = Some(format!("{verb} {}", f.name));
                }
                Got::Changed(said, failed, moved) => {
                    self.sending = false;
                    if let Some((_, to)) = moved.filter(|m| m.0 == self.dir) { self.dir = to; }
                    // List the folder again, keeping what this has to say.
                    self.busy = true;
                    let _ = self.ask.send(if self.kind == Kind::Source { self.sources(self.dir.clone()) } else { Ask::Dir(self.dir.clone()) });
                    self.note = Some(said).filter(|s| !s.is_empty());
                    self.error = failed;
                }
                Got::Altered(f, c) => {
                    self.change = None;
                    for s in self.spool.iter_mut().chain(self.chosen.as_mut()).filter(|s| s.same(&f)) {
                        if let Some((l, q)) = &c.queue { (s.library, s.queue) = (l.clone(), q.clone()); }
                        if let Some(t) = &c.form { s.form = t.clone(); }
                    }
                    sort_spool(&mut self.spool, self.sort);
                    self.stale = true;
                    self.note = Some(match &c.queue { Some((l, q)) => format!("Moved {} to {l}/{q}", f.name), None => format!("Changed {}", f.name) });
                }
                Got::Messages(mut v, said) => {
                    if let Some(b) = &mut self.inbox {
                        let words: Vec<&str> = b.words.iter().map(String::as_str).collect();
                        // Those about this printer come first, each group newest first.
                        v.sort_by_key(|m| !m.about(&words));
                        (b.list, b.at, b.wrong, b.focus) = (Some(v), 0, None, true);
                        b.reply.clear();
                    }
                    self.note = said;
                }
                Got::Sources(d, v) => { self.arrived(&d); self.marked = None; self.path_edit = d.clone(); self.dir = d; self.items = v; self.sort_items(); }
                Got::Opened(d, text) => { self.opened(&d); self.editor = Some(Editor::new(*d, text)); if std::mem::take(&mut self.compile_next) { self.plan_compile(); } }
                Got::Stored(d) => if let Some(e) = &mut self.editor { e.stored(*d); self.note = Some(format!("Saved {}", e.title())); self.compile_saved(); },
                Got::Compiled(m, c) => self.compiled(m, c),
                Got::Exists(m, cl, o) => self.compile_exists(m, cl, o),
                Got::Conflict => if let Some(e) = &mut self.editor { e.conflict(); },
                Got::Batch(..) | Got::Printers(_) | Got::Printed(_) | Got::Picked(_) | Got::Progress(_) => {}
                Got::Pages(p, cut) => { self.pages = p; self.cut = cut; self.page = 0; self.look(); if self.inside_text().is_some() { self.seek(false); } }
                Got::Dir(d, mut v) => {
                    self.arrived(&d);
                    self.marked = None;
                    sort_entries(&mut v, self.sort);
                    self.path_edit = d.clone(); self.dir = d; self.entries = v; self.file = None; self.peek = None;
                    self.find_wanted();
                }
                Got::Peek(b, cut) => {
                    // Mostly-EBCDIC bytes are invalid UTF-8, so guess and let the user flip it.
                    self.as_ebcdic = std::str::from_utf8(&b).is_err_and(|e| e.error_len().is_some()) && b.iter().filter(|b| **b == 0x40).count() * 20 > b.len();
                    self.peek = Some((b, cut));
                    if let Some(f) = &self.file { let p = join(&self.dir, &f.name); self.saw_file(p); }
                }
                Got::Note(n) => self.note = Some(n),
                Got::Searching => {}
                Got::Untrusted(f, r) => self.untrusted = Some((f, r)),
                Got::Weaker(was, now) => self.weaker = Some((was, now)),
                Got::SignOnFailed(e) => { self.connected = false; self.wanted = None; self.sending = false; self.partial |= std::mem::take(&mut self.loading); if let Some(d) = &mut self.editor { d.failed(e.clone()); } self.error = Some(e); }
                Got::Reconnected => { if self.editor.is_none() { self.refresh(); } self.note = Some("Connected again".into()); }
                Got::Failed(e, lost) => {
                    self.compile_next = false;
                    self.sending = false;
                    self.wanted = None;
                    if std::mem::take(&mut self.loading) { self.partial = true; }
                    if let Some(d) = &mut self.editor { d.failed(e); continue; }
                    // An open dialog covers the usual place for errors.
                    if let Some(d) = &mut self.change { (d.wrong, d.focused) = (Some(e), false); } else if let Some(b) = &mut self.inbox { (b.wrong, b.focus) = (Some(e), true); } else { self.error = Some(e); self.lost = lost; }
                }
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui) -> Option<String> {
        if let Some((f, r)) = self.untrusted.clone() {
            let ok = trust(ui, self.system.title(), &f, &r);
            if let Some(f) = &ok { self.untrusted = None; self.system.pin = f.clone(); self.sign_on(); }
            return ok;
        }
        if let Some((was, now)) = self.weaker {
            if let Some(yes) = weaker(ui, self.system.title(), was, now) {
                self.weaker = None;
                if yes { self.system.level = Some(now); self.sign_on(); } else { self.gate.decline(); }
            }
            return None;
        }
        if !self.connected { self.login_form(ui); return None; }
        if self.editor.is_some() { self.editor_view(ui); return None; }
        match self.kind { Kind::Spool => self.spool_view(ui), Kind::Files => self.files_view(ui), Kind::Source => self.source_view(ui) }
        None
    }

    fn login_form(&mut self, ui: &mut Ui) {
        let why = match self.kind { Kind::Spool => "To see your SPOOL files", Kind::Files => "To browse the file system", Kind::Source => "To edit source members" };
        if self.gate.form(ui, &self.system, self.busy, self.error.as_deref(), why) { self.sign_on(); }
    }
    /// Open a member straight away.
    #[cfg(test)]
    pub fn edit(&mut self, path: &str) {
        let t = match self.kind { Kind::Source => { let v: Vec<&str> = path.split('/').collect(); Target::Member(members::Member { library: v[0].into(), file: v[1].into(), member: v[2].into(), kind: String::new() }) } _ => Target::File(path.into(), None) };
        self.send(Ask::Edit(t));
    }
    fn messages(&mut self, ui: &mut Ui) {
        let Some(e) = &self.error else { return };
        ui.add(Label::new(RichText::new(e).color(palette(ui.ctx()).bad)).wrap());
        if self.lost && !self.busy && ui.button("Reconnect").clicked() { self.send(Ask::Reconnect); }
    }
    fn retally(&mut self) -> bool {
        let stale = std::mem::take(&mut self.stale);
        if stale { self.tally = Tally::among(&self.spool, &self.search, |f| self.inside_hits(f) != Some(0)); self.inside_left(); }
        stale
    }

    /// What is happening now, for the app's status bar.
    pub fn status_left(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        if self.busy { theme::status_busy(ui); }
        if !self.connected { theme::status(ui, if self.busy { "Signing on" } else { "Not signed on" }, p.dim); return; }
        if let Some(e) = &self.editor { let (l, c) = e.place(); theme::status(ui, &format!("Line {l}, column {c}"), p.text); }
        else { match self.kind {
            Kind::Source => { theme::status(ui, &if self.busy && self.items.is_empty() { "Loading".into() } else { self.source_summary() }, p.text); }
            Kind::Spool => {
                self.retally();
                theme::status(ui, &summary(self.tally.shown, self.spool.len(), self.tally.pages, self.loading, self.partial), p.text);
                for (label, n) in &self.tally.by_status { theme::status(ui, &format!("{label} {}", commas(*n as u64)), p.dim); }
            }
            Kind::Files => { theme::status(ui, &folder_summary(&self.entries, self.busy), p.text); }
        } }
        if let Some(n) = &self.note { theme::status(ui, n, p.good).on_hover_text(n); }
    }
    /// Connection facts, laid out from the right edge.
    pub fn status_right(&mut self, ui: &mut Ui) {
        if !self.connected { return; }
        let p = palette(ui.ctx());
        if !self.version.is_empty() { theme::status(ui, &self.version, p.dim).on_hover_text("IBM i version"); }
        theme::status(ui, &self.gate.user.trim().to_uppercase(), p.dim).on_hover_text("Signed on as");
        theme::encryption(ui, self.system.tls);
    }

    fn spool_view(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        self.change_dialog(ui.ctx());
        self.inbox_dialog(ui.ctx());
        if self.chosen.is_some() { Panel::right(ui.scope_id().with("preview")).default_size(ui.available_width() * 0.52).frame(Frame::new().fill(p.side).inner_margin(16)).show(ui, |ui| self.spool_preview(ui)); }
        CentralPanel::default().frame(Frame::new().fill(p.bg).inner_margin(16)).show(ui, |ui| {
            ui.horizontal(|ui| {
                for (label, v) in [("Mine", "*CURRENT"), ("Everyone", "*ALL")] {
                    if ui.selectable_label(self.owner == v, label).clicked() && self.owner != v && (!self.busy || self.loading) {
                        self.owner = v.into();
                        self.chosen = None;
                        self.pages.clear();
                        self.refresh();
                    }
                }
                if self.loading { if icons::hinted(ui, true, Icon::Stop, "Stop", "Keep the files loaded so far").clicked() { self.stop_loading(); } }
                else if icons::button(ui, !self.busy, Icon::Refresh, "Refresh").clicked() { self.refresh(); }
                if icons::hinted(ui, !self.busy, Icon::Messages, "Messages", "Answer messages from printers and the system operator's queue").clicked() {
                    let mut q: Vec<String> = self.spool.iter().filter(|s| s.status == "*MESSAGE").map(|s| s.queue.clone()).collect();
                    q.sort();
                    q.dedup();
                    q.truncate(50);
                    self.open_inbox(q.clone(), q);
                }
            });
            self.messages(ui);
            self.retally();
            if self.search.show(ui, &self.tally) { self.stale = true; }
            self.retally();
            self.inside_row(ui);
            if self.retally() { ui.ctx().request_repaint(); }
            if !self.busy && !self.partial && self.error.is_none() && only_own(&self.owner, &self.gate.user, &self.spool) {
                theme::dim(ui, "The system returned only your own files. Seeing other people's may need more authority, such as *SPLCTL.");
            }
            ui.add_space(6.0);
            let wide = ui.available_width() > 640.0;
            let layout: &[f32] = if wide { &[0.2, 0.19, 0.14, 0.09, 0.17, 0.21] } else { &[0.32, 0.24, 0.14, 0.30] };
            let cells = |v: [&str; 6], state: Option<Color32>| -> Vec<(String, Option<Color32>)> {
                let all = v.map(|s| s.to_string());
                let pick: &[usize] = if wide { &[0, 1, 2, 3, 4, 5] } else { &[0, 2, 3, 5] };
                pick.iter().map(|&i| (all[i].clone(), if i == 2 { state } else { None })).collect()
            };
            let draw = |ui: &mut Ui, v: Vec<(String, Option<Color32>)>, sel: bool, head: bool| {
                let pages_at = if wide { 3 } else { 2 };
                let c: Vec<Col> = v.iter().zip(layout).enumerate().map(|(i, ((t, k), w))| Col { text: t, width: *w, color: *k, right: i == pages_at }).collect();
                row(ui, &c, sel, head)
            };
            let columns: &[usize] = if wide { &[0, 1, 2, 3, 4, 5] } else { &[0, 2, 3, 5] };
            let heads: Vec<Col> = columns.iter().zip(layout).map(|(&i, w)| Col { right: i == 3, ..col(SPOOL_HEADINGS[i], *w) }).collect();
            let at = columns.iter().position(|&i| i == self.sort.0).unwrap_or(usize::MAX);
            if let Some(i) = theme::headings(ui, &heads, (at, self.sort.1)) {
                self.sort = next_sort(self.sort, columns[i], matches!(columns[i], 3 | CREATED));
                sort_spool(&mut self.spool, self.sort);
                self.stale = true;
                self.retally();
            }
            let rows = std::mem::take(&mut self.tally.rows);
            if rows.is_empty() && !self.busy { ui.add_space(24.0); ui.vertical_centered(|ui| theme::dim(ui, if self.spool.is_empty() { "No SPOOL files here" } else { self.inside_none().unwrap_or("Nothing matches that search") })); }
            ui.spacing_mut().item_spacing.y = 0.0;
            let (mut open, mut fold) = (None, None);
            ScrollArea::vertical().auto_shrink(false).show_rows(ui, theme::ROW, rows.len(), |ui, range| for r in &rows[range] {
                let s = match r {
                    Row::File(i) => &self.spool[*i],
                    Row::Group { label, files, pages, open } => {
                        if theme::group(ui, label, &format!("{}, {}", count(*files as u64, "file"), count(*pages, "page")), *open).clicked() { fold = Some(label.clone()); }
                        continue;
                    }
                };
                let tint = match s.status.as_str() { "*READY" | "*PRINTING" | "*WRITING" => p.good, "*HELD" => p.accent, "*MESSAGE" => p.bad, _ => p.dim };
                let id = title(s);
                let sel = match &self.marked { Some(m) => *m == id, None => self.chosen.as_ref().is_some_and(|c| c.same(s)) };
                let r = draw(ui, cells([&s.name, &format!("{}/{}", s.user, s.job), &status_label(&s.status), &s.pages.to_string(), &format!("{}/{}", s.library, s.queue), &format!("{} {}", s.date, s.time.get(..5).unwrap_or(""))], Some(tint)), sel, false);
                if marks(&r) { self.marked = Some(id); }
                if theme::opens(&r) { open = Some(s.clone()); }
                if let Some(n) = self.inside_hits(s) { r.on_hover_text(if n == 1 { "1 match".into() } else { format!("{} matches", commas(n as u64)) }); }
            });
            self.tally.rows = rows;
            if let Some(l) = fold { self.search.fold(&l); self.stale = true; ui.ctx().request_repaint(); }
            if let Some(s) = open {
                if self.loading { self.note = Some("Press Stop, or wait, to open a file".into()); }
                else if !self.busy { if let Some(t) = self.inside_text() { let t = t.to_string(); self.find.look_for(t); } self.chosen = Some(s.clone()); self.pages.clear(); self.cut = false; self.print = None; self.confirm = false; self.send(Ask::Pages(s)); }
            }
        });
    }
    fn open_inbox(&mut self, queues: Vec<String>, words: Vec<String>) {
        self.send(Ask::Messages(queues.clone()));
        self.inbox = Some(Inbox { queues, words, list: None, at: 0, reply: String::new(), wrong: None, focus: false });
    }
    fn change_dialog(&mut self, ctx: &Context) {
        let Some(mut d) = self.change.take() else { return };
        let (mut go, mut close) = (false, false);
        let m = Modal::new(Id::unique("change-spool")).frame(theme::dialog(ctx)).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading(format!("Change {}", d.file.name));
            theme::dim(ui, "Anything left empty stays as it is.");
            ui.add_enabled_ui(!self.busy, |ui| {
                let r = theme::field(ui, "Output queue", &mut d.queue, &format!("{}/{}", d.file.library, d.file.queue), false);
                if !std::mem::replace(&mut d.focused, true) { r.request_focus(); }
                ui.columns(2, |c| {
                    theme::field(&mut c[0], "Form type", &mut d.form, &d.file.form, false);
                    theme::field(&mut c[1], "Copies", &mut d.copies, "1 to 255", false);
                });
                ui.checkbox(&mut d.next, "Print it next").on_hover_text("Moves it to the top of its output queue");
                if let Some(e) = &d.wrong { ui.add(Label::new(RichText::new(e).color(palette(ui.ctx()).bad)).wrap()); }
                ui.horizontal(|ui| {
                    let some = d.next || [&d.queue, &d.form, &d.copies].iter().any(|s| !s.trim().is_empty());
                    go = ui.add_enabled_ui(some, |ui| primary(ui, "Change")).inner.clicked() || (some && ui.input(|i| i.key_pressed(Key::Enter)));
                    close = ui.button("Cancel").clicked();
                });
            });
        });
        if go && !self.busy {
            let c = || -> Result<Change, String> {
                let copies = match d.copies.trim() { "" => None, s => Some(s.parse().map_err(|_| "Copies must be from 1 to 255".to_string())?) };
                let c = Change { queue: Change::parse_queue(&d.queue)?, copies, form: Change::parse_form(&d.form)?, next: d.next };
                c.command(&d.file).map(|_| c)
            };
            match c() { Ok(c) => { d.wrong = None; self.send(Ask::Change(d.file.clone(), c)); } Err(e) => (d.wrong, d.focused) = (Some(e), false) }
        }
        if !close && (self.busy || !m.should_close()) { self.change = Some(d); }
    }
    fn inbox_dialog(&mut self, ctx: &Context) {
        let Some(mut b) = self.inbox.take() else { return };
        let p = palette(ctx);
        let (mut go, mut close, mut again) = (false, false, false);
        let m = Modal::new(Id::unique("inbox")).frame(theme::dialog(ctx)).show(ctx, |ui| {
            ui.set_width(620.0);
            ui.horizontal(|ui| { ui.heading("Messages waiting for a reply"); if self.busy { ui.spinner(); } });
            match &b.list {
                None if b.wrong.is_none() => { theme::dim(ui, "Looking for messages"); }
                None => {}
                Some(v) if v.is_empty() => { theme::dim(ui, "Nothing is waiting for a reply here."); }
                Some(v) => {
                    let words: Vec<&str> = b.words.iter().map(String::as_str).collect();
                    ScrollArea::vertical().id_salt("inbox-list").max_height(190.0).show(ui, |ui| for (i, m) in v.iter().enumerate() {
                        let when = m.time.get(..16).unwrap_or(&m.time).to_string();
                        let r = row(ui, &[Col { color: Some(p.dim), ..col(&when, 0.22) }, Col { color: m.about(&words).then_some(p.accent), ..col(&m.text, 0.78) }], b.at == i, false).on_hover_text(&m.text);
                        if r.clicked() && b.at != i { b.at = i; b.reply.clear(); b.focus = true; }
                    });
                    if let Some(m) = v.get(b.at) {
                        ui.separator();
                        ui.add(Label::new(&m.text).wrap());
                        theme::dim(ui, format!("{} from {} by {}, on {}/{}", if m.id.is_empty() { "Message" } else { &m.id }, m.job, m.user, m.library, m.queue));
                        if !m.help.is_empty() { ScrollArea::vertical().id_salt("inbox-help").max_height(150.0).show(ui, |ui| ui.add(Label::new(RichText::new(&m.help).small()).wrap())); }
                        ui.add_enabled_ui(!self.busy, |ui| {
                            let r = theme::field(ui, "Reply", &mut b.reply, "Such as C, G or I", false);
                            if std::mem::take(&mut b.focus) { r.request_focus(); }
                            go = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        });
                    }
                }
            }
            if let Some(e) = &b.wrong { ui.add(Label::new(RichText::new(e).color(p.bad)).wrap()); }
            ui.horizontal(|ui| {
                if b.list.as_ref().is_some_and(|v| !v.is_empty()) { go |= ui.add_enabled_ui(!self.busy && !b.reply.trim().is_empty(), |ui| primary(ui, "Send reply")).inner.clicked(); }
                again = ui.add_enabled(!self.busy, Button::new("Look again")).clicked();
                close = ui.button("Close").clicked();
            });
        });
        if again { b.wrong = None; self.send(Ask::Messages(b.queues.clone())); }
        if go && !self.busy { if let Some(m) = b.list.as_ref().and_then(|v| v.get(b.at)).cloned() {
            match m.answer(&b.reply) { Ok(_) => { b.wrong = None; self.send(Ask::Answer(m, b.reply.clone(), b.queues.clone())); } Err(e) => (b.wrong, b.focus) = (Some(e), true) }
        } }
        if !close && !m.should_close() { self.inbox = Some(b); }
    }
    fn spool_preview(&mut self, ui: &mut Ui) {
        let Some(f) = self.chosen.clone() else { return };
        ui.horizontal(|ui| {
            ui.heading(&f.name);
            theme::dim(ui, format!("{}/{}/{}  #{}", f.job_number, f.user, f.job, f.number));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| if icons::button(ui, true, Icon::Close, "Close").clicked() { self.chosen = None; });
        });
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!self.busy, |ui| {
                let ready = !self.pages.is_empty();
                if ui.add_enabled(ready, Button::new("Save as PDF")).clicked() { self.save(&f, "pdf", &pdf::render(&title(&f), &self.pages, pdf::Paper::default())); }
                if ui.add_enabled(ready, Button::new("Save as text")).clicked() { self.save(&f, "txt", self.pages.join("\n\u{c}\n").as_bytes()); }
                if icons::button(ui, ready && !self.printing, Icon::Print, "Print").clicked() { self.open_print(ui.ctx()); }
                if f.status == "*HELD" { if icons::button(ui, true, Icon::Release, "Release").clicked() { self.send(Ask::Act(f.clone(), Action::Release)); } }
                else if icons::button(ui, true, Icon::Hold, "Hold").clicked() { self.send(Ask::Act(f.clone(), Action::Hold)); }
                if icons::hinted(ui, true, Icon::Change, "Change", "Output queue, copies, form type and order").clicked() {
                    self.change = Some(ChangeDialog { queue: String::new(), form: String::new(), copies: String::new(), next: false, focused: false, wrong: None, file: f.clone() });
                }
                if icons::button(ui, true, Icon::Delete, "Delete").clicked() { self.confirm = true; }
                if f.status == "*MESSAGE" && primary(ui, "Answer message").clicked() { self.open_inbox(vec![f.queue.clone()], vec![f.queue.clone(), f.name.clone()]); }
            });
        });
        if self.pages.len() > 1 {
            ui.horizontal(|ui| {
                if icons::button(ui, self.page > 0, Icon::Previous, "Previous").clicked() { self.page -= 1; }
                theme::dim(ui, format!("Page {} of {}", self.page + 1, self.pages.len()));
                if icons::button(ui, self.page + 1 < self.pages.len(), Icon::Next, "Next").clicked() { self.page += 1; }
            });
        }
        if self.cut { ui.colored_label(palette(ui.ctx()).bad, "This file is too big to load whole. Only its first pages are shown, and finding, saving or printing covers only those."); }
        if !self.pages.is_empty() { self.find_bar(ui); }
        self.print_dialog(ui.ctx(), &f);
        self.spool_page(ui);
        if self.confirm {
            let m = Modal::new(Id::unique("delete-spool")).frame(theme::dialog(ui.ctx())).show(ui.ctx(), |ui| {
                ui.set_width(380.0);
                ui.heading(format!("Delete {}?", f.name));
                theme::dim(ui, "This removes the SPOOL file from the system. It can't be undone.");
                ui.horizontal(|ui| {
                    if ui.add(Button::new(RichText::new("Delete SPOOL file").color(palette(ui.ctx()).bad))).clicked() { self.confirm = false; self.send(Ask::Act(f.clone(), Action::Delete)); }
                    if ui.button("Keep it").clicked() { self.confirm = false; }
                });
            });
            if m.should_close() { self.confirm = false; }
        }
    }

    fn save(&mut self, f: &Spooled, ext: &str, data: &[u8]) {
        let saved = create_new(downloads(&format!("{}-{}.{ext}", f.name, f.number))).and_then(|(p, mut w)| { std::io::Write::write_all(&mut w, data)?; Ok(p) });
        match saved { Ok(p) => { self.note = Some(format!("Saved to {}", p.display())); self.error = None; } Err(e) => { self.note = None; self.error = Some(format!("Couldn't save the file: {e}")); } }
    }

    fn open_print(&mut self, ctx: &Context) {
        // Every tab starts from the printer used last.
        let last = ctx.data(|d| d.get_temp::<String>(last_printer()));
        self.print = Some(PrintDialog { printers: None, printer: last, copies: 1, filter: String::new(), focused: false });
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || { let _ = tx.send(Got::Printers(printing::printers())); ctx.request_repaint(); });
    }
    fn print_dialog(&mut self, ctx: &Context, f: &Spooled) {
        let Some(mut d) = self.print.take() else { return };
        let (mut go, mut close) = (false, false);
        let m = Modal::new(Id::unique("print-spool")).frame(theme::dialog(ctx)).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading(format!("Print {}", f.name));
            theme::dim(ui, format!("{} on {} paper", count(self.pages.len() as u64, "page"), pdf::Paper::default().name()));
            ui.add_space(4.0);
            match &d.printers {
                None => { ui.horizontal(|ui| { ui.spinner(); theme::dim(ui, "Finding printers"); }); }
                Some(Err(e)) => { ui.colored_label(palette(ui.ctx()).bad, e); }
                Some(Ok(p)) if p.names.is_empty() => { theme::dim(ui, "No printers are set up on this computer."); }
                Some(Ok(p)) => {
                    let find = ui.add(TextEdit::singleline(&mut d.filter).hint_text("Find a printer").desired_width(f32::INFINITY).margin(vec2(10.0, 7.0)));
                    // Once only, when the box first appears, so focus can move on from it.
                    if !std::mem::replace(&mut d.focused, true) { find.request_focus(); }
                    let q = d.filter.trim().to_lowercase();
                    let names: Vec<&String> = p.names.iter().filter(|n| n.to_lowercase().contains(&q)).collect();
                    // A fixed height keeps the dialog still while the search narrows.
                    ScrollArea::vertical().max_height(220.0).auto_shrink(false).show(ui, |ui| {
                        if names.is_empty() { theme::dim(ui, "No printer matches that"); }
                        for n in names {
                        if ui.add(Button::selectable(d.printer.as_ref() == Some(n), n.as_str()).truncate()).clicked() { d.printer = Some(n.clone()); }
                        }
                    });
                    ui.horizontal(|ui| { let l = ui.label("Copies"); ui.add(DragValue::new(&mut d.copies).range(1..=99)).labelled_by(l.id); });
                    // Say it in words, since the choice may be scrolled or filtered out of view.
                    theme::dim(ui, d.printer.as_ref().map_or("Choose a printer".into(), |n| format!("Printing to {n}")));
                }
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let ready = matches!(d.printers, Some(Ok(_))) && d.printer.is_some() && !self.pages.is_empty();
                go = ui.add_enabled_ui(ready, |ui| primary(ui, "Print")).inner.clicked();
                close = ui.button("Cancel").clicked();
            });
        });
        if go { if let Some(printer) = d.printer {
            ctx.data_mut(|m| m.insert_temp(last_printer(), printer.clone()));
            self.printing = true;
            self.error = None;
            self.note = Some(format!("Sending {} to {printer}", f.name));
            let (tx, ctx, pages, title, name) = (self.tx.clone(), ctx.clone(), self.pages.clone(), title(f), f.name.clone());
            std::thread::spawn(move || {
                let paper = pdf::Paper::default();
                let r = printing::print(&printer, d.copies, &title, &pages, paper);
                let _ = tx.send(Got::Printed(r.map(|_| format!("Sent {name} to {printer}"))));
                ctx.request_repaint();
            });
        } } else if !close && !m.should_close() { self.print = Some(d); }
    }

    #[cfg(test)]
    pub fn renaming_to(&mut self) -> Option<&mut String> { match &mut self.task { Some(Task::Rename { name, .. }) => Some(name), _ => None } }
    #[cfg(test)]
    pub fn save_source(&mut self, name: &str, to: PathBuf) { if let Some((l, f)) = self.dir.split_once('/') { let m = members::Member { library: l.into(), file: f.into(), member: name.into(), kind: String::new() }; self.send(Ask::SaveSource(m, to)); } }
    #[cfg(test)]
    pub fn lists(&self, name: &str) -> bool { self.items.iter().any(|i| i.name == name) }
    #[cfg(test)]
    pub fn browse(&mut self, dir: &str) { self.send(Ask::Dir(dir.into())); }
    #[cfg(test)]
    pub fn holds(&self, name: &str) -> bool { self.entries.iter().any(|e| e.name == name) }
    fn files_view(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        if self.file.is_some() { Panel::right(ui.scope_id().with("file")).default_size(ui.available_width() * 0.46).frame(Frame::new().fill(p.side).inner_margin(16)).show(ui, |ui| self.file_preview(ui)); }
        let mut go = None;
        CentralPanel::default().frame(Frame::new().fill(p.bg).inner_margin(16)).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if icons::button(ui, !self.busy && self.dir != "/", Icon::Up, "Up").clicked() { go = Some(parent(&self.dir)); }
                let r = ui.add(TextEdit::singleline(&mut self.path_edit).hint_text("/path").desired_width(300.0).margin(vec2(10.0, 7.0)));
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) { go = Some(if self.path_edit.starts_with('/') { self.path_edit.trim().into() } else { format!("/{}", self.path_edit.trim()) }); }
                if icons::button(ui, !self.busy, Icon::Refresh, "Refresh").clicked() { go = Some(self.dir.clone()); }
                self.recent_button(ui);
                ui.add_space(8.0);
                if self.sending { if icons::hinted(ui, true, Icon::Stop, "Stop uploading", "Files already sent stay.").clicked() { self.stop.stop(); } }
                else if icons::hinted(ui, !self.busy && !self.picking, Icon::Upload, "Upload", "Choose files to send to this folder, or drop them here").clicked() { self.pick(ui.ctx()); }
                if icons::button(ui, !self.busy, Icon::NewFolder, "New folder").clicked() { self.task = Some(Task::NewFolder { name: String::new(), focused: false }); }
                if icons::button(ui, !self.busy, Icon::NewFile, "New file").clicked() { self.task = Some(Task::NewFile { name: String::new(), focused: false }); }
                if icons::hinted(ui, typable(&self.dir), Icon::Shell, "Open SSH here", "A new SSH tab that starts in this folder").clicked() { self.shell = Some(self.dir.clone()); }
                if self.dir != "/" {
                    let r = icons::button(ui, !self.busy, Icon::Folder, "This folder");
                    Popup::menu(&r).show(|ui| {
                        ui.set_min_width(170.0);
                        if ui.button("Rename…").clicked() { self.task = Some(renaming(&self.dir)); }
                        if ui.button("Delete…").clicked() { self.task = Some(Task::Remove { path: self.dir.clone(), folder: true, link: false }); }
                    });
                }
            });
            self.messages(ui);
            ui.add_space(6.0);
            if let Some(i) = theme::headings(ui, &[col("Name", 0.58), Col { right: true, ..col("Size", 0.18) }, Col { right: true, ..col("Modified (UTC)", 0.24) }], self.sort) {
                self.sort = next_sort(self.sort, i, i > 0);
                sort_entries(&mut self.entries, self.sort);
            }
            if self.entries.is_empty() && !self.busy { ui.add_space(24.0); ui.vertical_centered(|ui| theme::dim(ui, "This folder is empty")); }
            ui.spacing_mut().item_spacing.y = 0.0;
            let entries = self.entries.clone();
            ScrollArea::vertical().auto_shrink(false).show_rows(ui, theme::ROW, entries.len(), |ui, range| for e in &entries[range] {
                let name = if e.directory { format!("{}/", e.name) } else if e.link { format!("{} (link)", e.name) } else { e.name.clone() };
                let bytes = if e.directory { String::new() } else { size(e.size) };
                let when = day(e.modified);
                let r = row(ui, &[Col { color: e.directory.then_some(p.accent), ..col(&name, 0.58) }, Col { right: true, color: Some(p.dim), ..col(&bytes, 0.18) }, Col { right: true, color: Some(p.dim), ..col(&when, 0.24) }], match &self.marked { Some(m) => *m == e.name, None => self.file.as_ref() == Some(e) }, false);
                if marks(&r) { self.marked = Some(e.name.clone()); }
                if theme::opens(&r) && !self.busy {
                    let path = join(&self.dir, &e.name);
                    if e.directory { go = Some(path); } else { self.preview(e.clone()); }
                }
                r.context_menu(|ui| {
                    ui.set_min_width(170.0);
                    let path = join(&self.dir, &e.name);
                    ui.add_enabled_ui(!self.busy, |ui| {
                        if e.directory && ui.button("Open").clicked() { go = Some(path.clone()); }
                        if !e.directory && ui.button("Edit").clicked() { self.send(Ask::Edit(Target::File(path.clone(), listed(e)))); }
                        if !e.directory && ui.button("Download").clicked() { self.send(Ask::Download(path.clone(), listed(e), downloads(&e.name))); }
                        if ui.button("Rename…").clicked() { self.task = Some(renaming(&path)); }
                        if ui.button("Delete…").clicked() { self.task = Some(Task::Remove { path: path.clone(), folder: e.directory && !e.link, link: e.link }); }
                    });
                    if e.directory && ui.add_enabled(typable(&path), Button::new("Open SSH here")).clicked() { self.shell = Some(path.clone()); }
                    if ui.button("Copy path").clicked() { ui.ctx().copy_text(path); }
                });
            });
        });
        let dropped: Vec<PathBuf> = ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if !dropped.is_empty() && !self.busy && self.task.is_none() { self.consider(dropped); }
        if ui.input(|i| !i.raw.hovered_files.is_empty()) {
            let r = ui.max_rect().shrink(8.0);
            ui.painter().rect(r, 10, p.accent.gamma_multiply(0.12), Stroke::new(2.0, p.accent), StrokeKind::Inside);
            ui.painter().text(r.center(), Align2::CENTER_CENTER, format!("Drop to upload to {}", self.dir), FontId::proportional(18.0), p.text);
        }
        self.file_dialog(ui.ctx());
        if let Some(d) = go.filter(|_| !self.busy) { self.send(Ask::Dir(d)); }
    }
    /// Ask the desktop for files, without holding up the window.
    fn pick(&mut self, ctx: &Context) {
        self.picking = true;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let v = rfd::FileDialog::new().set_title("Upload").pick_files().unwrap_or_default();
            let _ = tx.send(Got::Picked(v));
            ctx.request_repaint();
        });
    }
    /// Upload these to the folder on screen, asking first if any would replace a file.
    fn consider(&mut self, files: Vec<PathBuf>) {
        if files.is_empty() || self.busy { return; }
        let (mut there, mut folders) = (vec![], vec![]);
        for f in &files {
            let n = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
            match self.entries.iter().find(|e| e.name.to_lowercase() == n.to_lowercase()) { Some(e) if e.directory => folders.push(n), Some(_) => there.push(n), None => {} }
        }
        if let Some(n) = folders.first() { self.error = Some(format!("There's already a folder named {n} here, so that file can't be uploaded.")); return; }
        if there.is_empty() { self.upload(files, &[]); } else { self.task = Some(Task::Replace { files, there }); }
    }
    fn upload(&mut self, files: Vec<PathBuf>, replace: &[String]) {
        let list = files.into_iter().map(|from| {
            let n = from.file_name().unwrap_or_default().to_string_lossy().into_owned();
            Sending { to: join(&self.dir, &n), replace: replace.contains(&n), from }
        }).collect();
        self.stop.flag.store(false, Ordering::SeqCst);
        self.sending = true;
        self.send(Ask::Upload(list));
    }
    fn file_dialog(&mut self, ctx: &Context) {
        let Some(mut t) = self.task.take() else { return };
        let bad = palette(ctx).bad;
        let (mut go, mut close) = (false, false);
        let m = Modal::new(Id::unique("file-task")).frame(theme::dialog(ctx)).show(ctx, |ui| {
            ui.set_width(400.0);
            let mut named = |ui: &mut Ui, name: &mut String, focused: &mut bool, old: &str, verb: &str, check: &dyn Fn(&str) -> Option<String>, more: &mut dyn FnMut(&mut Ui)| {
                let r = theme::field(ui, "Name", name, "", false);
                if !std::mem::replace(focused, true) { r.request_focus(); }
                more(ui);
                let why = Some(name.trim()).filter(|n| !n.is_empty()).and_then(check);
                if let Some(w) = &why { ui.colored_label(bad, w); }
                let ready = why.is_none() && !name.trim().is_empty() && name.trim() != old;
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                ui.add_space(4.0);
                ui.horizontal(|ui| { go = (ui.add_enabled_ui(ready, |ui| primary(ui, verb)).inner.clicked() || enter) && ready; close = ui.button("Cancel").clicked(); });
            };
            let file = |n: &str| bad_name(n).map(String::from);
            let source = |n: &str, what: &str| members::bad_name(n, what).or_else(|| self.items.iter().any(|i| i.name.eq_ignore_ascii_case(n)).then(|| format!("{} is already here", n.to_uppercase())));
            match &mut t {
                Task::NewFolder { name, focused } => { ui.heading("New folder"); theme::dim(ui, format!("In {}", self.dir)); named(ui, name, focused, "", "Create", &file, &mut |_| {}); }
                Task::NewFile { name, focused } => { ui.heading("New file"); theme::dim(ui, format!("In {}, as UTF-8 text", self.dir)); named(ui, name, focused, "", "Create", &file, &mut |_| {}); }
                Task::NewSource { name, focused, width, about } => {
                    ui.heading("New source file");
                    theme::dim(ui, format!("In {}", self.dir));
                    named(ui, name, focused, "", "Create", &|n| source(n, "source file name"), &mut |ui| { ui.horizontal(|ui| { let l = ui.label("Longest line"); ui.add(DragValue::new(width).range(80..=240).suffix(" characters")).labelled_by(l.id); }); theme::field(ui, "Text", about, "Optional, up to 50 characters", false); });
                }
                Task::NewMember { name, focused, kind, about } => {
                    ui.heading("New member");
                    theme::dim(ui, format!("In {}", self.dir));
                    named(ui, name, focused, "", "Create", &|n| source(n, "member name"), &mut |ui| { theme::field(ui, "Type", kind, "Such as RPGLE or CLLE", false); theme::field(ui, "Text", about, "Optional, up to 50 characters", false); });
                }
                Task::Describe { name, focused, was, kind, about } => {
                    ui.heading(format!("Change {name}"));
                    theme::dim(ui, format!("In {}", self.dir));
                    let r = theme::field(ui, "Text", about, "Up to 50 characters", false);
                    if !std::mem::replace(focused, true) { r.request_focus(); }
                    let mut enter = r.lost_focus();
                    if self.dir.contains('/') { enter |= theme::field(ui, "Type", kind, "Such as RPGLE or CLLE", false).lost_focus(); }
                    let long = about.trim().chars().count() > 50;
                    let why = if long { Some("The text can have up to 50 characters".into()) } else if kind.trim().is_empty() || kind == was { None } else { members::bad_name(kind, "source type") };
                    if let Some(w) = &why { ui.colored_label(bad, w); }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| { go = (ui.add_enabled_ui(why.is_none(), |ui| primary(ui, "Change")).inner.clicked() || enter && ui.input(|i| i.key_pressed(Key::Enter))) && why.is_none(); close = ui.button("Cancel").clicked(); });
                }
                Task::Rename { from, name, focused } => { ui.heading(format!("Rename {}", leaf(from))); let old = leaf(from).to_string(); let what = if self.dir.contains('/') { "member name" } else { "source file name" }; named(ui, name, focused, &old, "Rename", &|n| if self.kind != Kind::Source { file(n) } else if n == old { None } else { source(n, what) }, &mut |_| {}); }
                Task::Remove { path, folder, .. } if self.kind == Kind::Source => {
                    ui.heading(format!("Delete {}?", leaf(path)));
                    theme::dim(ui, if *folder { "This removes the source file from the system, if it has no members. It can't be undone." } else { "This removes the member and its source from the system. It can't be undone." });
                    ui.add(Label::new(RichText::new(path.as_str()).monospace()).wrap());
                    ui.horizontal(|ui| { go = ui.add(Button::new(RichText::new(if *folder { "Delete source file" } else { "Delete member" }).color(bad))).clicked(); close = ui.button("Keep it").clicked(); });
                }
                Task::Remove { path, folder, link } => {
                    ui.heading(format!("Delete {}?", leaf(path)));
                    theme::dim(ui, if *link { "This removes the link, not what it points to. It can't be undone." } else if *folder { "This removes the folder from the system, if it's empty. It can't be undone." } else { "This removes the file from the system. It can't be undone." });
                    ui.add(Label::new(RichText::new(path.as_str()).monospace()).wrap());
                    ui.horizontal(|ui| { go = ui.add(Button::new(RichText::new(if *folder { "Delete folder" } else if *link { "Delete link" } else { "Delete file" }).color(bad))).clicked(); close = ui.button("Keep it").clicked(); });
                }
                Task::Replace { files, there } => {
                    ui.heading(if there.len() == 1 { format!("Replace {}?", there[0]) } else { format!("Replace {}?", count(there.len() as u64, "file")) });
                    theme::dim(ui, format!("{} already in {}. What's there now will be lost.", if there.len() == 1 { "It's" } else { "They're" }, self.dir));
                    if there.len() > 1 { ScrollArea::vertical().max_height(180.0).show(ui, |ui| for n in there.iter() { ui.label(n.as_str()); }); }
                    let rest = files.len() - there.len();
                    if rest > 0 { theme::dim(ui, format!("{} new here and will be uploaded too.", if rest == 1 { "1 other file is".into() } else { format!("{rest} other files are") })); }
                    ui.horizontal(|ui| { go = ui.add(Button::new(RichText::new("Replace").color(bad))).clicked(); close = ui.button("Cancel").clicked(); });
                }
            }
        });
        if !go { if !close && !m.should_close() { self.task = Some(t); } return; }
        match t {
            Task::NewFolder { name, .. } => self.send(Ask::MakeFolder(join(&self.dir, name.trim()))),
            Task::NewFile { name, .. } => self.send(Ask::MakeFile(join(&self.dir, name.trim()))),
            Task::NewSource { name, width, about, .. } => self.send(Ask::MakeSource(self.dir.clone(), name.trim().to_uppercase(), width, about)),
            Task::Describe { name, was, kind, about, .. } => self.send(Ask::Describe(self.dir.clone(), name, (kind != was).then_some(kind), about)),
            Task::NewMember { name, kind, about, .. } => if let Some((l, f)) = self.dir.split_once('/') { let m = members::Member { library: l.into(), file: f.into(), member: name.trim().to_uppercase(), kind: kind.clone() }; self.send(Ask::MakeMember(m, kind, about)); },
            Task::Rename { from, name, .. } if self.kind == Kind::Source => self.send(Ask::RenameSource(self.dir.clone(), leaf(&from).into(), name.trim().to_uppercase())),
            Task::Remove { path, .. } if self.kind == Kind::Source => self.send(Ask::RemoveSource(self.dir.clone(), leaf(&path).into())),
            Task::Rename { from, name, .. } => { let to = join(&parent(&from), name.trim()); self.send(Ask::Rename(from, to)); }
            Task::Remove { path, folder, .. } => self.send(Ask::Remove(path, folder)),
            Task::Replace { files, there } => self.upload(files, &there),
        }
    }
    fn file_preview(&mut self, ui: &mut Ui) {
        let Some(e) = self.file.clone() else { return };
        ui.horizontal(|ui| {
            ui.heading(&e.name);
            theme::dim(ui, size(e.size));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| if icons::button(ui, true, Icon::Close, "Close").clicked() { self.file = None; });
        });
        ui.horizontal(|ui| {
            if icons::button(ui, !self.busy, Icon::Edit, "Edit").clicked() { self.send(Ask::Edit(Target::File(join(&self.dir, &e.name), listed(&e)))); }
            if icons::button(ui, !self.busy, Icon::Download, "Download").clicked() { self.send(Ask::Download(join(&self.dir, &e.name), listed(&e), downloads(&e.name))); }
            if icons::button(ui, !self.busy, Icon::Rename, "Rename").clicked() { self.task = Some(renaming(&join(&self.dir, &e.name))); }
            if icons::button(ui, !self.busy, Icon::Delete, "Delete").clicked() { self.task = Some(Task::Remove { path: join(&self.dir, &e.name), folder: false, link: e.link }); }
            ui.checkbox(&mut self.as_ebcdic, "Read as EBCDIC");
        });
        if let Some((b, cut)) = &self.peek {
            if *cut { theme::dim(ui, "Showing the first 256 KB"); }
            let text = if self.as_ebcdic { ebcdic::decode(b).replace(['\u{85}', '\r'], "\n") } else { String::from_utf8_lossy(b).into_owned() };
            code(ui, &text, &[], false);
        }
    }
}
fn renaming(path: &str) -> Task { Task::Rename { from: path.into(), name: leaf(path).into(), focused: false } }
fn leaf(p: &str) -> &str { p.rsplit('/').next().unwrap_or(p) }
fn join(d: &str, n: &str) -> String { format!("{}/{n}", d.trim_end_matches('/')) }
fn parent(d: &str) -> String { match d.trim_end_matches('/').rsplit_once('/') { Some((p, _)) if !p.is_empty() => p.into(), _ => "/".into() } }

/// Text to mark in one line, more strongly if it's the match gone to.
struct Mark { line: usize, at: std::ops::Range<usize>, now: bool }
/// Read-only text, drawing only the visible lines. Marks are in order; `jump` scrolls to the current one.
fn code(ui: &mut Ui, text: &str, marks: &[Mark], jump: bool) {
    let p = palette(ui.ctx());
    Frame::new().fill(p.screen).corner_radius(6).stroke(Stroke::new(1.0, p.line)).inner_margin(14).show(ui, |ui| {
        let lines: Vec<&str> = text.lines().collect();
        ui.spacing_mut().item_spacing.y = 2.0;
        // Shrink wide reports to fit, down to a readable minimum, then scroll.
        let widest = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0).max(1) as f32;
        let probe = ui.fonts_mut(|f| f.glyph_width(&FontId::monospace(100.0), '0')) / 100.0;
        let font = FontId::monospace(((ui.available_width() - 14.0) / widest / probe).clamp(9.0, 13.0));
        let h = ui.fonts_mut(|f| f.row_height(&font));
        let mut area = ScrollArea::both().auto_shrink(false);
        if let Some(m) = marks.iter().find(|m| m.now && jump) {
            let (room, wide) = (ui.available_size(), probe * font.size);
            let x = lines[m.line][..m.at.start].chars().count() as f32 * wide;
            let past = |at: f32, all: f32, room: f32| (at - room / 2.0).clamp(0.0, (all - room).max(0.0));
            area = area.scroll_offset(vec2(past(x, widest * wide, room.x), past(m.line as f32 * (h + 2.0), lines.len() as f32 * (h + 2.0), room.y)));
        }
        area.show_rows(ui, h, lines.len(), |ui, r| for (n, l) in lines[r.clone()].iter().enumerate().map(|(i, l)| (i + r.start, l)) {
            let plain = TextFormat::simple(font.clone(), p.text);
            let mut job = text::LayoutJob::default();
            let mut from = 0;
            for m in marks[marks.partition_point(|m| m.line < n)..].iter().take_while(|m| m.line == n) {
                job.append(&l[from..m.at.start], 0.0, plain.clone());
                job.append(&l[m.at.clone()], 0.0, TextFormat { background: p.accent.gamma_multiply(if m.now { 0.6 } else { 0.25 }), ..plain.clone() });
                from = m.at.end;
            }
            job.append(if l.is_empty() { " " } else { &l[from..] }, 0.0, plain);
            ui.add(Label::new(job).extend());
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explains_when_everyone_is_just_you() {
        let f = |u: &str| { let mut s = Spooled::default(); s.user = u.into(); s };
        assert!(only_own("*ALL", "jim", &[f("JIM")]));
        assert!(!only_own("*ALL", "jim", &[f("JIM"), f("PAT")]));
        assert!(!only_own("*CURRENT", "jim", &[f("JIM")]) && !only_own("*ALL", "jim", &[]));
    }
    #[test]
    fn sorting() {
        let f = |n: &str, pages, date: &str| { let mut s = Spooled::default(); (s.name, s.pages, s.date) = (n.into(), pages, date.into()); s };
        let mut v = [f("B", 9, "1"), f("A", 10, "2"), f("B", 2, "3")];
        let names = |v: &[Spooled]| v.iter().map(|s| format!("{}{}", s.name, s.pages)).collect::<Vec<_>>().join(" ");
        sort_spool(&mut v, (3, true));
        assert_eq!(names(&v), "A10 B9 B2");
        sort_spool(&mut v, (0, false));
        assert_eq!(names(&v), "A10 B2 B9");
        sort_spool(&mut v, (0, true));
        assert_eq!(names(&v), "B2 B9 A10");
        let e = |n: &str, directory, size| Entry { name: n.into(), directory, link: false, size, modified: 0 };
        let mut v = [e("a", false, 1), e("Z", true, 0), e("b", false, 5), e("d", true, 0)];
        let names = |v: &[Entry]| v.iter().map(|e| e.name.clone()).collect::<String>();
        sort_entries(&mut v, (1, true));
        assert_eq!(names(&v), "dZba");
        sort_entries(&mut v, (0, true));
        assert_eq!(names(&v), "Zdba");
        assert_eq!((next_sort((0, false), 0, false), next_sort((0, true), 3, true)), ((0, true), (3, true)));
    }
    #[test]
    fn summaries() {
        assert_eq!((commas(7).as_str(), commas(123).as_str(), commas(1240).as_str(), commas(1234567).as_str()), ("7", "123", "1,240", "1,234,567"));
        assert_eq!(summary(1, 1, 1, false, false), "1 file, 1 page");
        assert_eq!(summary(37, 1240, 412, false, false), "37 of 1,240 files, 412 pages");
        assert_eq!(summary(640, 640, 9, true, false), "Loading, 640 files so far");
        assert_eq!(summary(2, 2, 9, false, true), "Incomplete list: 2 files, 9 pages");
        let e = |directory, size| Entry { name: "x".into(), directory, link: false, size, modified: 0 };
        assert_eq!(folder_summary(&[e(true, 9), e(false, 2048)], false), "1 folder, 1 file, 2.0 KB");
        assert_eq!((status_label("*MESSAGE").as_str(), status_label("*PRINTING").as_str()), ("Needs reply", "Printing"));
    }
    #[test]
    fn paths_dates_and_names() {
        assert!(bad_name("a b.txt").is_none() && bad_name("a/b").is_some() && bad_name("..").is_some() && bad_name(&"x".repeat(256)).is_some());
        assert_eq!((encoding("caf\u{e9}".as_bytes()), encoding(&[b'a', 0xC3]), encoding(b"caf\xe9 x"), encoding(b"PK\0\0")), (1208, 1208, 1252, 1252));
        assert_eq!((parent("/home/a"), parent("/home"), parent("/")), ("/home".into(), "/".into(), "/".into()));
        assert_eq!((join("/", "x"), day(951_782_400), day(1_798_416_000)), ("/x".into(), "2000-02-29".into(), "2026-12-28".into()));
        assert!(downloads("../../etc/passwd").ends_with(".._.._etc_passwd"));
        assert!(downloads("..").ends_with("download"));
    }
}
