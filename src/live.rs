//! What the web console asks of a system: its lists, a command's prompts, and
//! running commands. The browser names a list or gives a command; it never sends SQL.
use crate::host::command::{self, quoted};
use crate::host::database::{Canceller, Database, Failure, Kind, Outcome, Rows};
use crate::host::files::Files;
use crate::net::Error;
use crate::present;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

/// How the console reaches the system, with a sign-on that Halyard already has.
pub trait Reach: Send + Sync {
    fn user(&self) -> String;
    fn database(&self) -> Result<Database, Error>;
    fn files(&self) -> Result<Files, Error>;
}

/// Most rows of a list, lines of output and bytes of a command's description.
const MOST_ROWS: usize = 5000;
const MOST_NAMES: usize = 1000;
const MOST_LINES: usize = 20_000;
const MOST_XML: usize = 8 << 20;
/// Connections kept for the next list.
const IDLE: usize = 3;

/// A list that the console can show, from `web/lists.txt`.
struct List { name: &'static str, asks: Vec<(&'static str, &'static str)>, sql: String, /// Needs the job that commands run in.
    job: bool, about: Value }
fn lists() -> &'static [List] {
    static ALL: OnceLock<Vec<List>> = OnceLock::new();
    ALL.get_or_init(|| include_str!("../web/lists.txt").split("\n@ ").skip(1).map(|part| {
        let mut lines = part.lines();
        let name = lines.next().unwrap_or_default().trim();
        let all: Vec<(&str, &str)> = lines.filter_map(|l| l.split_once(": ")).collect();
        let one = |k: &str| all.iter().find(|x| x.0 == k).map_or("", |x| x.1);
        let pairs = |s: &'static str| s.split(';').filter(|s| !s.is_empty()).filter_map(|s| s.split_once('=')).collect::<Vec<_>>();
        let asks: Vec<(&str, &str, &str)> = pairs(one("ask")).into_iter().map(|(n, v)| { let (v, kind) = v.split_once('=').unwrap_or((v, "name")); (n, v, kind) }).collect();
        let about = json!({
            "columns": one("columns").split('|').collect::<Vec<_>>(), "key": pairs(one("key")), "create": one("new"),
            "actions": one("do").split_whitespace().collect::<Vec<_>>(), "filter": one("filter"),
            "open": all.iter().filter(|x| x.0 == "open").filter_map(|x| x.1.split_once('=')).collect::<Vec<_>>(),
            "ask": asks.iter().map(|a| json!({ "name": a.0, "value": a.1, "kind": a.2 })).collect::<Vec<_>>(),
        });
        List { name, asks: asks.iter().map(|a| (a.0, a.2)).collect(), sql: dates(one("sql")), job: one("job") == "yes", about }
    }).collect())
}
/// `TS(x)` is a date and time as people read it.
fn dates(sql: &str) -> String {
    let mut parts = sql.split("TS(");
    let mut out = parts.next().unwrap_or_default().to_string();
    for p in parts {
        // The end of some other function's name.
        if out.ends_with(|c: char| c.is_alphanumeric() || c == '_') { out += "TS("; out += p; continue; }
        let (x, rest) = p.split_once(')').unwrap_or((p, ""));
        out += &format!("VARCHAR_FORMAT({x}, 'YYYY-MM-DD HH24:MI:SS'){rest}");
    }
    out
}
/// Which list a statement is for, and how many columns it has. For the demo system.
pub(crate) fn which(sql: &str) -> Option<(&'static str, usize)> {
    lists().iter().find(|l| sql.starts_with(l.sql.split(":1").next().unwrap_or_default()) && (!l.asks.is_empty() || l.sql == sql)).map(|l| (l.name, l.about["columns"].as_array().map_or(0, Vec::len)))
}
/// The lists as the pages need them, without their SQL.
pub fn about() -> Value { Value::Object(lists().iter().map(|l| (l.name.to_string(), l.about.clone())).collect()) }

/// A value the page gave for a list, ready to go in its SQL.
fn given(kind: &str, name: &str, v: &str) -> Result<String, String> {
    let v = v.trim();
    let bad = || Err(format!("\"{v}\" can't be used for {}", name.to_lowercase()));
    if v.is_empty() { return Err(format!("Fill in {} first", name.to_lowercase())); }
    if v.chars().any(char::is_control) { return bad(); }
    match kind {
        "number" => match v.parse::<u32>() { Ok(n) if (1..=9999).contains(&n) => Ok(n.to_string()), _ => bad() },
        "path" => if v.starts_with('/') && v.chars().count() <= 1024 { Ok(quoted(if v.len() > 1 { v.trim_end_matches('/') } else { v })) } else { bad() },
        "job" => { let p: Vec<&str> = v.split('/').collect(); if p.len() == 3 && p[0].len() == 6 && p[0].bytes().all(|b| b.is_ascii_digit()) && p[1..].iter().all(|n| (1..=10).contains(&n.chars().count())) { Ok(quoted(v)) } else { bad() } }
        _ => { let v = v.to_uppercase(); if v.chars().count() <= 10 && v.chars().all(|c| c.is_alphanumeric() || "#@$_.*".contains(c)) { Ok(quoted(&v)) } else { bad() } }
    }
}
fn filled(l: &List, values: &[String]) -> Result<String, String> {
    let values: Vec<String> = l.asks.iter().enumerate().map(|(i, (name, kind))| given(kind, name, values.get(i).map_or("", String::as_str))).collect::<Result<_, _>>()?;
    // In one pass, so a value that looks like another's place stays as it is.
    let (mut out, mut rest) = (String::new(), l.sql.as_str());
    while let Some(i) = rest.find(':') {
        out += &rest[..i];
        rest = &rest[i + 1..];
        match rest.chars().next().and_then(|c| c.to_digit(10)).and_then(|n| values.get((n as usize).wrapping_sub(1))) { Some(v) => { out += v; rest = &rest[1..]; } None => out.push(':') }
    }
    Ok(out + rest)
}

