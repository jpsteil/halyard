//! SQL tab: an editor above, results below. One worker thread per tab keeps
//! one database connection, so SET options and QTEMP last between statements.
use super::{icons::{self, Icon, Style}, typing::{self, byte_at, char_at}};
use crate::lines::Remark;
use super::grid::Grid;
use super::hosts::{commas, count, create_new, downloads};
use super::schema::{self, Browser, Pick, What};
use super::signon::{Gate, Grant};
use super::terminal::{trust, weaker};
use super::theme::{self, col, medium, palette, primary, Col, Palette};
use crate::config::{self, System};
use crate::edit;
use crate::export::Format;
use crate::history::{Entry, Log, Saved};
use crate::host::database::{known_ccsid, Canceller, Database, Failure, Outcome, Value};
use crate::host::Login;
use crate::net::Error;
use crate::sql::{self, Token};
use crate::system::now;
use eframe::egui::{text::{CCursor, CCursorRange, LayoutJob}, *};
use std::collections::BTreeMap;
use std::net::{Shutdown, TcpStream};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Shortcuts use Cmd here, and Cmd+F5 belongs to VoiceOver.
const MAC: bool = cfg!(target_os = "macos");

/// The most rows loaded by "Show all", and by each statement of a script.
const ALL_ROWS: usize = 100_000;
const SCRIPT_ROWS: usize = 10_000;

