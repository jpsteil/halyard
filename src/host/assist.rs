//! What an AI tool can have done on a system. Whether it may is settled before this.
use super::{command, compile::{self, Ran}, database::{Database, Failure, Outcome, Rows, Value}, download, files::Files, ifs, source::{self, Item, Member, Source}};
use crate::{net::{Error, Result}, sql};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug)]
pub enum Work {
    List(String),
    Read(Member, usize, usize),
    /// Text, the version it replaces, and the type and description of a new member.
    Write(Member, String, Option<String>, String, String),
    Edit(Member, Vec<(String, String)>),
    NewFile(String, String, u16, String),
    /// Member, library for the object, a command of its own, libraries to search, and whether to replace.
    Compile(Member, String, Option<String>, Vec<String>, bool),
    Sql(String, usize),
    Command(String, Vec<String>),
    /// For files, the folders they have to be in.
    ListFiles(String, Vec<String>),
    ReadFile(String, Vec<String>, usize, usize),
    /// Text, and the version it replaces.
    WriteFile(String, Vec<String>, String, Option<String>),
    Upload(ifs::Load, Vec<String>, bool),
    /// Copy to this computer what was found for it.
    Download(download::Found),
    /// A command, and the folder to start in.
    Shell(String, Option<String>),
}
fn no<T>(why: impl Into<String>) -> Result<T> { Err(Error::Host(why.into())) }
fn plain(e: Failure) -> Error {
    match e {
        Failure::Sql(e) => Error::Host(if e.help.trim().is_empty() { e.to_string() } else { format!("{e}\n{}", e.help.trim()) }),
        Failure::Link(e) => Error::Host(format!("The connection was lost, so check whether this worked. {e}")),
    }
}
/// Tells one text of a member from another.
fn version(text: &str) -> String { Sha256::digest(text.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect() }
/// Lines as a member holds them. A line break at the very end doesn't start another.
fn tidy(text: &str) -> String { let t = text.replace("\r\n", "\n"); t.strip_suffix('\n').unwrap_or(&t).split('\n').map(str::trim_end).collect::<Vec<_>>().join("\n") }

/// Do it. `quick` is a connection kept for reading; anything else gets one of its own.
pub fn run(w: Work, quick: &mut Option<Database>, connect: &dyn Fn() -> Result<Database>, files: &dyn Fn() -> Result<Files>) -> Result<String> {
    let mut reading = |f: &dyn Fn(&mut Database) -> Result<String>| {
        let old = quick.is_some();
        if !old { *quick = Some(connect()?); }
        let r = f(quick.as_mut().unwrap());
        if !matches!(r, Ok(_) | Err(Error::Host(_))) {
            *quick = None;
            // It may only have been idle too long.
            if old { let mut d = connect()?; let r = f(&mut d); if r.is_ok() { *quick = Some(d); } return r; }
        }
        r
    };
    match w {
        Work::List(p) => reading(&|d| {
            let (p, v) = source::list(d, &p)?;
            let (l, f) = match p.split_once('/') { Some((l, f)) => (l, Some(f)), None => (p.as_str(), None) };
            let widths = if p.is_empty() { vec![] } else { source::widths(d, l, f)? };
            let width = |n: &str| widths.iter().find(|w| w.0 == n).map(|w| w.1);
            let mut top = String::new();
            if let Some(f) = f {
                match (v.is_empty(), width(f)) {
                    (true, None) => return Ok(format!("{p} isn't there, or isn't a source file")),
                    (true, Some(w)) => return Ok(format!("{p} has no members. Its lines can have up to {w} characters")),
                    (false, Some(w)) => top = format!("{p} has lines of up to {w} characters\n\n"),
                    _ => {}
                }
            } else if v.is_empty() {
                return Ok(if p.is_empty() { "The library list is empty".into() } else if source::there(d, l)? { format!("{p} has no source files") } else { format!("{p} isn't there, or you aren't authorized to it") });
            }
            Ok(top + &v.iter().map(|i| [i.name.as_str(), &i.kind, &if i.lines > 0 { format!("{} lines", i.lines) } else if let Some(w) = width(&i.name).filter(|_| f.is_none()) { format!("lines of up to {w} characters") } else { String::new() }, &i.changed, &i.text].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ")).collect::<Vec<_>>().join("\n"))
        }),
        Work::Read(m, from, lines) => reading(&|d| {
            let s = Source::load(d, &m)?;
            let (text, kind) = (s.text(), find(d, &m)?.map(|i| i.kind).unwrap_or_default());
            let all: Vec<&str> = text.split('\n').collect();
            let first = from.max(1).min(all.len());
            let shown = &all[first - 1..(first - 1).saturating_add(lines).min(all.len())];
            let part = if shown.len() < all.len() { format!(", showing {} to {}", first, first + shown.len() - 1) } else { String::new() };
            Ok(format!("{}, type {}, version {}, {} lines of up to {} characters{part}\n\n{}", m.title(), if kind.is_empty() { "not set" } else { &kind }, version(&text), all.len(), s.width, shown.join("\n")))
        }),
        Work::Write(m, text, was, kind, about) => {
            let (text, mut d) = (tidy(&text), connect()?);
            let there = find(&mut d, &m)?;
            if there.is_none() {
                if was.is_some() { return no(format!("{} isn't there any more", m.title())); }
                if kind.is_empty() { return no("Give the new member's type, such as RPGLE"); }
                source::create_member(&mut d, &m, &kind, &about)?;
                let s = Source::load(&mut d, &m)?;
                if let Err(e) = s.save(&mut d, &text, false) {
                    let gone = connect().and_then(|mut d| source::remove(&mut d, &format!("{}/{}", m.library, m.file), &m.member));
                    return no(if gone.is_ok() { format!("The member wasn't created. {e}") } else { format!("The member was created, but its text wasn't written. {e}") });
                }
                return Ok(format!("Created {}, version {}", m.title(), version(&text)));
            }
            let s = Source::load(&mut d, &m)?;
            let now = version(&s.text());
            let Some(was) = was else { return no(format!("{} is there already. Read it first, then send its version to replace it", m.title())) };
            if now != was { return no(format!("{} has changed since you read it, so nothing was written. Read it again", m.title())); }
            save(&mut d, &s, &text)
        }
        Work::Edit(m, edits) => {
            let mut d = connect()?;
            let s = Source::load(&mut d, &m)?;
            let mut text = s.text();
            for (i, (old, new)) in edits.iter().enumerate() {
                let old = old.replace("\r\n", "\n");
                match if old.is_empty() { 0 } else { text.matches(&old).count() } {
                    1 => text = text.replacen(&old, &new.replace("\r\n", "\n"), 1),
                    n => return no(format!("Nothing was written. The old text of edit {} appears {n} times in {}, not once", i + 1, m.title())),
                }
            }
            save(&mut d, &s, &tidy(&text))
        }
        Work::NewFile(l, f, width, about) => { source::create_file(&mut connect()?, &l, &f, width, &about)?; Ok(format!("Created {l}/{f}")) }
        Work::Compile(mut m, into, own, libraries, replace) => {
            // The type decides the command, and only the list has it.
            let mut d = connect()?;
            m.kind = match find(&mut d, &m)? { Some(i) => i.kind, None => return no(format!("{} isn't there", m.title())) };
            drop(d);
            let Some(cl) = own.or_else(|| compile::usual(&m, &into)) else { return no(format!("Halyard knows no compile command for type {}", if m.kind.is_empty() { "(not set)" } else { &m.kind })) };
            match compile::run(&mut connect()?, &m, &cl, &libraries, replace)? {
                Ran::Exists(o) => no(format!("Nothing was compiled: {o} is there already. Send replace as true to replace it")),
                Ran::Done(c) => { let t = compiled(&c, &cl); if c.failed.is_some() { no(t) } else { Ok(t) } }
            }
        }
        Work::Sql(s, rows) => {
            let r = connect()?.run(&s, sql::kind(&s), 0, rows).map_err(plain)?;
            Ok(r.into_iter().map(|o| match o {
                Outcome::Changed(n) => format!("{n} rows changed"), Outcome::Done => "Done".into(),
                Outcome::Rows(r) => table(&r),
            }).collect::<Vec<_>>().join("\n"))
        }
        Work::Command(cl, libraries) => {
            let mut d = connect()?;
            compile::look_in(&mut d, &libraries)?;
            if let Err(e) = command::run(&mut d, &cl) {
                let link = matches!(e, Failure::Link(_));
                let e = plain(e);
                if link { return Err(e); }
                let t = e.to_string();
                return no(format!("{t}{}", command::reasons(&mut d, &t)));
            }
            Ok("The command ended normally".into())
        }
        Work::ListFiles(p, may) => ifs::list(&mut files()?, &p, &may),
        Work::ReadFile(p, may, from, lines) => ifs::read(&mut files()?, &p, &may, from, lines, version),
        Work::WriteFile(p, may, text, was) => ifs::write(&mut files()?, &p, &may, &text, was.as_deref(), version),
        Work::Upload(l, may, replace) => ifs::upload(&mut files()?, &l, &may, replace),
        Work::Download(f) => f.save(connect, files),
        Work::Shell(c, folder) => ifs::shell(&mut connect()?, files, &c, folder.as_deref()),
    }
}
/// Rows as JSON, short enough for an AI tool to take in.
fn table(r: &Rows) -> String {
    const WIDEST: usize = 2_000;
    const MOST: usize = 40_000;
    let (mut size, mut rows) = (0, vec![]);
    for row in &r.rows {
        let row: Vec<serde_json::Value> = row.iter().map(|v| match v {
            Value::Null => serde_json::Value::Null,
            v => { let t = v.show(); let t = t.trim_end(); let n = t.chars().count(); if n > WIDEST { format!("{}… ({n} characters in all)", t.chars().take(WIDEST).collect::<String>()).into() } else { t.into() } }
        }).collect();
        size += row.iter().map(|v| v.as_str().map_or(4, str::len) + 3).sum::<usize>();
        // One row is always shown, however long.
        if size > MOST && !rows.is_empty() { break; }
        rows.push(row);
    }
    serde_json::json!({ "columns": r.columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), "more": !r.complete || rows.len() < r.rows.len(), "rows": rows }).to_string()
}
fn save(d: &mut Database, s: &Source, text: &str) -> Result<String> {
    match s.save(d, text, false)? { Some(_) => Ok(format!("Saved {}, version {}", s.member.title(), version(text))), None => no(format!("{} was changed just now by someone else, so nothing was written. Read it again", s.member.title())) }
}
fn find(d: &mut Database, m: &Member) -> Result<Option<Item>> { Ok(source::list(d, &format!("{}/{}", m.library, m.file))?.1.into_iter().find(|i| i.name == m.member)) }
fn compiled(c: &compile::Compiled, cl: &str) -> String {
    let mut out = vec![match &c.failed { Some(e) => format!("{} wasn't made. {e}", c.object), None => format!("{} was made", c.object) }, format!("Command: {cl}")];
    match &c.problems {
        None => out.push("The compiler left no list of errors".into()),
        Some(v) => {
            let (worth, notes): (Vec<_>, Vec<_>) = v.iter().partition(|p| p.severity >= 10);
            // The first errors usually cause the rest.
            let line = |p: &&compile::Problem| format!("{}: {} {} {}", match (&p.elsewhere, p.line) { (Some(e), l) => format!("{e} line {l}"), (None, 0) => "Whole member".into(), (None, l) => format!("Line {l}, column {}", p.column) }, if p.severity >= 20 { format!("error {}", p.severity) } else if p.severity >= 10 { "warning".into() } else { "note".into() }, p.id, p.text);
            out.extend(worth.iter().take(200).map(line));
            if worth.len() > 200 { out.push(format!("And {} more", worth.len() - 200)); }
            out.extend(notes.iter().take(20).map(line));
            if notes.len() > 20 { out.push(format!("And {} more notes", notes.len() - 20)); }
        }
    }
    out.join("\n")
}