/// Why something didn't happen.
#[derive(Debug, PartialEq)]
pub enum No { /// As the system or Halyard says it.
    Said(String), /// It should be asked about first, and this is why.
    Ask(&'static str), /// Another command is still running.
    Busy }
impl From<String> for No { fn from(s: String) -> No { No::Said(s) } }
impl From<Error> for No { fn from(e: Error) -> No { No::Said(e.to_string()) } }
impl From<Failure> for No { fn from(e: Failure) -> No { No::Said(e.to_string()) } }
type Answer = Result<Value, No>;

fn hold<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }
fn rows(v: Vec<Outcome>) -> Rows { v.into_iter().find_map(|o| match o { Outcome::Rows(r) => Some(r), _ => None }).unwrap_or_default() }
fn shown(r: &Rows) -> Vec<Vec<String>> { r.rows.iter().map(|r| r.iter().map(|v| v.show().trim_end().to_string()).collect()).collect() }
fn ask(d: &mut Database, sql: &str, most: usize) -> Result<Rows, Failure> { Ok(rows(d.run(sql, Kind::Query, 0, most)?)) }

/// Whether this is IBM i itself, by what only it says. Other things can speak its protocols.
pub fn is_ibm_i(d: &mut Database) -> Result<bool, Error> {
    match ask(d, "SELECT OS_NAME FROM SYSIBMADM.ENV_SYS_INFO", 1) {
        Ok(r) => Ok(shown(&r).first().and_then(|r| r.first()).is_some_and(|n| n.trim().eq_ignore_ascii_case("IBM i"))),
        Err(Failure::Sql(_)) => Ok(false),
        Err(Failure::Link(e)) => Err(e),
    }
}

pub struct Live {
    reach: Box<dyn Reach>, idle: Mutex<Vec<Database>>,
    /// The job commands run in. Kept, as they can change its library list or use QTEMP.
    work: Mutex<Option<Database>>,
    running: Mutex<Option<Canceller>>, described: Mutex<HashMap<String, Arc<str>>>,
    /// Whether the user may use each command that was asked about.
    usable: Mutex<HashMap<String, bool>>,
    /// Whether the user's profile has limited capability (LMTCPB).
    limited: OnceLock<bool>,
}
impl Live {
    pub fn new(reach: Box<dyn Reach>) -> Live { Live { reach, idle: Default::default(), work: Default::default(), running: Default::default(), described: Default::default(), usable: Default::default(), limited: Default::default() } }
    pub fn user(&self) -> String { self.reach.user().to_uppercase() }

    /// Read something, on a connection of its own so a slow list doesn't hold up another.
    fn read<T>(&self, mut job: impl FnMut(&mut Database) -> Result<T, Failure>) -> Result<T, No> {
        let kept = hold(&self.idle).pop();
        let mut d = match kept.and_then(|mut d| (!d.ended()).then_some(d)) { Some(d) => d, None => self.reach.database()? };
        let r = job(&mut d);
        if matches!(r, Ok(_) | Err(Failure::Sql(_))) { let mut i = hold(&self.idle); if i.len() < IDLE { i.push(d); } }
        Ok(r?)
    }
    pub fn list(&self, name: &str, values: &[String]) -> Answer {
        let l = lists().iter().find(|l| l.name == name).ok_or_else(|| format!("There's no list called {name}"))?;
        let sql = filled(l, values)?;
        let r = if l.job {
            let Ok(mut work) = self.work.try_lock() else { return Err(No::Busy) };
            ask(self.working(&mut work)?, &sql, MOST_ROWS)?
        } else {
            self.read(|d| {
                let r = ask(d, &sql, MOST_ROWS)?;
                // The system counts processor use from when this connection last said to, so each
                // look at it starts the next. Without that it's still an average, over longer.
                if name == "home/figures" && let Err(Failure::Link(e)) = ask(d, "SELECT ELAPSED_TIME FROM TABLE(QSYS2.SYSTEM_STATUS(RESET_STATISTICS => 'YES')) X", 1) { return Err(Failure::Link(e)); }
                Ok(r)
            })?
        };
        Ok(json!({ "rows": shown(&r), "complete": r.complete }))
    }