enum Ask { Connect(Login, Arc<Grant>), Run { run: u64, sql: String, skip: usize, rows: usize, count: bool }, Script { run: u64, list: Vec<String> }, Details { id: u64, sql: String }, Browse(What), Edit { run: u64, check: String, update: String }, Auto(bool), End { run: u64, commit: bool }, Reconnect }
struct Ran { sql: String, result: Result<Vec<Outcome>, Fault>, exec: f64, fetch: f64 }
enum Got { Connected(String), Ran(u64, Ran), Total(u64, Result<u64, String>), Finished(u64, f64), CancelSent, Details(u64, Details), Browsed(What, Result<Vec<Vec<String>>, String>), Edited(u64, Ran), Saved(Result<String, String>), Untrusted(String, String), Weaker(u8, u8), SignOnFailed(String),
    /// The mode now in force, and why it isn't the one asked for.
    Auto(bool, Option<String>), Pending(bool), Ended(u64, bool, Ran), /// Waiting changes are gone, or may be.
    Undone(&'static str), Reconnected(Option<String>) }
const LOST: &str = "The connection ended while changes were waiting to be committed. The system undoes such changes. Check the data, then run them again if you still need them.";
const UNSURE: &str = "The connection was lost during the commit, so Halyard can't tell whether the changes were kept. Check the data before running anything again.";
const FORCED: &str = "The system rolled back this tab's uncommitted changes itself, usually because of a conflict with other work. Run them again if you still need them.";
/// Uncommitted changes older than this are pointed out, as they hold locks.
const LONG: Duration = Duration::from_secs(300);
#[derive(Clone, Default)]
struct Fault { text: String, help: String, cancelled: bool, /// There's no connection any more.
    lost: bool }
/// Catalog facts about the tables in a query.
#[derive(Clone, Default)]
struct Details { /// Upper-case column name to the tables that have it.
    owners: BTreeMap<String, String>, indexes: Vec<(String, Result<Vec<Index>, String>)> }
#[derive(Clone)]
struct Index { name: String, kind: &'static str, columns: Vec<String> }

#[derive(Default)]
struct Link { canceller: Mutex<Option<(Canceller, Arc<Grant>)>>, sock: Mutex<Option<TcpStream>>, /// The run that was asked to stop.
    stopped: AtomicU64 }
fn hold<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }
impl Link {
    /// Ask the system to end the statement; if it can't, drop the connection.
    fn stop(self: &Arc<Self>, run: u64, done: impl FnOnce() + Send + 'static) {
        self.stopped.store(run, Ordering::SeqCst);
        let me = self.clone();
        std::thread::spawn(move || {
            let c = hold(&me.canceller).clone();
            if !c.is_some_and(|(c, g)| g.using(|| c.cancel()).is_ok()) { if let Some(s) = hold(&me.sock).as_ref() { let _ = s.shutdown(Shutdown::Both); } }
            done();
        });
    }
}

struct Worker { link: Arc<Link>, tx: Sender<Got>, ctx: Context, login: Option<(Login, Arc<Grant>, u8)>, db: Option<Database>, auto: bool, /// Changes are waiting for a commit.
    pending: bool, /// This connection has options or tables of its own, and those of the last one are gone.
    own: bool, gone: bool }
impl Worker {
    fn say(&self, g: Got) { let _ = self.tx.send(g); self.ctx.request_repaint(); }
    fn stopped(&self, run: u64) -> bool { self.link.stopped.load(Ordering::SeqCst) == run }
    fn db(&mut self) -> Result<&mut Database, Error> {
        if self.db.is_none() {
            let (l, g, n) = self.login.as_ref().ok_or(Error::Host("Sign on first".into()))?;
            let mut d = g.using(|| Database::connect(l, *n))?;
            if !self.auto { d.auto_commit(false).map_err(|e| match e { Failure::Link(e) => e, Failure::Sql(e) => Error::Host(e.to_string()) })?; }
            *hold(&self.link.canceller) = d.canceller().map(|c| (c, g.clone()));
            *hold(&self.link.sock) = d.socket().ok();
            (self.db, self.own) = (Some(d), false);
        }
        Ok(self.db.as_mut().unwrap())
    }
    fn run(&mut self, text: &str, skip: usize, rows: usize, page: bool) -> Result<Vec<Outcome>, Failure> {
        if let Some(commit) = sql::ending(text).filter(|_| !self.auto) {
            // Without a connection nothing can be waiting.
            if let Some(d) = &mut self.db { d.end(commit)?; }
            return Ok(vec![Outcome::Done]);
        }
        let kind = sql::kind(text);
        let d = self.db()?;
        // Limiting the query itself lets the system stop early and pick a quicker plan.
        if let Some(p) = sql::page(text, skip, rows + 1).filter(|_| page) {
            match d.run(&p, kind, 0, rows) {
                // The limit didn't suit this query, so run it as written.
                Err(Failure::Sql(e)) if matches!(e.code, -104 | -199 | -29) => {}
                r => return r,
            }
        }
        d.run(text, kind, skip, rows)
    }
    fn wait(&mut self, pending: bool) { if self.pending != pending { self.pending = pending; self.say(Got::Pending(pending)); } }
    /// Keep track of whether anything is waiting to be committed.
    fn follow(&mut self, text: &str, r: &Result<Vec<Outcome>, Failure>) {
        if self.auto { return; }
        let ending = sql::ending(text);
        let gone = match r {
            Ok(_) if ending.is_some() => { self.wait(false); return; }
            Ok(v) => { if sql::may_change(text) && !v.iter().all(|o| matches!(o, Outcome::Changed(0))) { self.wait(true); } return; }
            Err(Failure::Link(_)) => if ending == Some(true) { UNSURE } else { LOST },
            // Class 40 means the whole transaction was rolled back.
            Err(Failure::Sql(e)) if e.state.starts_with("40") => FORCED,
            Err(Failure::Sql(_)) => { if sql::many_steps(text) { self.wait(true); } return; }
        };
        if self.pending { self.wait(false); self.say(Got::Undone(gone)); }
    }
    /// The connection is gone. Whoever uses the next one should know what isn't in it.
    fn drop_db(&mut self) { self.db = None; self.gone |= std::mem::take(&mut self.own); }
    /// Let go of a connection that the system closed since it was last used. If that takes more
    /// with it than the connection, the statement isn't run, and this says why.
    fn renew(&mut self, user: bool) -> Option<Fault> {
        let mut undone = false;
        if self.db.as_mut().is_some_and(Database::ended) {
            self.drop_db();
            undone = std::mem::take(&mut self.pending);
            if undone { self.say(Got::Pending(false)); self.say(Got::Undone(LOST)); }
        }
        if !undone && !(user && self.gone) { return None; }
        let help = if self.gone { "A new one doesn't have the SET options, QTEMP tables and such from this one. Set those again if you need them, then run this again." } else { "Run it again to use a new one." };
        if user { self.gone = false; }
        Some(Fault { text: "The system closed the connection, so this wasn't run.".into(), help: help.into(), lost: true, ..Default::default() })
    }
    fn set_auto(&mut self, on: bool) -> Result<(), Failure> {
        if self.auto == on { return Ok(()); }
        if let Some(d) = &mut self.db {
            // Nothing is known to be waiting, but a function may have changed something.
            if on { d.end(true)?; }
            d.auto_commit(on)?;
        }
        self.auto = on;
        Ok(())
    }
    fn timed(&mut self, run: u64, text: String, skip: usize, rows: usize, page: bool) -> Ran {
        // Stopped before it began, so the connection and any waiting changes are fine.
        if self.stopped(run) { return Ran { sql: text, result: Err(Fault { text: "Cancelled".into(), cancelled: true, ..Default::default() }), exec: 0.0, fetch: 0.0 }; }
        let user = run != u64::MAX;
        if let Some(f) = self.renew(user) { return Ran { sql: text, result: Err(f), exec: 0.0, fetch: 0.0 }; }
        let start = Instant::now();
        let fresh = self.db.is_none();
        let r = self.run(&text, skip, rows, page);
        self.own |= self.db.is_some() && user && sql::stays(&text);
        self.follow(&text, &r);
        let manual = !self.auto;
        let took = self.db.as_ref().map(|d| d.took).filter(|_| r.is_ok());
        let (exec, fetch) = took.map_or((start.elapsed().as_secs_f64(), 0.0), |t| (t.0.as_secs_f64(), t.1.as_secs_f64()));
        let result = r.map_err(|e| {
            let lost = matches!(e, Failure::Link(_));
            if lost { self.drop_db(); if user { self.gone = false; } }
            if let Failure::Link(Error::Refused(e)) = &e { self.say(Got::SignOnFailed(e.clone())); }
            if self.stopped(run) { return Fault { text: "Cancelled".into(), help: if lost { "The connection was closed to stop it. The next statement opens a new one.".into() } else { String::new() }, cancelled: true, lost: false }; }
            match e {
                Failure::Sql(s) if manual && s.code == -7008 => Fault { text: s.to_string(), help: format!("This usually means the table isn't journaled, so the system can't hold changes to it for Commit or Roll back. To change it anyway, turn Auto-commit on; changes then take effect at once and can't be undone.\n\n{}", s.help), ..Default::default() },
                Failure::Sql(s) => Fault { text: s.to_string(), help: if s.id.is_empty() { s.help } else { format!("{}: {}", s.id, s.help) }, ..Default::default() },
                Failure::Link(e) if fresh && self.db.is_none() => Fault { text: format!("Couldn't reach the database server. {e}"), lost: true, ..Default::default() },
                Failure::Link(e) if manual => Fault { text: format!("The connection was lost. {e}"), help: "The system undoes changes that weren't committed. The next statement opens a new connection, without QTEMP objects or SET options from this one.".into(), cancelled: false, lost: true },
                Failure::Link(e) => Fault { text: format!("The connection was lost. {e}"), help: "If this statement changes data, check whether it finished before running it again. The next statement opens a new connection, without QTEMP objects or SET options from this one.".into(), cancelled: false, lost: true },
            }
        });
        Ran { sql: text, result, exec, fetch }
    }
    fn handle(&mut self, a: Ask) {
        let start = Instant::now();
        match a {
            Ask::Connect(l, g) => {
                (self.login, self.db, self.own, self.gone) = (None, None, false, false);
                let go = |w: &mut Worker| -> Result<String, Error> { let i = g.sign_on(&l)?; w.login = Some((l, g, i.password_level)); w.db()?; Ok(i.version) };
                let r = go(self);
                self.say(match r { Ok(v) => Got::Connected(v), Err(Error::Untrusted { fingerprint, reason }) => Got::Untrusted(fingerprint, reason), Err(Error::Weaker { was, now }) => Got::Weaker(was, now), Err(e) => Got::SignOnFailed(e.to_string()) });
            }
            Ask::Run { run, sql, skip, rows, count } => {
                let r = self.timed(run, sql.clone(), skip, rows, true);
                let more = matches!(r.result.as_deref(), Ok([Outcome::Rows(r)]) if !r.complete);
                self.say(Got::Ran(run, r));
                // Rows are on screen before the count starts.
                if let Some(q) = sql::count(&sql).filter(|_| more && count && !self.stopped(run)) {
                    let own = self.own;
                    let n = self.timed(run, q, 0, 1, false).result.map_err(|e| e.text).and_then(|v| match &v[..] {
                        [Outcome::Rows(r)] => r.rows.first().and_then(|r| r.first()).and_then(|v| v.show().parse().ok()).ok_or("The count wasn't a number".to_string()),
                        _ => Err("The system returned no count".into()),
                    });
                    // This is easily overlooked, so the next statement says it again
                    self.gone |= own && self.db.is_none();
                    self.say(Got::Total(run, n));
                }
                self.say(Got::Finished(run, start.elapsed().as_secs_f64()));
            }
            Ask::Script { run, list } => {
                for s in list {
                    if self.stopped(run) || !self.login.as_ref().is_some_and(|l| l.1.live()) { break; }
                    let r = self.timed(run, s, 0, SCRIPT_ROWS, true);
                    // Going on could commit half of what was meant to be done together.
                    // Nor should the rest run without the options that came before it.
                    let stop = r.result.as_ref().is_err_and(|e| !self.auto || e.lost);
                    self.say(Got::Ran(run, r));
                    if stop { break; }
                }
                self.say(Got::Finished(run, start.elapsed().as_secs_f64()));
            }
            Ask::Browse(w) => {
                let r = self.timed(u64::MAX, w.sql(), 0, schema::MOST, false).result.map_err(|e| e.text);
                let r = r.map(|v| v.into_iter().flat_map(|o| if let Outcome::Rows(r) = o { r.rows } else { vec![] }).map(|r| r.iter().map(|v| v.show().trim().to_string()).collect()).collect());
                self.say(Got::Browsed(w, r));
            }
            Ask::Edit { run, check, update } => {
                let refuse = |text: String| Ran { sql: update.clone(), result: Err(Fault { text, ..Default::default() }), exec: 0.0, fetch: 0.0 };
                let r = match self.timed(run, check, 0, 1, false).result {
                    Err(e) => Ran { result: Err(e), ..refuse(String::new()) },
                    Ok(v) => match v.first() {
                        Some(Outcome::Rows(r)) => match r.rows.first().and_then(|r| r.first()).map(|v| v.show().into_owned()).as_deref() {
                            Some("1") => self.timed(run, update.clone(), 0, 0, false),
                            Some("0") => refuse("Nothing was changed. This row isn't there as shown any more; run the query again to see it now.".into()),
                            Some(n) => refuse(format!("Nothing was changed. {n} rows look exactly like this one, so it can't be changed by itself here.")),
                            None => refuse("Nothing was changed. The system didn't say whether the row is there.".into()),
                        },
                        _ => refuse("Nothing was changed. The system didn't say whether the row is there.".into()),
                    },
                };
                self.say(Got::Edited(run, r));
                self.say(Got::Finished(run, start.elapsed().as_secs_f64()));
            }
            Ask::Reconnect => { let r = self.db().err(); self.say(match r { Some(Error::Refused(e)) => Got::SignOnFailed(e), e => Got::Reconnected(e.map(|e| e.to_string())) }); }
            Ask::Auto(on) => {
                // Nothing is waiting, so a new connection does as well
                if !self.pending && self.db.as_mut().is_some_and(Database::ended) { self.drop_db(); }
                let e = self.set_auto(on).err().map(|e| { if matches!(e, Failure::Link(_)) { self.drop_db(); } e.to_string() });
                // A new connection starts in whichever mode is wanted.
                if e.is_some() && self.db.is_none() { self.auto = on; }
                self.say(Got::Auto(self.auto, e));
            }
            Ask::End { run, commit } => { let r = self.timed(run, if commit { "COMMIT" } else { "ROLLBACK" }.into(), 0, 0, false); self.say(Got::Ended(run, commit, r)); }
            Ask::Details { id, sql } => { let d = self.details(&sql); self.say(Got::Details(id, d)); }
        }
    }
    fn details(&mut self, text: &str) -> Details {
        let tables: Vec<sql::Table> = sql::tables(text).into_iter().take(5).collect();
        let q = |s: &str| s.replace('\'', "''");
        let mut out = Details::default();
        let ask = |w: &mut Worker, s: String, rows: usize| -> Result<Vec<Vec<String>>, String> {
            match w.timed(u64::MAX, s, 0, rows, false).result { Ok(v) => Ok(v.into_iter().flat_map(|o| if let Outcome::Rows(r) = o { r.rows } else { vec![] }).map(|r| r.iter().map(|v| v.show().trim().to_string()).collect()).collect()), Err(e) => Err(e.text) }
        };
        if tables.len() > 1 {
            let any = tables.iter().map(|(s, t)| match s { Some(s) => format!("(TABLE_SCHEMA = '{}' AND TABLE_NAME = '{}')", q(s), q(t)), None => format!("TABLE_NAME = '{}'", q(t)) }).collect::<Vec<_>>().join(" OR ");
            for r in ask(self, format!("SELECT DISTINCT TABLE_NAME, COLUMN_NAME FROM QSYS2.SYSCOLUMNS WHERE {any} ORDER BY TABLE_NAME"), 20_000).unwrap_or_default() {
                let [t, c] = &r[r.len() - 2..] else { continue };
                if !tables.iter().any(|x| x.1 == *t) { continue; }
                let e = out.owners.entry(c.clone()).or_default();
                if !e.split(" or ").any(|x| x == t) { if !e.is_empty() { e.push_str(" or "); } e.push_str(t); }
            }
        }
        for (s, t) in &tables {
            let within = s.as_ref().map(|s| format!(" AND I.TABLE_SCHEMA = '{}'", q(s))).unwrap_or_default();
            let r = ask(self, format!("SELECT I.INDEX_SCHEMA, I.INDEX_NAME, I.IS_UNIQUE, K.COLUMN_NAME, K.ORDERING FROM QSYS2.SYSINDEXES I JOIN QSYS2.SYSKEYS K ON K.INDEX_SCHEMA = I.INDEX_SCHEMA AND K.INDEX_NAME = I.INDEX_NAME WHERE I.TABLE_NAME = '{}'{within} ORDER BY I.INDEX_SCHEMA, I.INDEX_NAME, K.ORDINAL_POSITION", q(t)), 200);
            out.indexes.push((s.as_ref().map_or(t.clone(), |s| format!("{s}.{t}")), r.map(|rows| {
                let mut v: Vec<Index> = vec![];
                for r in rows {
                    let [schema, name, unique, column, order] = &r[..] else { continue };
                    let name = format!("{schema}.{name}");
                    let column = if order == "D" { format!("{column} descending") } else { column.clone() };
                    match v.last_mut() {
                        Some(i) if i.name == name => i.columns.push(column),
                        _ => v.push(Index { name, kind: match unique.as_str() { "U" | "V" | "Y" => "Unique", "E" => "Encoded vector", _ => "Allows duplicates" }, columns: vec![column] }),
                    }
                }
                v
            })));
        }
        out
    }
}

enum Body { Grid(Box<Grid>), Message(String), Error(Fault) }
struct Item { id: u64, sql: String, body: Body, /// Rows before the first one shown.
    skip: usize, rows: usize, complete: bool, total: Option<Result<u64, String>>, paged: bool, exec: f64, fetch: f64, details: Option<Details>, asked: bool }
impl Item {
    fn grid(&self) -> Option<&Grid> { if let Body::Grid(g) = &self.body { Some(g) } else { None } }
    fn known(&self) -> Option<u64> { if self.complete { Some((self.skip + self.grid()?.order.len()) as u64) } else { self.total.as_ref()?.as_ref().ok().copied() } }
    fn pages(&self) -> Option<usize> { self.known().map(|n| (n as usize).div_ceil(self.rows.max(1)).max(1)) }
    fn showing(&self) -> String {
        let Some(g) = self.grid() else { return String::new() };
        let n = g.order.len();
        if n == 0 { return "No rows".into(); }
        let (a, b) = (commas(self.skip as u64 + 1), commas((self.skip + n) as u64));
        match self.known() {
            Some(t) if self.skip == 0 && t == n as u64 => count(t, "row"),
            Some(t) => format!("Rows {a} to {b} of {}", commas(t)),
            None => format!("Rows {a} to {b}, more available"),
        }
    }
    fn label(&self) -> String { sql::tables(&self.sql).first().map_or_else(|| sql::verb(&self.sql), |t| t.1.clone()) }
}
struct Step { sql: String, result: String, seconds: f64, /// Which item holds its rows.
    item: Option<usize>, ok: bool }
struct Script { steps: Vec<Step>, planned: usize, seconds: Option<f64> }

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pane { Results, Fields, Statistics, Log }
struct Confirm { list: Vec<String>, why: Vec<(&'static str, String)> }
struct Paging { item: usize, skip: usize, rows: usize }

pub struct SqlTab {
    pub system: System,
    ask: Sender<Ask>, got: Receiver<Got>, tx: Sender<Got>, link: Arc<Link>, ctx: Context,
    connected: bool, busy: Option<Instant>, cancelling: bool, looking: bool, saving: bool, run: u64, next: u64,
    pub gate: Gate, version: String, error: Option<String>, note: Option<String>, untrusted: Option<(String, String)>, weaker: Option<(u8, u8)>,
    text: String, /// Byte range of the selection, or the cursor twice.
    at: Range<usize>, focus: bool, select: Option<Range<usize>>,
    finding: bool, find: String, find_at: usize, find_focus: bool,
    page_rows: usize, show_all: bool,
    pane: Pane, items: Vec<Item>, shown: usize, script: Option<Script>, paging: Option<Paging>, record: bool,
    log: Log, log_at: Option<usize>, clear_log: bool, saved: Saved, naming: Option<(String, bool)>, confirm: Option<Confirm>,
    /// Each statement takes effect at once. Otherwise changes wait, and
    /// `pending` says since when.
    auto: bool, pending: Option<Instant>, /// What's running may change something.
    changing: bool, ending: Option<bool>, switching: bool, /// Turn Auto-commit on once the changes are dealt with.
    then_auto: bool, choose: bool, undone: Option<&'static str>, /// Another dialog has the keyboard.
    pub blocked: bool,
    browser: Browser, asking: Option<Asking>, answers: BTreeMap<String, (String, edit::Kind)>, cell: Option<Cell>,
}
/// Values to fill in before these statements run.
/// `focus` is the field to put the cursor in.
struct Asking { list: Vec<String>, names: Vec<String>, focus: Option<usize>, wrong: Option<String> }
/// The cell being edited: `row` counts in the data, not on screen.
struct Cell { item: u64, table: String, row: usize, col: usize, text: String, null: bool, focused: bool, sent: Option<Value>, wrong: Option<String> }

/// What a statement did, in words.
fn did(text: &str, n: u64) -> String {
    let v = sql::verb(text);
    let past = match v.as_str() { "INSERT" => "inserted", "UPDATE" => "updated", "DELETE" => "deleted", _ => "affected" };
    format!("{} {past}", count(n, "row"))
}
fn seconds(s: f64) -> String { if s < 10.0 { format!("{s:.3} s") } else if s < 120.0 { format!("{s:.1} s") } else { format!("{} min {:02} s", s as u64 / 60, s as u64 % 60) } }
fn line(s: &str, max: usize) -> String {
    let mut out = String::new();
    for w in s.split_whitespace() { if out.chars().count() > max { out = out.chars().take(max).collect(); out.push('…'); break; } if !out.is_empty() { out.push(' '); } out.push_str(w); }
    out
}

/// Case-insensitive matches as byte ranges.
pub(super) fn matches(s: &str, q: &str) -> Vec<Range<usize>> {
    if q.is_empty() { return vec![]; }
    let want: Vec<char> = q.chars().flat_map(char::to_lowercase).collect();
    let hay: Vec<(usize, usize, char)> = s.char_indices().flat_map(|(i, c)| c.to_lowercase().map(move |l| (i, i + c.len_utf8(), l))).collect();
    let mut out: Vec<Range<usize>> = vec![];
    for w in hay.windows(want.len()) { if w.iter().zip(&want).all(|(a, b)| a.2 == *b) && out.last().is_none_or(|r| r.end <= w[0].0) { out.push(w[0].0..w[w.len() - 1].1); } }
    out
}
fn colour(p: &Palette, t: Token, word: &str) -> Color32 {
    use crate::term::screen::Color;
    match t {
        Token::Comment => p.dim, Token::Text => p.host(Color::Green), Token::Number => p.host(Color::Turquoise), Token::Quoted => p.host(Color::Yellow),
        Token::Word if sql::keyword(word) => p.host(Color::Blue), _ => p.text,
    }
}
fn highlight(s: &str, p: &Palette, hits: &[Range<usize>], now: usize, wrap: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap;
    let font = FontId::monospace(14.0);
    // Colouring a huge paste on every keystroke would lag.
    let toks = if s.len() > 200_000 { vec![(Token::Space, 0..s.len())] } else { sql::tokens(s) };
    for (k, r) in toks {
        let color = colour(p, k, &s[r.clone()]);
        let mut from = r.start;
        for (i, h) in hits.iter().enumerate().filter(|(_, h)| h.start < r.end && h.end > r.start) {
            let (a, b) = (h.start.max(r.start), h.end.min(r.end));
            if a > from { job.append(&s[from..a], 0.0, TextFormat::simple(font.clone(), color)); }
            job.append(&s[a..b], 0.0, TextFormat { background: p.accent.gamma_multiply(if i == now { 0.6 } else { 0.25 }), ..TextFormat::simple(font.clone(), color) });
            from = b;
        }
        if from < r.end { job.append(&s[from..r.end], 0.0, TextFormat::simple(font.clone(), color)); }
    }
    job
}

impl Drop for SqlTab {
    /// Closing a tab ends whatever it was running.
    fn drop(&mut self) { if self.busy.is_some() && self.connected && self.ending.is_none() { self.link.stop(self.run, || {}); } }
}

impl SqlTab {
    /// `keep` is false for the demo, which leaves nothing on disk.
    pub fn open(system: System, keep: bool, private: bool, ctx: &Context) -> SqlTab {
        let (ask, rx) = channel::<Ask>();
        let (tx, got) = channel();
        let link = Arc::new(Link::default());
        let mut w = Worker { link: link.clone(), tx: tx.clone(), ctx: ctx.clone(), login: None, db: None, auto: !system.production, pending: false, own: false, gone: false };
        std::thread::spawn(move || for a in rx { w.handle(a); });
        let file = |n: &str| if keep { config::folder().map(|d| d.join(n)) } else { None };
        let mut error = None;
        let log = Log::open(file("sql-log.json"), &system.host).unwrap_or_else(|e| { error = Some(format!("The query log can't be read. {e}")); Log::default() });
        let saved = Saved::open(file("queries.json")).unwrap_or_else(|e| { error = Some(format!("Saved queries can't be read. {e}")); Saved::default() });
        SqlTab { gate: Gate::new(&system, private), auto: !system.production, pending: None, changing: false, ending: None, switching: false, then_auto: false, choose: false, undone: None, blocked: false, system, ask, got, tx, link, ctx: ctx.clone(), connected: false, busy: None, cancelling: false, looking: false, saving: false, run: 0, next: 0, version: String::new(), error, note: None, untrusted: None, weaker: None,
            text: String::new(), at: 0..0, focus: true, select: None, finding: false, find: String::new(), find_at: 0, find_focus: false, page_rows: 1000, show_all: false,
            pane: Pane::Results, items: vec![], shown: 0, script: None, paging: None, record: false, log, log_at: None, clear_log: false, saved, naming: None, confirm: None, browser: Browser::default(), asking: None, answers: BTreeMap::new(), cell: None }
    }
    pub fn update(&mut self, s: &System) {
        // Always take the production mark, even when signed on. Auto-commit only
        // follows it before that, so it never changes under someone's work.
        let marked = self.system.production != s.production;
        self.system.production = s.production;
        if self.connected { return; }
        if marked { self.set_auto(!s.production); }
        if self.gate.user == self.system.user && !self.gate.private { self.gate.user = s.user.clone(); }
        (self.untrusted, self.weaker) = (None, None);
        self.error = None;
        self.system = s.clone();
    }
    fn sign_on(&mut self) {
        let (l, g) = self.gate.login(&self.system);
        self.busy = Some(Instant::now());
        self.error = None;
        let _ = self.ask.send(Ask::Connect(l, g));
    }
    /// Sign on with the system's shared sign-on, if this tab is waiting for one.
    pub fn offer(&mut self, g: &Arc<Grant>) { if !self.connected && self.busy.is_none() && self.untrusted.is_none() && self.weaker.is_none() && self.gate.take(g, &self.system) { self.sign_on(); } }
    /// Start over signed off, keeping only what's in the editor.
    pub fn signed_off(&self, system: System, keep: bool) -> SqlTab {
        let mut t = SqlTab::open(system, keep, false, &self.ctx);
        t.browser.open = self.browser.open;
        (t.text, t.page_rows, t.show_all) = (self.text.clone(), self.page_rows, self.show_all);
        // Production systems always start with it off.
        if !self.auto { t.set_auto(false); }
        t
    }

    // ---- transactions -----------------------------------------------------

    /// Before signing on, or on a tab that has nothing waiting.
    fn set_auto(&mut self, on: bool) { self.auto = on; let _ = self.ask.send(Ask::Auto(on)); }
    pub fn connected(&self) -> bool { self.connected }
    #[cfg(test)]
    pub fn text(&self) -> &str { &self.text }
    /// Whether closing this tab would undo something.
    pub fn holding(&self) -> bool { self.connected && !self.auto && (self.pending.is_some() || self.busy.is_some() && self.changing) }
    /// There is news about lost changes that the user hasn't seen.
    pub fn undone(&self) -> bool { self.undone.is_some() }
    pub fn waiting_long(&self) -> bool { self.pending.is_some_and(|t| t.elapsed() > LONG) }
    pub fn running(&self) -> bool { self.busy.is_some() || self.cancelling }
    /// Commit or roll back. `holding` stays true if it fails.
    pub fn end(&mut self, commit: bool) {
        if self.running() || self.auto { return; }
        self.begin();
        self.ending = Some(commit);
        let _ = self.ask.send(Ask::End { run: self.run, commit });
    }
    fn toggle_auto(&mut self) {
        if self.running() { return; }
        if !self.auto && self.pending.is_some() { self.choose = true; return; }
        self.begin();
        self.switching = true;
        let _ = self.ask.send(Ask::Auto(!self.auto));
    }
    fn transaction_dialogs(&mut self, ctx: &Context) {
        if let Some(why) = self.undone {
            let m = Modal::new(Id::unique("sql-undone")).frame(theme::dialog(ctx)).show(ctx, |ui| {
                ui.set_width(460.0);
                ui.heading(if why == UNSURE { "The changes may not have been kept" } else { "Uncommitted changes were undone" });
                ui.add(Label::new(why).wrap());
                primary(ui, "OK").clicked()
            });
            if m.inner || m.should_close() { self.undone = None; }
        }
        if self.choose {
            let (mut end, mut no) = (None, false);
            let m = Modal::new(Id::unique("sql-auto")).frame(theme::dialog(ctx)).show(ctx, |ui| {
                ui.set_width(460.0);
                ui.heading("Turn Auto-commit on?");
                theme::dim(ui, "This tab has uncommitted changes. Choose what happens to them first.");
                ui.horizontal(|ui| {
                    if ui.button("Commit them").clicked() { end = Some(true); }
                    if ui.button("Roll them back").clicked() { end = Some(false); }
                    no = ui.button("Leave it off").clicked();
                });
            });
            if end.is_some() || no || m.should_close() { self.choose = false; }
            if let Some(c) = end { self.end(c); self.then_auto = true; }
        }
    }

    // ---- running ----------------------------------------------------------

    fn statement(&self) -> Option<Range<usize>> { sql::at_cursor(&self.text, self.at.start) }
    /// The selection if there is one, else the statement at the cursor.
    fn run_current(&mut self) {
        let list: Vec<String> = if self.at.is_empty() { self.statement().map(|r| self.text[r].to_string()).into_iter().collect() } else { let s = &self.text[self.at.clone()]; sql::statements(s).into_iter().map(|r| s[r].to_string()).collect() };
        self.consider(list);
    }
    fn run_all(&mut self) { let list = sql::statements(&self.text).into_iter().map(|r| self.text[r].to_string()).collect(); self.consider(list); }
    fn consider(&mut self, list: Vec<String>) {
        if self.busy.is_some() || self.cancelling || list.is_empty() { return; }
        let mut names: Vec<String> = vec![];
        for (n, _) in list.iter().flat_map(|s| edit::blanks(s)) { if !names.contains(&n) { names.push(n); } }
        if !names.is_empty() { self.asking = Some(Asking { list, names, focus: Some(0), wrong: None }); return; }
        self.weigh(list);
    }
    /// Start, or ask first if something in the list is risky.
    fn weigh(&mut self, list: Vec<String>) {
        let why: Vec<_> = list.iter().filter_map(|s| sql::risk(s, self.system.production).map(|w| (w, line(s, 160)))).collect();
        if why.is_empty() { self.start(list); } else { self.confirm = Some(Confirm { list, why }); }
    }
    fn begin(&mut self) { self.run += 1; (self.changing, self.ending, self.then_auto) = (false, None, false); self.busy = Some(Instant::now()); self.error = None; self.note = None; }
    fn start(&mut self, mut list: Vec<String>) {
        self.begin();
        self.changing = list.iter().any(|s| sql::may_change(s));
        (self.items, self.shown, self.script, self.paging, self.record) = (vec![], 0, None, None, false);
        if self.pane != Pane::Statistics && self.pane != Pane::Fields { self.pane = Pane::Results; }
        let _ = self.ask.send(if list.len() == 1 {
            let rows = if self.show_all { ALL_ROWS } else { self.page_rows };
            Ask::Run { run: self.run, sql: list.remove(0), skip: 0, rows, count: true }
        } else {
            self.script = Some(Script { steps: vec![], planned: list.len(), seconds: None });
            self.pane = Pane::Results;
            Ask::Script { run: self.run, list }
        });
    }
    fn open_page(&mut self, skip: usize, rows: usize) {
        if self.busy.is_some() || self.cancelling { return; }
        let i = self.item_index();
        let Some(it) = i.and_then(|i| self.items.get(i)) else { return };
        let sql = it.sql.clone();
        let count = it.total.is_none();
        self.begin();
        self.record = false;
        self.paging = Some(Paging { item: i.unwrap_or(0), skip, rows });
        let _ = self.ask.send(Ask::Run { run: self.run, sql, skip, rows, count });
    }
    fn cancel(&mut self) {
        // Stopping a commit would leave it unknown whether it happened.
        if self.busy.is_none() || self.cancelling || self.ending.is_some() || self.switching { return; }
        self.cancelling = true;
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        self.link.stop(self.run, move || { let _ = tx.send(Got::CancelSent); ctx.request_repaint(); });
    }
    /// Which item is on screen; `None` for a script's summary.
    fn item_index(&self) -> Option<usize> { if self.script.is_some() { self.shown.checked_sub(1) } else { Some(self.shown) }.filter(|i| *i < self.items.len()) }

    fn received(&mut self, r: Ran) -> Entry {
        let (date, time) = now();
        let mut entry = Entry { time: format!("{date} {time}"), sql: r.sql.clone(), seconds: r.exec + r.fetch, rows: 0, error: None };
        if let Some(pg) = self.paging.take() {
            match r.result {
                Ok(mut v) => if let (Some(it), Some(Outcome::Rows(d))) = (self.items.get_mut(pg.item), v.pop()) {
                    (it.skip, it.rows, it.complete, it.exec, it.fetch) = (pg.skip, pg.rows, d.complete, r.exec, r.fetch);
                    entry.rows = d.rows.len() as u64;
                    if let Body::Grid(g) = &mut it.body { g.replace(Arc::new(d), pg.skip + 1); }
                },
                Err(e) => { self.error = Some(e.text.clone()); entry.error = Some(e.text); }
            }
            return entry;
        }
        let single = self.script.is_none();
        let rows = if !single { SCRIPT_ROWS } else if self.show_all { ALL_ROWS } else { self.page_rows };
        let add = |me: &mut SqlTab, body: Body, complete: bool| {
            me.next += 1;
            me.items.push(Item { id: me.next, sql: r.sql.clone(), body, skip: 0, rows, complete, total: None, paged: single && sql::kind(&r.sql) == crate::host::database::Kind::Query, exec: r.exec, fetch: r.fetch, details: None, asked: false });
        };
        let first = self.items.len();
        let (mut said, mut ok) = (String::new(), true);
        match r.result {
            Ok(v) => {
                let odd: Vec<u16> = { let mut o: Vec<u16> = v.iter().flat_map(|o| if let Outcome::Rows(d) = o { d.columns.iter().map(|c| c.ccsid).collect() } else { vec![] }).filter(|c| !known_ccsid(*c)).collect(); o.sort(); o.dedup(); o };
                if !odd.is_empty() { self.error = Some(format!("Some text uses code page {}, which Halyard doesn't know. It was read as 037, so some characters may be wrong.", odd.iter().map(u16::to_string).collect::<Vec<_>>().join(", "))); }
                for o in v {
                    match o {
                        Outcome::Rows(d) => {
                            entry.rows += d.rows.len() as u64;
                            said = format!("{} returned{}", count(entry.rows, "row"), if d.complete { "" } else { ", more available" });
                            let c = d.complete;
                            add(self, Body::Grid(Box::new(Grid::new(Arc::new(d), 1))), c);
                        }
                        Outcome::Changed(n) => { entry.rows = n; said = did(&r.sql, n); if single { add(self, Body::Message(said.clone()), true); } }
                        Outcome::Done => { said = "Completed".into(); if single { add(self, Body::Message("Statement completed".into()), true); } }
                    }
                }
            }
            Err(e) => { ok = false; said = e.text.clone(); entry.error = Some(e.text.clone()); if single { add(self, Body::Error(e), true); } }
        }
        let item = (self.items.len() > first && ok).then_some(first);
        if let Some(s) = &mut self.script { s.steps.push(Step { sql: r.sql.clone(), result: said, seconds: r.exec + r.fetch, item, ok }); }
        entry
    }
    pub fn poll(&mut self) {
        let mut entries = vec![];
        while let Ok(g) = self.got.try_recv() {
            match g {
                Got::Connected(v) => { self.connected = true; self.version = v; self.gate.connected(); self.busy = None; self.focus = true; }
                Got::SignOnFailed(e) => { self.connected = false; self.error = Some(e); self.busy = None; }
                Got::Untrusted(f, r) => { self.untrusted = Some((f, r)); self.busy = None; }
                Got::Weaker(was, now) => { self.weaker = Some((was, now)); self.busy = None; }
                Got::Ran(run, r) if run == self.run => { let paged = self.paging.is_some(); let e = self.received(r); if !paged { entries.push(e); } }
                Got::Total(run, n) if run == self.run => { let i = self.item_index(); if let Some(it) = i.and_then(|i| self.items.get_mut(i)) { it.total = Some(n); } }
                Got::Finished(run, s) if run == self.run => {
                    (self.busy, self.changing) = (None, false);
                    if let Some(x) = self.script.as_mut().filter(|x| x.seconds.is_none()) {
                        x.seconds = Some(s);
                        // While it's on, only this stops a script by itself.
                        if self.auto && x.steps.len() < x.planned && x.steps.last().is_some_and(|s| !s.ok && s.result != "Cancelled") { self.error = Some(format!("The script stopped at statement {} of {}, because the connection was lost.", x.steps.len(), x.planned)); }
                        if !self.auto && x.steps.len() < x.planned && x.steps.last().is_some_and(|s| !s.ok) { self.error = Some(format!("The script stopped at statement {} of {}, because Auto-commit is off and it failed.{}{}", x.steps.len(), x.planned, if x.steps.last().is_some_and(|s| s.result.contains("SQL-7008")) { " The table probably isn't journaled, so the system can't hold changes to it. Changing it needs Auto-commit on, and then it can't be undone." } else { "" }, if self.pending.is_some() { " Commit or roll back what ran before it." } else { "" })); }
                    }
                }
                Got::Pending(p) => self.pending = if p { self.pending.or(Some(Instant::now())) } else { None },
                Got::Undone(why) => self.undone = Some(why),
                Got::Reconnected(e) => { self.busy = None; match e { None => { self.note = Some("Connected again".into()); for i in &mut self.items { if let Body::Error(f) = &mut i.body { f.lost = false; } } } Some(e) => self.error = Some(e) } }
                Got::Auto(on, e) => { self.auto = on; if std::mem::take(&mut self.switching) { self.busy = None; } if let Some(e) = e { self.error = Some(e); } }
                Got::Ended(run, commit, r) => {
                    let (date, time) = now();
                    entries.push(Entry { time: format!("{date} {time}"), sql: r.sql, seconds: r.exec, rows: 0, error: r.result.as_ref().err().map(|e| e.text.clone()) });
                    if run != self.run { continue; }
                    (self.busy, self.ending) = (None, None);
                    let auto = std::mem::take(&mut self.then_auto);
                    match r.result {
                        Ok(_) => { self.note = Some(if commit { "Committed" } else { "Rolled back. Run queries again to see the current rows" }.into()); if auto { let n = self.note.take(); self.toggle_auto(); self.note = n; } }
                        Err(e) => self.error = Some(format!("{} {}", if commit { "Couldn't commit." } else { "Couldn't roll back." }, e.text)),
                    }
                }
                Got::Ran(..) | Got::Total(..) | Got::Finished(..) => {}
                Got::Browsed(w, r) => self.browser.received(w, r),
                Got::Edited(run, r) if run == self.run => {
                    let (date, time) = now();
                    let changed = match &r.result { Ok(v) => v.iter().map(|o| if let Outcome::Changed(n) = o { *n } else { 0 }).sum(), Err(_) => 0 };
                    let error = match &r.result { Ok(_) if changed == 1 => None, Ok(_) => Some(format!("The system says {} changed. Run the query again to check.", count(changed, "row"))), Err(e) => Some(e.text.clone()) };
                    if let Some(mut c) = self.cell.take() {
                        match (&error, c.sent.take()) {
                            (None, Some(v)) => { if let Some(Body::Grid(g)) = self.items.iter_mut().find(|i| i.id == c.item).map(|i| &mut i.body) { g.put(c.row, c.col, v); } self.note = Some("Changed 1 cell".into()); }
                            _ => { (c.wrong, c.focused) = (error.clone(), false); self.cell = Some(c); }
                        }
                    }
                    entries.push(Entry { time: format!("{date} {time}"), sql: r.sql, seconds: r.exec + r.fetch, rows: changed, error });
                }
                Got::Edited(..) => {}
                Got::CancelSent => self.cancelling = false,
                Got::Details(id, d) => { self.looking = false; if let Some(i) = self.items.iter_mut().find(|i| i.id == id) { i.details = Some(d); } }
                Got::Saved(r) => { self.saving = false; match r { Ok(n) => { self.note = Some(n); self.error = None; } Err(e) => { self.note = None; self.error = Some(format!("Couldn't save the file: {e}")); } } }
            }
        }
        if !entries.is_empty() { if let Err(e) = self.log.add(entries) { self.error = Some(format!("The query log couldn't be saved. {e}")); } }
    }

    // ---- status bar -------------------------------------------------------

    pub fn status_left(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        if self.busy.is_some() || self.looking || self.saving { theme::status_busy(ui); }
        if !self.connected { theme::status(ui, if self.busy.is_some() { "Signing on" } else { "Not signed on" }, p.dim); return; }
        if let Some(t) = self.busy {
            let what = if self.cancelling { "Cancelling".into() } else if let Some(c) = self.ending { if c { "Committing" } else { "Rolling back" }.into() } else if let Some(s) = self.script.as_ref().filter(|s| s.steps.len() < s.planned) { format!("Running statement {} of {}", s.steps.len() + 1, s.planned) }
                else if self.cell.is_some() { "Changing a cell".into() } else if self.paging.is_none() && !self.items.is_empty() { "Counting rows".into() } else { "Running".into() };
            theme::status(ui, &format!("{what}, {} s", t.elapsed().as_secs()), p.text);
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        }
        if let Some(t) = self.pending {
            let (age, long) = (t.elapsed().as_secs() / 60, t.elapsed() > LONG);
            theme::status(ui, &if age == 0 { "Uncommitted changes".to_string() } else { format!("Uncommitted changes, {age} min") }, if long { p.bad } else { p.accent })
                .on_hover_text(if long { "The changed rows stay locked, which may be holding up other people and jobs. Commit or roll back when you can." } else { "These changes aren't permanent yet. Their rows stay locked until you commit or roll back." });
            ui.ctx().request_repaint_after(Duration::from_secs(20));
        } else if !self.auto { theme::status(ui, "Auto-commit off", p.dim).on_hover_text("Changes wait until you commit them"); }
        if let Some(it) = self.item_index().and_then(|i| self.items.get(i)) {
            let said = match &it.body { Body::Grid(_) => it.showing(), Body::Message(m) => m.clone(), Body::Error(e) => if e.cancelled { "Cancelled".into() } else { "Failed".into() } };
            theme::status(ui, &said, if matches!(it.body, Body::Error(_)) { p.bad } else { p.text });
            if let Some(g) = it.grid() { if g.selected() > 1 { theme::status(ui, &format!("{} selected", commas(g.selected() as u64)), p.dim); } }
            theme::status(ui, &seconds(it.exec + it.fetch), p.dim).on_hover_text("Time to run and to fetch these rows");
        } else if let Some(s) = &self.script {
            let bad = s.steps.iter().filter(|s| !s.ok).count();
            theme::status(ui, &count(s.steps.len() as u64, "statement"), p.text);
            if bad > 0 { theme::status(ui, &format!("{bad} failed"), p.bad); }
            if let Some(t) = s.seconds { theme::status(ui, &seconds(t), p.dim); }
        } else if self.busy.is_none() { theme::status(ui, "Ready", p.dim); }
        if let Some(n) = &self.note { theme::status(ui, n, p.good).on_hover_text(n); }
    }
    pub fn status_right(&mut self, ui: &mut Ui) {
        if !self.connected { return; }
        let p = palette(ui.ctx());
        if !self.version.is_empty() { theme::status(ui, &self.version, p.dim).on_hover_text("IBM i version"); }
        theme::status(ui, &self.gate.user.trim().to_uppercase(), p.dim).on_hover_text("Signed on as");
        theme::encryption(ui, self.system.tls);
        if self.system.production { theme::status(ui, "Production", p.bad).on_hover_text("Halyard asks before every UPDATE, DELETE, MERGE, ALTER and DROP here."); }
    }

    // ---- drawing ----------------------------------------------------------

    pub fn show(&mut self, ui: &mut Ui) -> Option<String> {
        self.transaction_dialogs(&ui.ctx().clone());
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
        if !self.connected {
            if self.gate.form(ui, &self.system, self.busy.is_some(), self.error.as_deref(), "To run SQL") { self.sign_on(); }
            return None;
        }
        self.keys(ui);
        let p = palette(ui.ctx());
        if self.browser.open {
            let mut pick = None;
            Panel::left(ui.scope_id().with("browser")).resizable(true).default_size(270.0).min_size(190.0).max_size(520.0).frame(Frame::new().fill(p.side).inner_margin(12)).show(ui, |ui| {
                let ask = &self.ask;
                pick = self.browser.show(ui, |w| { let _ = ask.send(Ask::Browse(w)); });
            });
            match pick { Some(Pick::Query(q)) => self.put(&q), Some(Pick::Insert(s)) => self.insert(&s), None => {} }
        }
        let half = (ui.available_height() * 0.38).max(150.0);
        Panel::top(ui.scope_id().with("editor")).resizable(true).default_size(half).min_size(110.0).max_size((ui.available_height() - 180.0).max(120.0)).frame(Frame::new().fill(p.bg).inner_margin(Margin { left: 16, right: 16, top: 12, bottom: 8 })).show(ui, |ui| self.editor(ui));
        CentralPanel::default().frame(Frame::new().fill(p.bg).inner_margin(Margin { left: 16, right: 16, top: 8, bottom: 10 })).show(ui, |ui| self.results(ui));
        self.dialogs(ui.ctx());
        None
    }
    fn editor_id() -> Id { Id::unique("sql-editor") }
    fn keys(&mut self, ui: &mut Ui) {
        if self.blocked || self.undone.is_some() || self.choose || self.confirm.is_some() || self.naming.is_some() || self.clear_log || self.asking.is_some() || self.cell.is_some() { return; }
        let (mut all, mut one, mut esc, mut find) = (false, false, false, false);
        ui.input_mut(|i| {
            all = i.consume_key(Modifiers::COMMAND, Key::F5) || i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Enter);
            one = i.consume_key(Modifiers::NONE, Key::F5) || i.consume_key(Modifiers::COMMAND, Key::Enter);
            esc = i.key_pressed(Key::Escape);
            find = i.consume_key(Modifiers::COMMAND, Key::F);
        });
        if all { self.run_all(); } else if one { self.run_current(); }
        if find { (self.finding, self.find_focus) = (true, true); if !self.at.is_empty() && !self.text[self.at.clone()].contains('\n') { self.find = self.text[self.at.clone()].into(); } }
        if esc && !Popup::is_any_open(ui.ctx()) {
            if self.busy.is_some() { self.cancel(); } else if self.finding { self.finding = false; self.focus = true; } else { self.record = false; }
        }
    }
    /// Put text at the cursor, or in place of the selection.
    fn insert(&mut self, s: &str) {
        let len = self.text.len();
        let at = self.at.start.min(len)..self.at.end.min(len);
        if !self.text.is_char_boundary(at.start) || !self.text.is_char_boundary(at.end) { return; }
        self.text.replace_range(at.clone(), s);
        let to = at.start + s.len();
        self.select = Some(to..to);
        self.focus = true;
    }
    fn put(&mut self, text: &str) {
        // Added below what's there, so nothing typed is lost.
        if !self.text.trim().is_empty() { let t = self.text.trim_end(); let end = if t.ends_with(';') { "" } else { ";" }; self.text = format!("{t}{end}\n\n"); } else { self.text.clear(); }
        let from = self.text.len();
        self.text.push_str(text);
        self.at = from..from;
        self.select = Some(from..from);
        self.focus = true;
    }

    fn editor(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        let idle = self.busy.is_none() && !self.cancelling;
        ui.horizontal_wrapped(|ui| {
            let some = !self.text.trim().is_empty();
            let label = if self.at.is_empty() { "Run" } else { "Run selection" };
            if icons::styled(ui, idle && some, Icon::Release, label, if MAC { "The marked statement (F5 or Cmd+Enter)" } else { "The marked statement (F5 or Ctrl+Enter)" }, Style::Main).clicked() { self.run_current(); }
            if icons::hinted(ui, idle && some, Icon::RunAll, "Run all", if MAC { "Run every statement in order (Shift+Cmd+Enter)" } else { "Run every statement in order (Ctrl+F5)" }).clicked() { self.run_all(); }
            if icons::hinted(ui, self.busy.is_some() && !self.cancelling && self.ending.is_none() && !self.switching, Icon::Stop, "Cancel", "Stop what's running (Esc)").clicked() { self.cancel(); }
            if !self.auto {
                ui.add_space(8.0);
                let mut end = None;
                let waiting = self.pending.is_some();
                // Offered even when nothing is known to be waiting: a function can change data unseen.
                let c = ui.add_enabled_ui(idle, |ui| if waiting { primary(ui, "Commit") } else { ui.button("Commit") }).inner;
                if c.on_hover_text("Keep every change since the last commit").clicked() { end = Some(true); }
                if ui.add_enabled(idle, Button::new("Roll back")).on_hover_text("Undo every change since the last commit").clicked() { end = Some(false); }
                if let Some(c) = end { self.end(c); }
            }
            ui.add_space(8.0);
            if icons::hinted(ui, some, Icon::Format, "Format", "Tidy the layout and keyword case").clicked() {
                let f = sql::format(&self.text);
                if f != self.text { self.text = f; self.at = 0..0; self.select = Some(0..0); }
            }
            if icons::styled(ui, true, Icon::Schemas, "Schemas", "Browse schemas, tables and columns", if self.browser.open { Style::On } else { Style::Usual }).clicked() { self.browser.open = !self.browser.open; }
            let r = icons::button(ui, true, Icon::Saved, "Saved queries");
            Popup::menu(&r).show(|ui| self.saved_menu(ui));
            if icons::styled(ui, true, Icon::Find, "Find", if MAC { "In the editor (Cmd+F)" } else { "In the editor (Ctrl+F)" }, if self.finding { Style::On } else { Style::Usual }).clicked() { self.finding = !self.finding; self.find_focus = self.finding; }
            let r = icons::button(ui, true, Icon::Keyboard, "Keyboard shortcuts");
            Popup::menu(&r).show(|ui| typing::list(ui, &[("F5, Ctrl+Enter", "Run"), ("Ctrl+F5", "Run all"), ("Esc", "Cancel"), ("Ctrl+F", "Find"), ("F3 / Shift+F3", "Next / previous match")]));
            // These keep to the right, on a line of their own if there's no room.
            if ui.available_size_before_wrap().x < 400.0 { ui.end_row(); }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.checkbox(&mut self.show_all, "Show all").on_hover_text(format!("Load every row, up to {}", commas(ALL_ROWS as u64)));
                ui.add_enabled_ui(!self.show_all, |ui| {
                    let r = ui.add(DragValue::new(&mut self.page_rows).range(100..=10_000).speed(100.0).custom_formatter(|n, _| commas(n as u64)).custom_parser(|s| s.replace(',', "").parse().ok()));
                    r.on_hover_text("Rows per page, 100 to 10,000. Drag, or click to type.").labelled_by(ui.label("Rows per page").id);
                });
                let mut auto = self.auto;
                if ui.add_enabled(idle, Checkbox::new(&mut auto, "Auto-commit")).on_hover_text("On: each statement takes effect at once. Off: changes wait until you commit them, and can be rolled back.").changed() { self.toggle_auto(); }
            });
        });
        let hits = if self.finding { matches(&self.text, &self.find) } else { vec![] };
        self.find_at = self.find_at.min(hits.len().saturating_sub(1));
        if self.finding {
            ui.horizontal(|ui| {
                let r = ui.add(TextEdit::singleline(&mut self.find).id(Id::unique("sql-find")).hint_text("Find in editor").desired_width(240.0).margin(vec2(10.0, 6.0)));
                if std::mem::take(&mut self.find_focus) { r.request_focus(); }
                let mut enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if enter { r.request_focus(); }
                enter |= ui.input(|i| i.key_pressed(Key::F3));
                let back = enter && ui.input(|i| i.modifiers.shift);
                let mut step = if r.changed() { Some(0) } else { None };
                let n = hits.len();
                ui.add_enabled_ui(n > 0, |ui| {
                    if icons::hinted(ui, true, Icon::Previous, "Previous", "Shift+F3").clicked() || back { step = Some((self.find_at + n.max(1) - 1) % n.max(1)); }
                    if icons::hinted(ui, true, Icon::Next, "Next", "F3").clicked() || (enter && !back) { step = Some((self.find_at + 1) % n.max(1)); }
                });
                theme::dim(ui, if self.find.is_empty() { String::new() } else if n == 0 { "Not found".into() } else { format!("{} of {n}", self.find_at + 1) });
                if let Some(s) = step { self.find_at = s; if !r.changed() { self.select = hits.get(s).cloned(); } }
            });
        }
        let marked = self.statement().filter(|_| self.at.is_empty());
        let now = self.find_at;
        let mut moved = None;
        Frame::new().fill(p.screen).corner_radius(6).stroke(Stroke::new(1.0, if ui.memory(|m| m.has_focus(Self::editor_id())) { p.accent.gamma_multiply(0.7) } else { p.line })).show(ui, |ui| {
            ScrollArea::vertical().id_salt("sql-text").auto_shrink(false).show(ui, |ui| {
                let mut lay = |ui: &Ui, b: &dyn TextBuffer, w: f32| { let job = highlight(b.as_str(), &p, &hits, now, w); ui.fonts_mut(|f| f.layout_job(job)) };
                let room = ui.available_height();
                let before = self.text.len();
                if let Some(r) = typing::keys(ui, Self::editor_id(), &mut self.text, "    ", Remark::Start("--")) { self.at = r.clone(); self.select = Some(r); }
                // Keep Ctrl+Enter from also typing a line break.
                let out = TextEdit::multiline(&mut self.text).id(Self::editor_id()).frame(Frame::NONE.inner_margin(Margin { left: 16, right: 10, top: 10, bottom: 10 })).hint_text("Write SQL here. Separate statements with semicolons.")
                    .font(FontId::monospace(14.0)).desired_width(f32::INFINITY).min_size(vec2(0.0, room)).lock_focus(true).layouter(&mut lay).show(ui);
                if out.response.response.changed() && self.text.len() != before { self.note = None; }
                if let Some(c) = out.cursor_range { let r = c.as_sorted_char_range(); let v = byte_at(&self.text, r.start.0)..byte_at(&self.text, r.end.0); if v != self.at { self.at = v; ui.ctx().request_repaint(); } }
                // A bar beside the statement that Run would use.
                if let Some(m) = marked.filter(|m| m.end <= self.text.len()) {
                    let y = |b: usize| out.galley.pos_from_cursor(CCursor::new(char_at(&self.text, b)));
                    let (a, b) = (y(m.start), y(m.end));
                    let x = out.galley_pos.x - 8.0;
                    ui.painter().line_segment([pos2(x, out.galley_pos.y + a.top() + 1.0), pos2(x, out.galley_pos.y + b.bottom() - 1.0)], Stroke::new(2.5, p.accent));
                }
                if let Some(s) = self.select.take() {
                    let (a, b) = (char_at(&self.text, s.start), char_at(&self.text, s.end));
                    let mut st = out.state.clone();
                    st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(a), CCursor::new(b))));
                    st.store(ui.ctx(), Self::editor_id());
                    self.at = s.clone();
                    moved = Some(out.galley.pos_from_cursor(CCursor::new(a)).translate(out.galley_pos.to_vec2()));
                    ui.ctx().request_repaint();
                }
                if let Some(r) = moved { ui.scroll_to_rect(r.expand(20.0), None); }
                if std::mem::take(&mut self.focus) { out.response.response.request_focus(); }
            });
        });
    }
    fn saved_menu(&mut self, ui: &mut Ui) {
        ui.set_min_width(240.0);
        if ui.add_enabled(!self.text.trim().is_empty(), Button::new("Save this query as…")).clicked() { self.naming = Some((String::new(), false)); }
        if self.saved.queries.is_empty() { return; }
        ui.separator();
        let (mut open, mut remove) = (None, None);
        ScrollArea::vertical().max_height(320.0).show(ui, |ui| for (n, s) in &self.saved.queries {
            ui.horizontal(|ui| {
                if ui.add(Button::new(n.as_str()).truncate().min_size(vec2(170.0, 0.0))).on_hover_text(line(s, 200)).clicked() { open = Some(s.clone()); ui.close(); }
                let ask = ui.scope_id().with(("remove", n));
                let sure = ui.data(|d| d.get_temp::<bool>(ask)).unwrap_or(false);
                if ui.button(RichText::new(if sure { "Confirm" } else { "Remove" }).small()).clicked() { if sure { remove = Some(n.clone()); } ui.data_mut(|d| d.insert_temp(ask, !sure)); }
            });
        });
        if let Some(s) = open { self.put(&s); }
        if let Some(n) = remove { if let Err(e) = self.saved.remove(&n) { self.error = Some(e); } }
    }

    fn results(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        if let Some(e) = &self.error { ui.add(Label::new(RichText::new(e).color(p.bad)).wrap()); }
        let at = self.item_index();
        ui.horizontal(|ui| {
            for (v, l) in [(Pane::Results, "Results"), (Pane::Fields, "Fields"), (Pane::Statistics, "Statistics"), (Pane::Log, "Log")] {
                if ui.selectable_label(self.pane == v, l).clicked() { self.pane = v; if v == Pane::Log { self.refresh_log(); } }
            }
            if self.pane == Pane::Results && at.is_some_and(|i| self.items[i].grid().is_some()) {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.tools(ui, at.unwrap_or(0)));
            }
        });
        if self.pane != Pane::Log && (self.script.is_some() || self.items.len() > 1) {
            ScrollArea::horizontal().id_salt("sets").auto_shrink([false, true]).show(ui, |ui| ui.horizontal(|ui| {
                let base = self.script.is_some() as usize;
                if base == 1 && ui.selectable_label(self.shown == 0, "Summary").clicked() { self.shown = 0; self.record = false; }
                for i in 0..self.items.len() { if ui.selectable_label(self.shown == i + base, format!("{}: {}", i + 1, line(&self.items[i].label(), 24))).on_hover_text(line(&self.items[i].sql, 300)).clicked() { self.shown = i + base; self.record = false; } }
            }));
        }
        ui.add_space(2.0);
        let at = self.item_index();
        // Catalog lookups wait until someone wants to see them.
        if let Some(it) = at.and_then(|i| self.items.get_mut(i)).filter(|i| matches!(i.body, Body::Grid(_)) && !i.asked) {
            if matches!(self.pane, Pane::Fields | Pane::Statistics) && self.busy.is_none() { it.asked = true; self.looking = true; let _ = self.ask.send(Ask::Details { id: it.id, sql: it.sql.clone() }); }
        }
        match (self.pane, at) {
            (Pane::Log, _) => self.log_view(ui),
            (Pane::Results, None) if self.script.is_some() => self.summary(ui),
            (Pane::Results, Some(i)) => self.result(ui, i),
            (Pane::Fields, Some(i)) => self.fields(ui, i),
            (Pane::Statistics, None) if self.script.is_some() => self.script_statistics(ui),
            (Pane::Statistics, Some(i)) => self.statistics(ui, i),
            (Pane::Fields, None) if self.script.is_some() => { theme::dim(ui, "Choose one of the results above to see its columns."); }
            _ => { ui.add_space(24.0); ui.vertical_centered(|ui| theme::dim(ui, if self.busy.is_some() { "Running" } else { "Run a statement to see its results here." })); }
        }
    }
    /// Search, copy and save, laid out from the right.
    fn tools(&mut self, ui: &mut Ui, i: usize) {
        let mut save = None;
        let it = &mut self.items[i];
        let partial = it.known() != it.grid().map(|g| g.order.len() as u64);
        let Body::Grid(g) = &mut it.body else { return };
        let has = !g.order.is_empty();
        let n = g.order.len() as u64;
        let r = icons::button(ui, !self.saving, Icon::Download, "Save as");
        Popup::menu(&r).align(RectAlign::BOTTOM_END).show(|ui| {
            ui.set_min_width(200.0);
            theme::dim(ui, if partial { format!("The {} shown", count(n, "row")) } else { count(n, "row") });
            for f in Format::ALL { if ui.button(f.label()).clicked() { save = Some(f); } }
        });
        let r = icons::button(ui, has, Icon::Copy, "Copy");
        Popup::menu(&r).align(RectAlign::BOTTOM_END).show(|ui| {
            ui.set_min_width(200.0);
            theme::dim(ui, if g.selected() > 0 { format!("{} selected", count(g.selected() as u64, "row")) } else { "All rows shown".into() });
            for (l, h) in [("With headings", true), ("Without headings", false)] { if ui.button(l).clicked() { let n = g.copy(ui.ctx(), h); self.note = Some(format!("Copied {}", count(n as u64, "row"))); } }
        });
        ui.add_space(6.0);
        let found = g.found();
        ui.add_enabled_ui(found > 0, |ui| { if icons::button(ui, true, Icon::Next, "Next").clicked() { g.step(false); } if icons::button(ui, true, Icon::Previous, "Previous").clicked() { g.step(true); } });
        if !g.find.trim().is_empty() { theme::dim(ui, if found == 0 { "Not found".into() } else { format!("{} of {}", commas(g.hit as u64 + 1), commas(found as u64)) }); }
        let r = ui.add(TextEdit::singleline(&mut g.find).id(Id::unique("sql-rows-find")).hint_text("Search these rows").desired_width(170.0).margin(vec2(10.0, 6.0)));
        g.searched();
        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) { g.step(ui.input(|i| i.modifiers.shift)); r.request_focus(); }
        if let Some(f) = save { self.save(ui.ctx(), i, f); }
    }
    fn save(&mut self, ctx: &Context, i: usize, f: Format) {
        let it = &self.items[i];
        let Some(g) = it.grid() else { return };
        let (d, order) = (g.data.clone(), g.order.clone());
        let (date, time) = now();
        let to = downloads(&format!("{}-{date}-{}.{}", it.label().to_lowercase(), time.replace(':', ""), f.extension()));
        let of = match it.known() { Some(t) if t == order.len() as u64 => count(t, "row"), Some(t) => format!("{} of {}", commas(order.len() as u64), count(t, "row")), None => format!("the {} shown", count(order.len() as u64, "row")) };
        self.saving = true;
        self.note = None;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = f.write(&d, &order).and_then(|b| {
                let (path, mut w) = create_new(to).map_err(|e| e.to_string())?;
                std::io::Write::write_all(&mut w, &b).map_err(|e| { let _ = std::fs::remove_file(&path); e.to_string() })?;
                Ok(format!("Saved {of} to {}", path.display()))
            });
            let _ = tx.send(Got::Saved(r));
            ctx.request_repaint();
        });
    }

    fn result(&mut self, ui: &mut Ui, i: usize) {
        let p = palette(ui.ctx());
        match &self.items[i].body {
            Body::Message(m) => { ui.add_space(10.0); ui.label(RichText::new(m).size(17.0)); theme::dim(ui, line(&self.items[i].sql, 300)); return; }
            Body::Error(e) => {
                let (e, sql, idle) = (e.clone(), self.items[i].sql.clone(), self.busy.is_none() && !self.cancelling);
                let go = ScrollArea::vertical().auto_shrink(false).show(ui, |ui| { fault(ui, &e, &sql); ui.add_space(8.0); e.lost && ui.add_enabled(idle, Button::new("Reconnect")).clicked() }).inner;
                if go { self.begin(); let _ = self.ask.send(Ask::Reconnect); }
                return;
            }
            Body::Grid(_) => {}
        }
        if self.record { Panel::right(ui.scope_id().with("record")).resizable(true).default_size(380.0).min_size(240.0).frame(Frame::new().fill(p.side).corner_radius(6).inner_margin(12)).show(ui, |ui| self.record_view(ui, i)); }
        let it = &self.items[i];
        let idle = self.busy.is_none() && !self.cancelling;
        let mut go = None;
        Panel::bottom(ui.scope_id().with("pager")).exact_size(40.0).show_separator_line(false).frame(Frame::new().inner_margin(Margin { top: 6, ..Margin::ZERO })).show(ui, |ui| ui.horizontal(|ui| {
            let (n, rows) = (it.grid().map_or(0, |g| g.order.len()), it.rows);
            let page = it.skip / rows.max(1);
            let pages = it.pages();
            if it.paged && (it.skip > 0 || !it.complete) {
                let more = !it.complete;
                if ui.add_enabled(idle && it.skip > 0, Button::new("First")).clicked() { go = Some(0); }
                if ui.add_enabled(idle && it.skip > 0, Button::new("Previous")).clicked() { go = Some(it.skip.saturating_sub(rows)); }
                theme::dim(ui, match pages { Some(t) => format!("Page {} of {}", commas(page as u64 + 1), commas(t as u64)), None => format!("Page {}", commas(page as u64 + 1)) });
                if ui.add_enabled(idle && more, Button::new("Next")).clicked() { go = Some(it.skip + n); }
                let last = ui.add_enabled(idle && more && pages.is_some(), Button::new("Last"));
                let last = if let Some(Err(e)) = &it.total { last.on_disabled_hover_text(format!("The rows couldn't be counted. {e}")) } else { last };
                if last.clicked() { go = pages.map(|t| (t - 1) * rows); }
            }
            theme::dim(ui, if !it.paged && !it.complete { format!("The first {} only", count(n as u64, "row")) } else { it.showing() });
        }));
        if let Some(s) = go { let r = it.rows; self.open_page(s, r); }
        CentralPanel::default().frame(Frame::new().fill(p.screen).stroke(Stroke::new(1.0, p.line)).inner_margin(1)).show(ui, |ui| {
            let Item { body: Body::Grid(g), sql, .. } = &mut self.items[i] else { return };
            if g.editable.is_empty() { let ok = edit::table(sql).is_some(); g.editable = g.data.columns.iter().map(|c| ok && edit::can_edit(c)).collect(); }
            if g.show(ui) { self.record = true; let at = g.current; g.go(at); }
            if g.order.is_empty() { ui.put(ui.max_rect().shrink(60.0), Label::new(RichText::new("No rows").color(p.dim))); }
            if let Some(c) = g.edit.take() { let at = g.current; self.edit_cell(i, at, c); }
        });
    }
    /// One row, a line per column.
    fn record_view(&mut self, ui: &mut Ui, i: usize) {
        let p = palette(ui.ctx());
        let first = self.items[i].skip as u64;
        let Body::Grid(g) = &mut self.items[i].body else { return };
        let n = g.order.len();
        if n == 0 { self.record = false; return; }
        let at = g.current.min(n - 1);
        let mut to = None;
        let typing = ui.memory(|m| m.focused()).is_some_and(|f| f != ui.scope_id()) && ui.ctx().egui_wants_keyboard_input() && ui.ctx().text_edit_focused();
        if !typing { ui.input_mut(|k| {
            if k.consume_key(Modifiers::NONE, Key::ArrowLeft) { to = Some(at.saturating_sub(1)); }
            if k.consume_key(Modifiers::NONE, Key::ArrowRight) { to = Some(at + 1); }
            if k.consume_key(Modifiers::NONE, Key::Home) { to = Some(0); }
            if k.consume_key(Modifiers::NONE, Key::End) { to = Some(n - 1); }
        }); }
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Record {} of {}", commas(at as u64 + 1), commas(n as u64))).family(medium()));
            if first > 0 { theme::dim(ui, format!("row {}", commas(first + at as u64 + 1))); }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| if ui.button("Close").clicked() { self.record = false; });
        });
        ui.horizontal(|ui| {
            for (l, t, on) in [("First", 0, at > 0), ("Previous", at.saturating_sub(1), at > 0), ("Next", at + 1, at + 1 < n), ("Last", n - 1, at + 1 < n)] { if ui.add_enabled(on, Button::new(l)).clicked() { to = Some(t); } }
        });
        let d = g.data.clone();
        let row = &d.rows[g.order[at]];
        let (can, mut change) = (g.editable.clone(), None);
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| for (n, (c, v)) in d.columns.iter().zip(row).enumerate() {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal(|ui| {
                ui.label(RichText::new(&c.name).small().color(p.dim)).on_hover_text(c.type_name());
                if can.get(n).copied().unwrap_or(false) && ui.add(Button::new(RichText::new("Edit").small().color(p.accent)).frame(false).small()).on_hover_text(format!("Change {}", c.name)).clicked() { change = Some(n); }
            });
            let s = v.show();
            let long = s.chars().count() > 20_000;
            let t = match v { Value::Null => RichText::new("null").color(p.dim), _ if long => RichText::new(s.chars().take(20_000).collect::<String>() + "…"), _ => RichText::new(if s.is_empty() { " " } else { &s }) };
            ui.add(Label::new(t).wrap().selectable(true));
            if long && ui.button("Copy the whole value").clicked() { ui.ctx().copy_text(s.into_owned()); }
            ui.add_space(7.0);
        });
        if let Some(t) = to { g.go(t); }
        if let Some(c) = change { self.edit_cell(i, at, c); }
    }
    fn edit_cell(&mut self, i: usize, at: usize, col: usize) {
        if self.busy.is_some() || self.cancelling { return; }
        let it = &self.items[i];
        let (Some(g), Some(table)) = (it.grid(), edit::table(&it.sql)) else { return };
        let Some(&row) = g.order.get(at) else { return };
        let v = &g.data.rows[row][col];
        self.cell = Some(Cell { item: it.id, table, row, col, text: v.show().into_owned(), null: *v == Value::Null, focused: false, sent: None, wrong: None });
    }
    fn cell_dialog(&mut self, ctx: &Context) {
        let Some(mut c) = self.cell.take() else { return };
        let Some(d) = self.items.iter().find(|i| i.id == c.item).and_then(Item::grid).map(|g| g.data.clone()) else { return };
        let (Some(column), Some(row)) = (d.columns.get(c.col), d.rows.get(c.row)) else { return };
        let p = palette(ctx);
        let (mut go, mut no) = (false, false);
        let new = if c.null { Ok(Value::Null) } else { edit::typed(column, &c.text) };
        let sql = new.clone().and_then(|v| edit::change(&c.table, &d.columns, row, c.col, &v));
        let same = new.as_ref().is_ok_and(|v| *v == row[c.col]);
        let busy = self.busy.is_some();
        let m = Modal::new(Id::unique("sql-cell")).frame(theme::dialog(ctx)).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.heading(format!("Change {}", column.name));
            if self.system.production { ui.colored_label(p.bad, format!("{} is a production system.", self.system.title())); }
            theme::dim(ui, format!("{} in {}. It was {}.", column.type_name(), c.table, match &row[c.col] { Value::Null => "null".into(), v if v.show().is_empty() => "empty".into(), v => format!("\"{}\"", line(&v.show(), 80)) }));
            ui.add_enabled_ui(!busy, |ui| {
                ui.add_enabled_ui(!c.null, |ui| {
                    let e = if column.numeric() { TextEdit::singleline(&mut c.text) } else { { let rows = if c.text.len() > 60 { 5 } else { 1 }; TextEdit::multiline(&mut c.text).desired_rows(rows) } };
                    let r = ui.add(e.id(Id::unique("sql-cell-value")).desired_width(f32::INFINITY).margin(vec2(10.0, 7.0)));
                    if !std::mem::replace(&mut c.focused, true) && !c.null { r.request_focus(); }
                });
                if column.nullable() { ui.checkbox(&mut c.null, "Null").on_hover_text("No value at all, which isn't the same as empty text"); }
            });
            match &sql {
                Ok((_, u)) => {
                    theme::dim(ui, "This will run:");
                    ScrollArea::vertical().max_height(170.0).show(ui, |ui| ui.add(Label::new(RichText::new(u).monospace()).wrap()));
                    theme::dim(ui, format!("{} Halyard first checks that exactly one row matches.", if self.auto { "It takes effect at once and can't be undone." } else { "It waits until you commit, and can be rolled back." }));
                }
                Err(e) => { ui.colored_label(p.bad, e); }
            }
            if let Some(e) = &c.wrong { ui.add(Label::new(RichText::new(e).color(p.bad)).wrap()); }
            ui.horizontal(|ui| {
                go = ui.add_enabled_ui(!busy && !same && sql.is_ok(), |ui| primary(ui, "Change it")).inner.clicked();
                no = ui.button(if busy { "Close" } else { "Cancel" }).clicked();
                if busy { ui.spinner(); }
            });
        });
        if go { if let (Ok((check, update)), Ok(v)) = (sql, new) {
            self.begin();
            self.changing = true;
            (c.sent, c.wrong) = (Some(v), None);
            let _ = self.ask.send(Ask::Edit { run: self.run, check, update });
        } }
        // Stay open while it runs, so the answer has somewhere to go.
        if self.busy.is_some() || !(no || m.should_close()) { self.cell = Some(c); }
    }
    fn ask_values(&mut self, ctx: &Context) {
        let Some(mut a) = self.asking.take() else { return };
        let (mut go, mut no) = (false, false);
        let m = Modal::new(Id::unique("sql-values")).frame(theme::dialog(ctx)).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.heading(if a.names.len() == 1 { "Value for this query" } else { "Values for this query" });
            ScrollArea::vertical().max_height(340.0).show(ui, |ui| for (i, n) in a.names.iter().enumerate() {
                let (text, kind) = self.answers.entry(n.clone()).or_default();
                ui.horizontal(|ui| {
                    let l = theme::named_row(ui, n, 120.0);
                    let r = ui.add_enabled(*kind != edit::Kind::Null, TextEdit::singleline(text).id(Id::unique(("sql-value", i))).desired_width(150.0).margin(vec2(10.0, 7.0))).labelled_by(l.id);
                    if a.focus == Some(i) { a.focus = None; r.request_focus(); }
                    go |= r.lost_focus() && ui.input(|k| k.key_pressed(Key::Enter));
                    for (k, l) in [(edit::Kind::Text, "Text"), (edit::Kind::Number, "Number"), (edit::Kind::Null, "Null")] { ui.selectable_value(kind, k, l); }
                });
            });
            theme::dim(ui, "Text is put in quotes for you. Choose Number for a numeric column.");
            if let Some(e) = &a.wrong { ui.colored_label(palette(ui.ctx()).bad, e); }
            ui.horizontal(|ui| { go |= primary(ui, "Run").clicked(); no = ui.button("Cancel").clicked(); });
        });
        if go {
            let mut lit = BTreeMap::new();
            a.wrong = None;
            for (i, n) in a.names.iter().enumerate() {
                let (t, k) = self.answers.get(n).cloned().unwrap_or_default();
                match edit::literal(k, &t) { Ok(l) => { lit.insert(n.clone(), l); } Err(e) => { (a.wrong, a.focus) = (Some(format!("{n}: {e}")), Some(i)); break; } }
            }
            if a.wrong.is_none() { let list = a.list.iter().map(|s| edit::fill(s, |n| lit.get(n).cloned().unwrap_or_default())).collect(); return self.weigh(list); }
        }
        if !no && !m.should_close() { self.asking = Some(a); }
    }

    fn fields(&mut self, ui: &mut Ui, i: usize) {
        let it = &self.items[i];
        let Some(g) = it.grid() else { theme::dim(ui, "This statement returned no columns."); return };
        let tables = sql::tables(&it.sql);
        let owner = |c: &str| match (&tables[..], &it.details) {
            ([(s, t)], _) => s.as_ref().map_or(t.clone(), |s| format!("{s}.{t}")),
            (_, Some(d)) => d.owners.get(&c.to_uppercase()).cloned().unwrap_or_default(),
            _ => String::new(),
        };
        const W: [f32; 7] = [0.2, 0.24, 0.18, 0.11, 0.09, 0.08, 0.1];
        let cols = |v: [&str; 7], ui: &mut Ui, head: bool| {
            let c: Vec<Col> = v.iter().zip(W).enumerate().map(|(i, (t, w))| Col { right: (3..6).contains(&i), ..col(t, w) }).collect();
            theme::row(ui, &c, false, head);
        };
        cols(["Table", "Column", "Type", "Display size", "Precision", "Scale", "  Nullable"], ui, true);
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical().auto_shrink(false).show_rows(ui, theme::ROW, g.data.columns.len(), |ui, r| for c in &g.data.columns[r] {
            cols([&owner(&c.name), &c.name, c.type_name(), &commas(c.display_size() as u64), &commas(c.declared_precision() as u64), &c.scale.to_string(), if c.nullable() { "  Yes" } else { "  No" }], ui, false);
        });
    }
    fn statistics(&mut self, ui: &mut Ui, i: usize) {
        let it = &self.items[i];
        let looking = self.looking;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let mut f = vec![("Execution time", seconds(it.exec)), ("Fetch time", seconds(it.fetch)), ("Total time", seconds(it.exec + it.fetch))];
            match &it.body {
                Body::Grid(g) => {
                    f.push(("Rows fetched", commas(g.order.len() as u64)));
                    f.push(("Total rows", it.known().map_or_else(|| match &it.total { Some(Err(e)) => format!("Not counted. {e}"), _ => "Not counted".into() }, commas)));
                    f.push(("Columns", g.data.columns.len().to_string()));
                }
                Body::Message(m) => f.push(("Result", m.clone())),
                Body::Error(e) => { fault(ui, e, ""); ui.add_space(8.0); }
            }
            facts(ui, &f);
            ui.add_space(10.0);
            heading(ui, "Query");
            ui.add(Label::new(RichText::new(if it.sql.chars().count() > 500 { it.sql.chars().take(500).chain(['…']).collect() } else { it.sql.clone() }).monospace()).wrap());
            if it.grid().is_none() { return; }
            ui.add_space(10.0);
            heading(ui, "Indexes");
            match &it.details {
                None => { theme::dim(ui, if looking { "Looking them up" } else { "Waiting for the query to finish" }); }
                Some(d) if d.indexes.is_empty() => { theme::dim(ui, "This query doesn't name a table."); }
                Some(d) => for (t, r) in &d.indexes {
                    match r {
                        Err(e) => { theme::dim(ui, format!("{t}: couldn't be looked up. {e}")); }
                        Ok(v) if v.is_empty() => { theme::dim(ui, format!("{t}: no SQL indexes. Keyed logical files aren't listed here.")); }
                        Ok(v) => {
                            ui.label(RichText::new(t).family(medium()));
                            for x in v { ui.horizontal_wrapped(|ui| { ui.add_space(14.0); ui.label(&x.name); theme::dim(ui, format!("{}, on {}", x.kind, x.columns.join(", "))); }); }
                        }
                    }
                },
            }
        });
    }
    fn script_statistics(&mut self, ui: &mut Ui) {
        let Some(s) = &self.script else { return };
        let bad = s.steps.iter().filter(|s| !s.ok).count();
        let mut f = vec![("Statements run", format!("{} of {}", s.steps.len(), s.planned)), ("Succeeded", (s.steps.len() - bad).to_string()), ("Failed", bad.to_string())];
        f.push(("Total time", seconds(s.seconds.unwrap_or_else(|| s.steps.iter().map(|s| s.seconds).sum()))));
        facts(ui, &f);
    }
    fn summary(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        let Some(s) = &self.script else { return };
        const W: [f32; 4] = [0.05, 0.45, 0.4, 0.1];
        theme::row(ui, &[col("#", W[0]), col("Statement", W[1]), col("Result", W[2]), Col { right: true, ..col("Time", W[3]) }], false, true);
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut open = None;
        ScrollArea::vertical().auto_shrink(false).show_rows(ui, theme::ROW, s.steps.len(), |ui, r| for i in r {
            let x = &s.steps[i];
            let r = theme::row(ui, &[Col { color: Some(p.dim), ..col(&(i + 1).to_string(), W[0]) }, col(&line(&x.sql, 200), W[1]), Col { color: (!x.ok).then_some(p.bad), ..col(&line(&x.result, 300), W[2]) }, Col { right: true, color: Some(p.dim), ..col(&seconds(x.seconds), W[3]) }], false, false);
            let r = r.on_hover_text(if x.ok { &x.sql } else { &x.result });
            if r.clicked() { open = x.item; }
        });
        if let Some(i) = open { self.shown = i + 1; }
    }

    fn refresh_log(&mut self) { self.log_at = None; if let Err(e) = self.log.reload() { self.error = Some(format!("The query log can't be read. {e}")); } }
    fn log_view(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        let mut use_it = None;
        ui.horizontal(|ui| {
            if ui.button("Refresh").clicked() { self.refresh_log(); }
            if ui.add_enabled(!self.log.entries.is_empty(), Button::new("Clear log")).clicked() { self.clear_log = true; }
            let n = self.log.entries.len();
            let chosen = self.log_at.and_then(|i| self.log.entries.get(i)).cloned();
            if ui.add_enabled(chosen.is_some(), Button::new("Put in editor")).clicked() { use_it = chosen.as_ref().map(|e| e.sql.clone()); }
            if ui.add_enabled(chosen.is_some(), Button::new("Copy SQL")).clicked() { if let Some(e) = &chosen { ui.ctx().copy_text(e.sql.clone()); } }
            theme::dim(ui, format!("{} on {}, newest first. The last {} are kept.", count(n as u64, "statement"), self.system.title(), crate::history::KEEP));
        });
        const W: [f32; 6] = [0.15, 0.4, 0.09, 0.08, 0.08, 0.2];
        let cells = |ui: &mut Ui, v: [&str; 6], bad: bool, sel: bool, head: bool| {
            let c: Vec<Col> = v.iter().zip(W).enumerate().map(|(i, (t, w))| Col { right: i == 3 || i == 4, color: if bad { Some(p.bad) } else if i == 1 { None } else { Some(p.dim) }, ..col(t, w) }).collect();
            theme::row(ui, &c, sel, head)
        };
        cells(ui, ["Time", "SQL", "Status", "Duration", "Rows", "  Error"], false, false, true);
        ui.spacing_mut().item_spacing.y = 0.0;
        let n = self.log.entries.len();
        if n == 0 { ui.add_space(24.0); ui.vertical_centered(|ui| theme::dim(ui, "Nothing has been run yet")); }
        ScrollArea::vertical().auto_shrink(false).show_rows(ui, theme::ROW, n, |ui, r| for k in r {
            let i = n - 1 - k;
            let e = &self.log.entries[i];
            let err = format!("  {}", line(e.error.as_deref().unwrap_or(""), 200));
            let r = cells(ui, [&e.time, &line(&e.sql, 200), if e.error.is_some() { "Failed" } else { "OK" }, &seconds(e.seconds), &commas(e.rows), &err], e.error.is_some(), self.log_at == Some(i), false);
            if r.clicked() || r.secondary_clicked() { self.log_at = Some(i); }
            if r.double_clicked() { use_it = Some(e.sql.clone()); }
            r.context_menu(|ui| {
                ui.set_min_width(170.0);
                if ui.button("Put in editor").clicked() { use_it = Some(e.sql.clone()); }
                if ui.button("Copy SQL").clicked() { ui.ctx().copy_text(e.sql.clone()); }
                if let Some(x) = &e.error { if ui.button("Copy error").clicked() { ui.ctx().copy_text(x.clone()); } }
            });
        });
        if let Some(s) = use_it { self.put(&s); }
    }

    fn dialogs(&mut self, ctx: &Context) {
        self.ask_values(ctx);
        self.cell_dialog(ctx);
        let p = palette(ctx);
        if let Some(c) = &self.confirm {
            let (mut go, mut no) = (false, false);
            let m = Modal::new(Id::unique("sql-confirm")).frame(theme::dialog(ctx)).show(ctx, |ui| {
                ui.set_width(480.0);
                ui.heading(if self.system.production { format!("Run this on {}, a production system?", self.system.title()) } else { "Run this?".into() });
                ScrollArea::vertical().max_height(260.0).show(ui, |ui| for (w, s) in &c.why {
                    ui.colored_label(p.bad, format!("This {w}:"));
                    ui.add(Label::new(RichText::new(s).monospace()).wrap());
                });
                if c.list.len() > c.why.len() { theme::dim(ui, format!("It's part of a script of {}.", count(c.list.len() as u64, "statement"))); }
                if !self.auto { theme::dim(ui, "Auto-commit is off, so table changes can be rolled back until you commit. System commands can't."); }
                ui.horizontal(|ui| {
                    go = ui.add(Button::new(RichText::new(if c.list.len() > 1 { "Run the script" } else { "Run it" }).color(p.bad))).clicked();
                    no = ui.button("Don't run").clicked();
                });
            });
            if go { let l = self.confirm.take().map(|c| c.list).unwrap_or_default(); self.start(l); } else if no || m.should_close() { self.confirm = None; }
        }
        if let Some((mut name, focused)) = self.naming.take() {
            let (mut go, mut no) = (false, false);
            let exists = self.saved.queries.contains_key(name.trim());
            let m = Modal::new(Id::unique("sql-name")).frame(theme::dialog(ctx)).show(ctx, |ui| {
                ui.set_width(360.0);
                ui.heading("Save query");
                let r = theme::field(ui, "Name", &mut name, "", false);
                if !focused { r.request_focus(); }
                go = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if exists { theme::dim(ui, "A query with this name exists. Saving replaces it."); }
                ui.horizontal(|ui| {
                    go |= ui.add_enabled_ui(!name.trim().is_empty(), |ui| primary(ui, if exists { "Replace" } else { "Save" })).inner.clicked();
                    no = ui.button("Cancel").clicked();
                });
            });
            if go && !name.trim().is_empty() {
                match self.saved.put(name.trim(), self.text.trim()) { Ok(()) => self.note = Some(format!("Saved query \"{}\"", name.trim())), Err(e) => self.error = Some(e) }
            } else if !no && !m.should_close() { self.naming = Some((name, true)); }
        }
        if self.clear_log {
            let (mut go, mut no) = (false, false);
            let m = Modal::new(Id::unique("sql-clear")).frame(theme::dialog(ctx)).show(ctx, |ui| {
                ui.set_width(360.0);
                ui.heading("Clear the log?");
                theme::dim(ui, format!("This removes the record of what was run on {}. It can't be undone.", self.system.title()));
                ui.horizontal(|ui| { go = ui.add(Button::new(RichText::new("Clear log").color(p.bad))).clicked(); no = ui.button("Keep it").clicked(); });
            });
            if go { if let Err(e) = self.log.clear() { self.error = Some(e); } self.log_at = None; }
            if go || no || m.should_close() { self.clear_log = false; }
        }
    }
}
fn heading(ui: &mut Ui, s: &str) { ui.label(RichText::new(s).family(medium())); }
fn facts(ui: &mut Ui, v: &[(&str, String)]) {
    Grid_::new("facts").num_columns(2).spacing(vec2(24.0, 6.0)).show(ui, |ui| for (k, x) in v { theme::dim(ui, *k); ui.add(Label::new(x).wrap()); ui.end_row(); });
}
use eframe::egui::Grid as Grid_;
fn fault(ui: &mut Ui, e: &Fault, sql: &str) {
    let p = palette(ui.ctx());
    ui.add_space(8.0);
    ui.add(Label::new(RichText::new(&e.text).size(16.0).color(if e.cancelled { p.dim } else { p.bad })).wrap());
    if !e.help.is_empty() { ui.add_space(4.0); ui.add(Label::new(&e.help).wrap()); }
    if !sql.is_empty() { ui.add_space(6.0); ui.add(Label::new(RichText::new(line(sql, 600)).monospace().color(p.dim)).wrap()); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::database::Rows;
    /// A tab signed on to the demo.
    fn tab(production: bool) -> SqlTab {
        let d = crate::demo::start().unwrap();
        let s = System { name: "Demo".into(), host: "127.0.0.1".into(), tls: false, user: "DEMO".into(), ports: Some(d.ports), production, ..Default::default() };
        let mut t = SqlTab::open(s, false, false, &Context::default());
        t.gate.type_password("demo");
        t.sign_on();
        settle(&mut t);
        assert!(t.connected, "{:?}", t.error);
        t
    }
    fn settle(t: &mut SqlTab) { for _ in 0..1000 { t.poll(); if !t.running() { return; } std::thread::sleep(Duration::from_millis(5)); } panic!("still running") }
    fn run(t: &mut SqlTab, s: &str) { t.start(sql::statements(s).into_iter().map(|r| s[r].to_string()).collect()); settle(t); }
    #[test]
    fn changes_wait_for_a_commit() {
        let mut t = tab(false);
        assert!(t.auto);
        run(&mut t, "delete from orders where order_no = 1");
        assert!(!t.holding());
        t.toggle_auto(); settle(&mut t);
        assert!(!t.auto && !t.holding());
        run(&mut t, "select * from orders");
        assert!(!t.holding());
        run(&mut t, "delete from orders where order_no = 1");
        assert!(t.holding());
        t.end(true); settle(&mut t);
        assert!(!t.holding() && t.note.as_deref() == Some("Committed"));
        // Typed by hand, it works the same way.
        run(&mut t, "call p(); select * from orders");
        assert!(t.holding());
        run(&mut t, "rollback");
        assert!(!t.holding() && t.error.is_none());
        // With changes waiting, turning it on asks first.
        run(&mut t, "delete from orders");
        t.toggle_auto();
        assert!(t.choose && !t.auto && !t.running());
        (t.choose, _) = (false, t.end(false));
        t.then_auto = true;
        settle(&mut t);
        assert!(t.auto && !t.holding());
        assert_eq!(t.log.entries.iter().filter(|e| e.sql == "COMMIT" || e.sql == "ROLLBACK").count(), 2);
    }
    #[test]
    fn scripts_stop_at_a_failure_unless_auto() {
        let mut t = tab(true);
        assert!(!t.auto);
        let s = "delete from orders where order_no = 1; select * from missing; delete from orders";
        run(&mut t, s);
        assert_eq!(t.script.as_ref().unwrap().steps.len(), 2);
        assert!(t.holding() && t.error.as_ref().unwrap().contains("statement 2 of 3"));
        t.end(false); settle(&mut t);
        t.toggle_auto(); settle(&mut t);
        run(&mut t, s);
        assert_eq!(t.script.as_ref().unwrap().steps.len(), 3);
    }
    #[test]
    fn unjournaled_files_are_explained() {
        let mut t = tab(true);
        run(&mut t, "update oldfile set id = 2");
        assert!(!t.holding() && matches!(&t.items[0].body, Body::Error(e) if e.help.contains("journaled")));
        run(&mut t, "select * from orders; update oldfile set id = 2; select * from orders");
        assert!(t.error.as_ref().unwrap().contains("journaled") && !t.auto);
    }
    #[test]
    fn lost_changes_are_reported() {
        let mut t = tab(true);
        let cut = |t: &SqlTab| { let _ = hold(&t.link.sock).as_ref().unwrap().shutdown(Shutdown::Both); };
        run(&mut t, "delete from orders");
        cut(&t);
        run(&mut t, "select * from orders");
        assert!(t.undone == Some(LOST) && !t.holding());
        // The next connection doesn't fall back to committing at once.
        run(&mut t, "delete from orders");
        assert!(t.holding());
        // It was gone before the commit was sent, so there's no doubt
        cut(&t);
        t.end(true); settle(&mut t);
        assert!(t.undone == Some(LOST) && !t.holding() && t.error.is_some());
        // With nothing waiting, there is nothing to report.
        t.undone = None;
        run(&mut t, "select * from orders");
        cut(&t);
        run(&mut t, "select * from orders");
        assert!(t.undone.is_none());
    }
    #[test]
    fn a_closed_connection_is_replaced() {
        let mut t = tab(false);
        let ports = t.system.ports.unwrap();
        let fault = |t: &SqlTab| match &t.items[0].body { Body::Error(f) => Some(f.clone()), _ => None };
        let restart = || assert!(crate::demo::restart(&ports) > 0);
        // Nobody notices, whether it reads or changes something, as nothing was sent.
        for s in ["select * from orders", "delete from orders where order_no = 1"] { restart(); run(&mut t, s); assert!(fault(&t).is_none() && t.error.is_none(), "{s}"); }
        restart();
        t.toggle_auto(); settle(&mut t);
        assert!(!t.auto && t.error.is_none());
        t.toggle_auto(); settle(&mut t);
        // An option set in it would be missed, so that's said once, and nothing is run.
        run(&mut t, "set schema demolib");
        restart();
        run(&mut t, "delete from orders");
        let f = fault(&t).unwrap();
        assert!(f.lost && f.text.contains("so this wasn't run") && f.help.contains("SET options"), "{} {}", f.text, f.help);
        run(&mut t, "delete from orders");
        assert!(fault(&t).is_none());
        // Cut off halfway, it may have worked. It isn't sent again, nor is the rest of a script.
        crate::demo::cut(&ports, 1);
        run(&mut t, "delete from orders");
        let f = fault(&t).unwrap();
        assert!(f.lost && f.text == "The connection was lost. The system closed the connection" && f.help.contains("check whether it finished"), "{} {}", f.text, f.help);
        run(&mut t, "select * from orders");
        crate::demo::cut(&ports, 1);
        run(&mut t, "set schema demolib; delete from orders; select * from orders");
        assert!(t.script.as_ref().unwrap().steps.len() == 1 && t.error.as_ref().unwrap().contains("statement 1 of 3, because the connection was lost"), "{:?}", t.error);
    }
    #[test]
    fn stopping_early_keeps_waiting_changes() {
        let mut t = tab(true);
        run(&mut t, "delete from orders");
        t.link.stopped.store(t.run + 1, Ordering::SeqCst);
        run(&mut t, "select * from orders");
        assert!(matches!(&t.items[0].body, Body::Error(e) if e.cancelled) && t.holding() && !t.undone());
        t.end(true); settle(&mut t);
        assert!(!t.holding() && t.error.is_none());
    }
    #[test]
    fn signing_off_keeps_the_choice() {
        let mut t = tab(false);
        t.toggle_auto(); settle(&mut t);
        assert!(!t.signed_off(t.system.clone(), false).auto);
        let mut new = SqlTab::open(t.system.clone(), false, false, &Context::default());
        new.update(&System { production: true, ..t.system.clone() });
        assert!(!new.auto);
        // An open tab isn't switched under someone's work.
        t.toggle_auto(); settle(&mut t);
        t.update(&System { production: true, ..t.system.clone() });
        assert!(t.auto);
    }
    #[test]
    fn words_and_positions() {
        assert_eq!((did("insert into a", 1), did("delete from a", 1200), did("merge into a", 0)), ("1 row inserted".into(), "1,200 rows deleted".into(), "0 rows affected".into()));
        assert_eq!((seconds(0.0126), seconds(61.0), seconds(125.0)), ("0.013 s".into(), "61.0 s".into(), "2 min 05 s".into()));
        assert_eq!(line("select  a\n from   b", 50), "select a from b");
        let s = "é select É";
        assert_eq!(matches(s, "É"), [0..2, 10..12]);
        assert_eq!((char_at(s, 10), byte_at(s, 9), byte_at(s, 99)), (9, 10, 12));
        assert!(matches("aaa", "aa").len() == 1 && matches("abc", "").is_empty());
    }
    #[test]
    fn highlighting_keeps_the_text() {
        let s = "select 'é' from t -- x";
        let j = highlight(s, &theme::DARK, &matches(s, "t"), 0, 500.0);
        assert_eq!(j.text, s);
    }
    #[test]
    fn row_ranges_in_words() {
        let d = |n: usize| Arc::new(Rows { columns: vec![], rows: vec![vec![]; n], complete: false });
        let mut it = Item { id: 0, sql: "select * from a.orders".into(), body: Body::Grid(Box::new(Grid::new(d(100), 1))), skip: 100, rows: 100, complete: false, total: None, paged: true, exec: 0.0, fetch: 0.0, details: None, asked: false };
        assert_eq!((it.showing().as_str(), it.pages(), it.label().as_str()), ("Rows 101 to 200, more available", None, "ORDERS"));
        it.total = Some(Ok(5432));
        assert_eq!((it.showing().as_str(), it.pages()), ("Rows 101 to 200 of 5,432", Some(55)));
        (it.skip, it.complete) = (0, true);
        assert_eq!((it.showing().as_str(), it.pages()), ("100 rows", Some(1)));
    }
}