    /// The connection for commands, made again if the last one is gone.
    fn working<'a>(&self, work: &'a mut Option<Database>) -> Result<&'a mut Database, No> {
        if work.as_mut().is_some_and(Database::ended) { *work = None; }
        if work.is_none() { *work = Some(self.reach.database()?); }
        work.as_mut().ok_or_else(|| No::Busy)
    }

    /// A command's prompts, defaults and rules, as the system keeps them, in XML.
    pub fn describe(&self, name: &str) -> Result<Arc<str>, No> {
        let (library, name) = name.split_once('/').unwrap_or(("*LIBL", name));
        let library = if library == "*LIBL" { library.into() } else { command::name(library, "library")? };
        let name = command::name(name, "command")?;
        let key = format!("{library}/{name}");
        if let Some(x) = hold(&self.described).get(&key) { return Ok(x.clone()); }
        let mut id = [0u8; 12];
        getrandom::fill(&mut id).map_err(|e| e.to_string())?;
        let at = format!("/tmp/halyard-{}", id.iter().map(|b| format!("{b:02x}")).collect::<String>());
        let cl = description(&name, &library, &at);
        let made = self.read(|d| { let r = command::run(d, &cl); if let Err(Failure::Sql(e)) = &r { let t = e.to_string(); let why = command::reasons(d, &t); return Ok(Err(format!("{t}{why}"))); } r.map(Ok) })?;
        let mut files = self.reach.files()?;
        let mut b = vec![];
        let got = made.and_then(|_| files.read(&at, None, |x| { b.extend_from_slice(x); Ok(b.len() <= MOST_XML) }).map_err(|e| e.to_string()));
        let _ = files.delete_file(&at);
        got.map_err(|e| format!("The system didn't describe {name}. {e}"))?;
        let x: Arc<str> = String::from_utf8_lossy(&b).trim_start_matches('\u{feff}').trim_end_matches('\0').into();
        if b.len() > MOST_XML || !x.trim_start().starts_with('<') { return Err(No::Said(format!("The system's description of {name} couldn't be read"))); }
        hold(&self.described).insert(key, x.clone());
        Ok(x)
    }

    /// What a change command finds set now, as it would say it itself.
    pub fn present(&self, name: &str, given: &Value) -> Answer {
        let Some(e) = present::of(name) else { return Ok(json!({})) };
        let mut keys = vec![];
        for (k, kind) in &e.keys { match present::key(kind, given[*k].as_str().unwrap_or_default()) { Some(k) => keys.push((k, *kind)), None => return Ok(json!({})) } }
        // What depends on the job that commands run in has to be asked there.
        let own = keys.iter().any(|(k, kind)| *kind == "level" || match k { present::Key::Own => true, present::Key::Object { library, .. } => library.starts_with('*'), _ => false });
        let me = self.user();
        let job = |d: &mut Database| -> Result<Value, Failure> {
            let (mut values, mut what) = (vec![], String::new());
            for (k, kind) in &keys {
                match k {
                    present::Key::Ready(v) => values.extend(v.iter().cloned()),
                    present::Key::Own => {
                        let j = shown(&ask(d, "SELECT QSYS2.JOB_NAME FROM SYSIBM.SYSDUMMY1", 1)?).pop().and_then(|mut r| r.pop()).unwrap_or_default();
                        let Some(present::Key::Ready(v)) = present::key("job", &j) else { return Ok(json!({ "missing": true })) };
                        values.extend(v);
                    }
                    present::Key::Object { name, library } => {
                        let library = if !library.starts_with('*') { library.clone() } else {
                            let kind = if *kind == "*" { given["OBJTYPE"].as_str().unwrap_or_default() } else { kind };
                            let current = if library == "*CURLIB" { " WHERE L.TYPE = 'CURRENT'" } else { "" };
                            let q = format!("SELECT O.OBJLIB FROM TABLE(QSYS2.OBJECT_STATISTICS('*LIBL', {}, {})) O JOIN QSYS2.LIBRARY_LIST_INFO L ON L.SYSTEM_SCHEMA_NAME = O.OBJLIB{current} ORDER BY L.ORDINAL_POSITION FETCH FIRST 1 ROW ONLY", quoted(kind), quoted(name));
                            let Some(l) = shown(&ask(d, &q, 1)?).pop().and_then(|mut r| r.pop()) else { return Ok(json!({ "missing": true })) };
                            l
                        };
                        what = format!("{library}/{name}");
                        values.extend([quoted(name), quoted(&library)]);
                    }
                }
            }
            let r = ask(d, &e.statement(&values, &me), 2)?;
            Ok(match e.read(&r) {
                Some(v) => json!({ "values": v.into_iter().map(|(k, v)| (k.to_string(), v.into())).collect::<serde_json::Map<_, _>>(), "of": what }),
                None => json!({ "missing": true }),
            })
        };
        if !own { return self.read(job); }
        let Ok(mut work) = self.work.try_lock() else { return Err(No::Busy) };
        Ok(job(self.working(&mut work)?)?)
    }

    /// Names to choose from for a prompt: each with its library, if that matters, and what it says about itself.
    pub fn names(&self, of: &Value) -> Answer {
        let say = |k: &str| of[k].as_str().unwrap_or_default().trim().to_uppercase();
        let (kind, library, file) = (say("kind"), say("library"), say("file"));
        // A generic name ends in a star.
        let start = say("start").trim_end_matches('*').to_string();
        if start.chars().count() > 40 || start.chars().any(char::is_control) { return Ok(json!({ "rows": [], "complete": true })); }
        let begins = |c: &str| if start.is_empty() { String::new() } else { format!(" AND UPPER(LEFT({c}, {})) = {}", start.chars().count(), quoted(&start)) };
        let listed = library.is_empty() || library.starts_with('*');
        let mut near = false;
        let sql = match kind.as_str() {
            "SYSVAL" => format!("SELECT SYSTEM_VALUE_NAME, '', TEXT_DESCRIPTION FROM QSYS2.SYSTEM_VALUE_INFO WHERE 1 = 1{} ORDER BY 1", begins("SYSTEM_VALUE_NAME")),
            "FUNCTION" => format!("SELECT FUNCTION_ID, '', COALESCE(FUNCTION_NAME, '') FROM QSYS2.FUNCTION_INFO WHERE FUNCTION_TYPE = 'ADMINISTRABLE'{} ORDER BY 1", begins("FUNCTION_ID")),
            // Typing looks for the job's own name, as the number comes first.
            "JOB" => format!("SELECT JOB_NAME, '', TRIM(JOB_STATUS) CONCAT COALESCE(' in ' CONCAT SUBSYSTEM, '') FROM TABLE(QSYS2.ACTIVE_JOB_INFO()) X WHERE JOB_TYPE <> 'SYS'{} ORDER BY SUBSTR(JOB_NAME, 8), 1", begins("JOB_NAME_SHORT")),
            "MEMBER" => {
                let file = command::name(&file, "file")?;
                let within = if listed { format!("(SELECT O.OBJLIB FROM TABLE(QSYS2.OBJECT_STATISTICS('*LIBL', '*FILE', {})) O JOIN QSYS2.LIBRARY_LIST_INFO L ON L.SYSTEM_SCHEMA_NAME = O.OBJLIB ORDER BY L.ORDINAL_POSITION FETCH FIRST 1 ROW ONLY)", quoted(&file)) } else { quoted(&command::name(&library, "library")?) };
                format!("SELECT SYSTEM_TABLE_MEMBER, '', COALESCE(PARTITION_TEXT, '') FROM QSYS2.SYSPARTITIONSTAT WHERE SYSTEM_TABLE_NAME = {} AND SYSTEM_TABLE_SCHEMA = {within}{} ORDER BY 1", quoted(&file), begins("SYSTEM_TABLE_MEMBER"))
            }
            // The library list comes first.
            "*LIB" => format!("SELECT X.OBJNAME, '', COALESCE(X.OBJTEXT, '') FROM TABLE(QSYS2.OBJECT_STATISTICS('*ALL', '*LIB')) X LEFT JOIN QSYS2.LIBRARY_LIST_INFO L ON L.SYSTEM_SCHEMA_NAME = X.OBJNAME WHERE 1 = 1{} ORDER BY CASE WHEN L.ORDINAL_POSITION IS NULL THEN 1 ELSE 0 END, 1", begins("X.OBJNAME")),
            k if k.strip_prefix('*').is_some_and(|k| (2..=7).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_alphanumeric())) => {
                let fixed = matches!(k, "*USRPRF" | "*AUTL" | "*DEVD" | "*CTLD" | "*LIND" | "*MODD" | "*COSD" | "*NWSD");
                // The system's own libraries have thousands of these, so they wait for something to look for.
                near = !fixed && listed && start.is_empty() && matches!(k, "*ALL" | "*PGM" | "*SRVPGM" | "*FILE" | "*CMD" | "*MODULE" | "*PNLGRP");
                let within = if fixed { "QSYS".into() } else if near { "*USRLIBL".into() } else if !listed { command::name(&library, "library")? } else if matches!(library.as_str(), "*CURLIB" | "*USRLIBL" | "*ALLUSR") { library.clone() } else { "*LIBL".into() };
                let generic = if !start.is_empty() && command::name(&start, "name").is_ok() { format!(", {}", quoted(&format!("{start}{}", if start.chars().count() < 10 { "*" } else { "" }))) } else { String::new() };
                format!("SELECT OBJNAME, {}, COALESCE(OBJTEXT, '') FROM TABLE(QSYS2.OBJECT_STATISTICS({}, {}{generic})) X WHERE 1 = 1{} ORDER BY 1, 2", if fixed { "''" } else { "OBJLIB" }, quoted(&within), quoted(k), begins("OBJNAME"))
            }
            _ => return Err(format!("There's no list of {kind}").into()),
        };
        // The library list is that of the job commands run in, unless it's busy with one.
        let r = match self.work.try_lock() {
            Ok(mut work) if listed => ask(self.working(&mut work)?, &sql, MOST_NAMES)?,
            _ => self.read(|d| ask(d, &sql, MOST_NAMES))?,
        };
        Ok(json!({ "rows": shown(&r), "complete": r.complete && !near, "near": near }))
    }

    /// A profile with LMTCPB(*YES) may only run commands made for it. Commands run through
    /// the database server aren't held to that by the system, so it's done here. A profile
    /// that can't be read counts as limited.
    fn limited(&self, d: &mut Database) -> Result<bool, Failure> {
        if let Some(l) = self.limited.get() { return Ok(*l); }
        let l = match ask(d, &format!("SELECT LIMIT_CAPABILITIES FROM QSYS2.USER_INFO WHERE AUTHORIZATION_NAME = {}", quoted(&self.user())), 1) {
            Ok(r) => shown(&r).pop().and_then(|mut r| r.pop()).is_none_or(|v| !matches!(v.trim(), "*NO" | "*PARTIAL")),
            Err(Failure::Sql(_)) => true,
            Err(e) => return Err(e),
        };
        Ok(*self.limited.get_or_init(|| l))
    }
    /// Which of these commands the user may not run on something, and whose it is if
    /// that's someone else. Where it can't be told, the system decides when it runs.
    pub fn may(&self, commands: &[String], given: &Value) -> Answer {
        let me = self.user();
        let of = |k: &str| given[k].as_str().unwrap_or_default();
        let (no, owner) = self.read(|d| {
            let mut no = serde_json::Map::new();
            let mut owner = String::new();
            let mut from = shown(&ask(d, "SELECT COALESCE(MAX(ORDINAL_POSITION), 0) FROM TABLE(QSYS2.JOBLOG_INFO('*')) X", 1)?).first().and_then(|r| r[0].trim().parse::<u64>().ok()).unwrap_or(0);
            let mut special: Option<Option<String>> = None;
            for c in commands.iter().take(40) {
                let Ok(c) = command::name(c.rsplit('/').next().unwrap_or_default(), "command") else { continue };
                let known = hold(&self.usable).get(&c).copied();
                let usable = match known { Some(u) => u, None => { let u = !refused(d, &format!("CHKOBJ OBJ({c}) OBJTYPE(*CMD) AUT(*USE)"), &mut from)?; hold(&self.usable).insert(c.clone(), u); u } };
                if self.limited(d)? && !open_to_limited(d, &c)? { no.insert(c, LIMITED.into()); continue; }
                if !usable { no.insert(c.clone(), format!("You aren't authorized to the {c} command").into()); continue; }
                if let Some(need) = needs_special(&c, of("JOB"), &me) {
                    if special.is_none() { special = Some(or_not(specials(d, &me))?); }
                    if let Some(Some(has)) = &special && !has.contains(need) { no.insert(c.clone(), format!("This needs {need} special authority, which you don't have").into()); }
                    continue;
                }
                let Some((key, kind, authority)) = needs(&c) else { continue };
                let kind = if kind == "*" { of("OBJTYPE") } else { kind };
                let Some(at) = object(of(key), kind) else { continue };
                let name = at.1.clone();
                if refused(d, &format!("CHKOBJ OBJ({}/{}) OBJTYPE({kind}) AUT({authority})", at.0, at.1), &mut from)? { no.insert(c.clone(), format!("You aren't authorized to do this to {name}. It needs {} authority", authority.replace(' ', " and ")).into()); }
                else if c == "CLRLIB" && or_not(nothing_to_clear(d, &name, &mut from))? { no.insert(c.clone(), format!("You aren't authorized to delete anything in {name}").into()); }
                if owner.is_empty() { owner = shown(&or_not(ask(d, &format!("SELECT OBJOWNER FROM TABLE(QSYS2.OBJECT_STATISTICS({}, {}, {})) X", quoted(&at.0), quoted(kind), quoted(&at.1)), 1))?).pop().and_then(|mut r| r.pop()).unwrap_or_default(); }
            }
            Ok((no, owner))
        })?;
        Ok(json!({ "no": no, "owner": if owner == me { "" } else { owner.as_str() } }))
    }

    /// Run a command, and say what it said and printed.
    pub fn run(&self, cl: &str, sure: bool, production: bool) -> Answer {
        let cl = cl.trim();
        if cl.is_empty() { return Err("Type a command first".to_string().into()); }
        if cl.chars().count() > 30_000 || cl.contains(['\0', '\n', '\r']) { return Err("A command has to be on one line, of up to 30,000 characters".to_string().into()); }
        if !sure && let Some(why) = crate::sql::risk(&command::sql(cl), production) { return Err(No::Ask(why)); }
        let Ok(mut work) = self.work.try_lock() else { return Err(No::Busy) };
        let d = self.working(&mut work)?;
        if self.limited(d)? && !open_to_limited(d, cl)? { return Err(No::Said(LIMITED.into())); }
        // Where the job log is now, and the system's own clock for what gets printed.
        let before = shown(&ask(d, "SELECT COALESCE(MAX(ORDINAL_POSITION), 0), VARCHAR(CURRENT TIMESTAMP) FROM TABLE(QSYS2.JOBLOG_INFO('*')) X", 1)?).pop().unwrap_or_default();
        let (from, since) = (before.first().and_then(|n| n.trim().parse::<u64>().ok()).unwrap_or(0), before.get(1).cloned().unwrap_or_default());
        // SPOOL files are stamped to the second, so ones made earlier in this one are left out by name.
        let since = second(&since);
        let old = or_not(printouts(d, &self.user(), &since))?;
        *hold(&self.running) = d.canceller();
        let r = command::run(d, cl);
        *hold(&self.running) = None;
        if let Err(Failure::Link(e)) = r { *work = None; return Err(No::Said(format!("The connection was lost, so check whether the command finished. {e}"))); }
        let messages = said(d, from).unwrap_or_default();
        let printed = if r.is_err() { vec![] } else { match printed(d, &self.user(), &since, &old, dispose(cl)) { Ok(p) => p, Err(e) => vec![json!({ "name": "", "error": format!("What it printed couldn't be read. {e}") })] } };
        let error = match r { Err(e) => Value::String(e.to_string()), Ok(()) => Value::Null };
        Ok(json!({ "ok": error.is_null(), "error": error, "messages": messages, "printed": printed }))
    }
    /// Ask the system to stop the command that's running.
    pub fn stop(&self) -> Answer {
        let Some(c) = hold(&self.running).clone() else { return Err("Nothing is running".to_string().into()) };
        c.cancel()?;
        Ok(json!({}))
    }
}
const LIMITED: &str = "Your user profile has limited capability, and this command isn't one that it may run";
/// Whether a command, by its name or with its parameters, allows users with limited
/// capability. One that can't be told for sure doesn't.
fn open_to_limited(d: &mut Database, cl: &str) -> Result<bool, Failure> {
    let first = cl.split(|c: char| c.is_whitespace() || c == '(').next().unwrap_or_default();
    let (library, name) = first.split_once('/').unwrap_or(("*LIBL", first));
    let Ok(name) = command::name(name, "command") else { return Ok(false) };
    let library = if library.eq_ignore_ascii_case("*LIBL") { "IN (SELECT SYSTEM_SCHEMA_NAME FROM QSYS2.LIBRARY_LIST_INFO)".to_string() } else if let Ok(l) = command::name(library, "library") { format!("= {}", quoted(&l)) } else { return Ok(false) };
    // Any of that name in the library list, as which one runs depends on its order.
    let r = or_not(ask(d, &format!("SELECT ALLOW_LIMITED_USER FROM QSYS2.COMMAND_INFO WHERE COMMAND_NAME = {} AND COMMAND_LIBRARY {library}", quoted(&name)), 50))?;
    Ok(!r.rows.is_empty() && shown(&r).iter().all(|r| matches!(r[0].trim(), "YES" | "*YES")))
}
/// What a command surely needs: the parameter with the object, its type and the
/// authority to it. Only what always applies, so that nothing allowed is refused.
fn needs(c: &str) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match c {
        "DLTLIB" => ("LIB", "*LIB", "*USE *OBJEXIST"), "CLRLIB" | "DSPLIB" => ("LIB", "*LIB", "*USE"), "CHGLIB" => ("LIB", "*LIB", "*OBJMGT"), "CPYLIB" => ("FROMLIB", "*LIB", "*USE"),
        "DLTOBJ" | "CHGOBJOWN" => ("OBJ", "*", "*OBJEXIST"), "MOVOBJ" | "RNMOBJ" | "CHGOBJD" | "GRTOBJAUT" | "RVKOBJAUT" => ("OBJ", "*", "*OBJMGT"),
        "DLTF" | "RMVM" => ("FILE", "*FILE", "*OBJEXIST"), "CLRPFM" => ("FILE", "*FILE", "*OBJOPR *DLT"), "CLRSAVF" => ("FILE", "*FILE", "*OBJMGT"), "CPYF" => ("FROMFILE", "*FILE", "*READ"), "DSPPFM" => ("FILE", "*FILE", "*READ"),
        "DLTPGM" => ("PGM", "*PGM", "*OBJEXIST"), "DLTSRVPGM" => ("SRVPGM", "*SRVPGM", "*OBJEXIST"), "DLTCMD" => ("CMD", "*CMD", "*OBJEXIST"), "CHGCMD" => ("CMD", "*CMD", "*OBJMGT"), "DLTBNDDIR" => ("BNDDIR", "*BNDDIR", "*OBJEXIST"), "DLTMSGF" => ("MSGF", "*MSGF", "*OBJEXIST"),
        "DLTJOBQ" => ("JOBQ", "*JOBQ", "*OBJEXIST"), "DLTOUTQ" => ("OUTQ", "*OUTQ", "*OBJEXIST"), "DLTJOBD" => ("JOBD", "*JOBD", "*OBJEXIST"), "CHGJOBD" => ("JOBD", "*JOBD", "*OBJMGT"), "DLTCLS" => ("CLS", "*CLS", "*OBJEXIST"), "CHGCLS" => ("CLS", "*CLS", "*OBJMGT"),
        "DLTSBSD" => ("SBSD", "*SBSD", "*OBJEXIST"), "CHGSBSD" => ("SBSD", "*SBSD", "*OBJMGT"), "DLTDTAARA" => ("DTAARA", "*DTAARA", "*OBJEXIST"), "DLTDTAQ" => ("DTAQ", "*DTAQ", "*OBJEXIST"), "DLTMSGQ" => ("MSGQ", "*MSGQ", "*OBJEXIST"),
        "DLTJRN" => ("JRN", "*JRN", "*OBJEXIST"), "DLTJRNRCV" => ("JRNRCV", "*JRNRCV", "*OBJEXIST"), "DLTDEVD" => ("DEVD", "*DEVD", "*OBJEXIST"), "DLTCTLD" => ("CTLD", "*CTLD", "*OBJEXIST"), "DLTLIND" => ("LIND", "*LIND", "*OBJEXIST"),
        _ => return None,
    })
}
/// The special authority a command needs, if it does here.
fn needs_special(c: &str, job: &str, me: &str) -> Option<&'static str> {
    match c {
        "CRTUSRPRF" | "CHGUSRPRF" | "DLTUSRPRF" => Some("*SECADM"),
        // One's own jobs need none.
        "HLDJOB" | "RLSJOB" | "ENDJOB" | "CHGJOB" => { let p: Vec<&str> = job.split('/').collect(); (p.len() == 3 && !p[1].eq_ignore_ascii_case(me)).then_some("*JOBCTL") }
        "PWRDWNSYS" => Some("*JOBCTL"),
        _ => None,
    }
}
/// The user's special authorities. None if they could also come from a group.
fn specials(d: &mut Database, me: &str) -> Result<Option<String>, Failure> {
    let r = ask(d, &format!("SELECT COALESCE(SPECIAL_AUTHORITIES, ''), COALESCE(GROUP_PROFILE_NAME, '*NONE') FROM QSYS2.USER_INFO WHERE AUTHORIZATION_NAME = {}", quoted(me)), 1)?;
    Ok(shown(&r).pop().filter(|r| r[1] == "*NONE").map(|r| r[0].clone()))
}
/// A library and object as a command has them.
fn object(v: &str, kind: &str) -> Option<(String, String)> {
    if !kind.strip_prefix('*').is_some_and(|k| (1..=8).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_alphanumeric())) || v.starts_with('/') { return None; }
    let (library, name) = v.rsplit_once('/').unwrap_or((if matches!(kind, "*LIB" | "*DEVD" | "*CTLD" | "*LIND") { "QSYS" } else { "*LIBL" }, v));
    let library = if matches!(library, "*LIBL" | "*CURLIB") { library.into() } else { command::name(library, "library").ok()? };
    Some((library, command::name(name, "object").ok()?))
}
/// Something that's only good to know: if the system won't say, the rest still counts.
fn or_not<T: Default>(r: Result<T, Failure>) -> Result<T, Failure> { match r { Err(Failure::Sql(_)) => Ok(T::default()), r => r } }
/// Whether the system says the user isn't authorized. Any other trouble isn't about that.
fn refused(d: &mut Database, check: &str, from: &mut u64) -> Result<bool, Failure> {
    match command::run(d, check) {
        Ok(()) => Ok(false),
        Err(Failure::Sql(_)) => {
            let r = shown(&ask(d, &format!("SELECT ORDINAL_POSITION, COALESCE(MESSAGE_ID, '') FROM TABLE(QSYS2.JOBLOG_INFO('*')) X WHERE ORDINAL_POSITION > {from} ORDER BY 1"), 200)?);
            if let Some(n) = r.last().and_then(|r| r[0].trim().parse().ok()) { *from = n; }
            Ok(r.iter().any(|r| matches!(r[1].as_str(), "CPF9802" | "CPF9820" | "CPF9822" | "CPF9830")))
        }
        Err(e) => Err(e),
    }
}
/// Clearing a library deletes what the user may delete, which can be none of it.
/// Only a small library is looked through.
fn nothing_to_clear(d: &mut Database, library: &str, from: &mut u64) -> Result<bool, Failure> {
    const MOST: usize = 30;
    let all = shown(&ask(d, &format!("SELECT OBJNAME, OBJTYPE FROM TABLE(QSYS2.OBJECT_STATISTICS({}, '*ALL', '*ALLSIMPLE')) X", quoted(library)), MOST + 1)?);
    if all.is_empty() || all.len() > MOST { return Ok(false); }
    for r in &all { let Some((_, name)) = object(&r[0], &r[1]) else { return Ok(false) }; if !refused(d, &format!("CHKOBJ OBJ({library}/{name}) OBJTYPE({}) AUT(*OBJEXIST)", r[1]), from)? { return Ok(false); } }
    Ok(true)
}
/// What the command left in the job log.
fn said(d: &mut Database, from: u64) -> Result<Vec<Value>, Failure> {
    let q = format!("SELECT COALESCE(MESSAGE_ID, ''), MESSAGE_TYPE, SEVERITY, MESSAGE_TEXT, MESSAGE_SECOND_LEVEL_TEXT FROM TABLE(QSYS2.JOBLOG_INFO('*')) X WHERE ORDINAL_POSITION > {from} AND MESSAGE_TEXT IS NOT NULL ORDER BY ORDINAL_POSITION");
    Ok(shown(&ask(d, &q, 200)?).into_iter().filter(|r| r.len() == 5 && !r[0].starts_with("SQL") && !matches!(r[1].as_str(), "REQUEST" | "COMMAND")).map(|r| json!({ "id": r[0], "type": r[1], "severity": r[2].trim().parse::<u32>().unwrap_or(0), "text": r[3], "more": crate::host::database::tidy(&r[4]) })).collect())
}
/// Whether what a command prints was only meant for a screen, and needn't be kept.
fn dispose(cl: &str) -> bool {
    let c = cl.to_uppercase();
    let name = c.split(|c: char| c.is_whitespace() || c == '(').next().unwrap_or_default().rsplit('/').next().unwrap_or_default();
    (name.starts_with("DSP") || name.starts_with("WRK")) && !c.replace(' ', "").contains("OUTPUT(*PRINT)")
}
/// The start of the second that a timestamp is in.
fn second(t: &str) -> String { t.get(..19).map_or(t.to_string(), |s| format!("{s}.000000")) }
/// This job's SPOOL files since then: name, job, number and pages.
fn printouts(d: &mut Database, user: &str, since: &str) -> Result<Vec<Vec<String>>, Failure> {
    let q = format!("SELECT SPOOLED_FILE_NAME, QUALIFIED_JOB_NAME, SPOOLED_FILE_NUMBER, TOTAL_PAGES FROM TABLE(QSYS2.SPOOLED_FILE_INFO(USER_NAME => {1}, STARTING_TIMESTAMP => TIMESTAMP({0}))) X WHERE CREATION_TIMESTAMP >= TIMESTAMP({0}) AND (QUALIFIED_JOB_NAME = QSYS2.JOB_NAME OR JOB_NAME = 'QPRTJOB') ORDER BY CREATION_TIMESTAMP, SPOOLED_FILE_NUMBER FETCH FIRST 200 ROWS ONLY", quoted(since), quoted(user));
    Ok(shown(&ask(d, &q, 200)?))
}
/// The SPOOL files the command made. Without a screen, that's where the system shows things.
fn printed(d: &mut Database, user: &str, since: &str, old: &[Vec<String>], dispose: bool) -> Result<Vec<Value>, Failure> {
    let mut out = vec![];
    for f in printouts(d, user, since)?.into_iter().filter(|f| !old.iter().any(|o| o[..3] == f[..3])).take(5) {
        let [name, job, number, pages] = <[String; 4]>::try_from(f).unwrap_or_default();
        if !number.trim().bytes().all(|b| b.is_ascii_digit()) { continue; }
        let q = format!("SELECT SPOOLED_DATA FROM TABLE(SYSTOOLS.SPOOLED_FILE_DATA(JOB_NAME => {}, SPOOLED_FILE_NAME => {}, SPOOLED_FILE_NUMBER => {})) X ORDER BY ORDINAL_POSITION", quoted(&job), quoted(&name), number.trim());
        let mut entry = json!({ "name": name, "job": job, "number": number.trim(), "pages": pages.trim(), "kept": true });
        match ask(d, &q, MOST_LINES) {
            Ok(r) => {
                entry["lines"] = shown(&r).into_iter().map(|mut l| if l.is_empty() { String::new() } else { l.swap_remove(0) }).collect::<Vec<_>>().into();
                entry["complete"] = r.complete.into();
                if dispose && r.complete && !r.rows.is_empty() && command::run(d, &format!("DLTSPLF FILE({name}) JOB({job}) SPLNBR({})", number.trim())).is_ok() { entry["kept"] = false.into(); }
            }
            Err(Failure::Sql(e)) => entry["error"] = e.to_string().into(),
            Err(e) => return Err(e),
        }
        out.push(entry);
    }
    Ok(out)
}
/// The call that writes a command's description to a file. The path goes in the
/// form that the system's own programs use, whose numbers can't be typed as text.
fn description(name: &str, library: &str, at: &str) -> String {
    let path: String = crate::ebcdic::encode(at).iter().map(|b| format!("{b:02X}")).collect();
    let hex = format!("00000025{}{:08X}6140{}{path}", "00".repeat(12), at.len(), "00".repeat(10));
    format!("CALL PGM(QSYS/QCDRCMDD) PARM('{name:<10}{library:<10}' X'{hex}' 'DEST0200' X'00000000' 'CMDD0200' X'0000000000000000')")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lists_match_the_pages() {
        let v: Value = serde_json::from_slice(include_bytes!("../web/catalogue.json")).unwrap();
        let pages: Vec<String> = v["areas"].as_array().unwrap().iter().flat_map(|a| a["pages"].as_array().unwrap().iter().map(move |p| format!("{}/{}", a["id"].as_str().unwrap(), p["id"].as_str().unwrap()))).collect();
        assert!(lists().len() > 60);
        for l in lists() {
            assert!(l.name.starts_with("job/") || l.name.starts_with("home/") || pages.iter().any(|p| p == l.name), "{}", l.name);
            assert!(l.sql.starts_with("SELECT ") && !l.sql.contains("TS(") && crate::sql::risk(&l.sql, true).is_none(), "{}", l.name);
            assert_eq!(l.sql.contains(":1"), !l.asks.is_empty(), "{}", l.name);
            for c in l.about["actions"].as_array().unwrap().iter().chain([&l.about["create"]]).filter_map(Value::as_str).filter(|c| !c.is_empty()) { assert!(v["commands"][c].is_array(), "{}: {c}", l.name); }
            let n = l.about["columns"].as_array().unwrap().len();
            for k in l.about["key"].as_array().unwrap() { for i in k[1].as_str().unwrap().split('{').skip(1) { assert!(i.split('}').next().unwrap().parse::<usize>().unwrap() < n, "{}", l.name); } }
        }
        assert!(!about().to_string().contains(" FROM "));
    }
    #[test]
    fn values_stay_values() {
        let l = lists().iter().find(|l| l.name == "msg/messages").unwrap();
        let s = filled(l, &["qsysopr".into(), "QSYS".into()]).unwrap();
        assert!(s.contains("MESSAGE_QUEUE_NAME = 'QSYSOPR' AND") && s.contains("'YYYY-MM-DD HH24:MI:SS'") && !s.contains(":1"));
        assert!(filled(l, &["X' OR '1".into(), "QSYS".into()]).is_err() && filled(l, &["X".into()]).is_err());
        assert_eq!(given("path", "Folder", "/it's/").unwrap(), "'/it''s'");
        assert_eq!(given("path", "Folder", "/").unwrap(), "'/'");
        assert!(given("path", "Folder", "home").is_err() && given("number", "Hours", "1 DAYS").is_err() && given("number", "Hours", "0").is_err());
        assert_eq!(given("job", "Job", "012345/JIM/A#1").unwrap(), "'012345/JIM/A#1'");
        assert!(given("job", "Job", "12345/JIM/A").is_err());
    }
    #[test]
    fn a_command_is_described_to_a_file() {
        // This exact call was made on a 7.5 system.
        assert_eq!(description("SBMJOB", "*LIBL", "/tmp/halyard-0102030405060708090a0b0c"), "CALL PGM(QSYS/QCDRCMDD) PARM('SBMJOB    *LIBL     ' X'000000250000000000000000000000000000002561400000000000000000000061A3949761888193A881998460F0F1F0F2F0F3F0F4F0F5F0F6F0F7F0F8F0F9F081F082F083' 'DEST0200' X'00000000' 'CMDD0200' X'0000000000000000')");
    }
    #[test]
    fn files_printed_in_the_same_second_count() {
        // The command began at .731042, and the system says the file was made at .000000.
        assert_eq!(second("2027-01-02-05.21.02.731042"), "2027-01-02-05.21.02.000000");
    }
    #[test]
    fn only_screen_output_is_let_go() {
        assert!(dispose("dsplibl") && dispose("QSYS/WRKACTJOB OUTPUT(*)") && !dispose("DSPFD FILE(A) OUTPUT( *PRINT )") && !dispose("CALL DSPX") && !dispose("PRTDEVADR"));
    }
}
