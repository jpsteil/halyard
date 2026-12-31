//! Compiling a source member with the system's own commands, and reading the
//! problems the compiler wrote to its events file.
use super::{command::{self, name, quoted}, database::{Database, Failure, Kind, Outcome, Value}, source::Member};
use crate::{ebcdic, net::{Error, Result}};
use std::time::{Duration, Instant};

/// The usual command for a member, or nothing for a type that isn't compiled.
pub fn usual(m: &Member, library: &str) -> Option<String> {
    let (verb, object, more) = match m.kind.trim().to_uppercase().as_str() {
        "RPGLE" => ("CRTBNDRPG", "PGM", "DBGVIEW(*SOURCE)"),
        "SQLRPGLE" => ("CRTSQLRPGI", "OBJ", "COMMIT(*NONE) CLOSQLCSR(*ENDMOD) DBGVIEW(*SOURCE)"),
        "CLLE" | "CLP" => ("CRTBNDCL", "PGM", "DBGVIEW(*SOURCE)"),
        "CBLLE" => ("CRTBNDCBL", "PGM", "DBGVIEW(*SOURCE)"),
        "SQLCBLLE" => ("CRTSQLCBLI", "OBJ", "COMMIT(*NONE) CLOSQLCSR(*ENDMOD) DBGVIEW(*SOURCE)"),
        "C" | "CLE" => ("CRTBNDC", "PGM", "DBGVIEW(*SOURCE)"),
        "DSPF" => ("CRTDSPF", "FILE", ""), "PRTF" => ("CRTPRTF", "FILE", ""), "PF" => ("CRTPF", "FILE", ""), "LF" => ("CRTLF", "FILE", ""),
        "CMD" => ("CRTCMD", "CMD", ""), "PNLGRP" => ("CRTPNLGRP", "PNLGRP", ""),
        _ => return None,
    };
    let library = library.trim().to_uppercase();
    let to = format!("{library}/{}", m.member);
    let runs = if verb == "CRTCMD" { format!(" PGM({to})") } else { String::new() };
    // Files with data or things built on them are never replaced.
    let replace = if matches!(verb, "CRTPF" | "CRTLF") { "" } else { " REPLACE(*YES)" };
    Some(format!("{verb} {object}({to}){runs} SRCFILE({}/{}) SRCMBR({}) OPTION(*EVENTF){replace} {more}", m.library, m.file, m.member).trim_end().into())
}

/// What a command makes.
#[derive(Clone, Debug, PartialEq)]
pub struct Object { pub library: String, pub name: String, pub kind: String }
impl std::fmt::Display for Object { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, "{}/{}", self.library, self.name) } }
/// Only commands that compile are run from here, and it must be plain what they make.
pub fn makes(cl: &str) -> std::result::Result<Object, String> {
    let cl = cl.trim().to_uppercase();
    let verb = cl.split_whitespace().next().unwrap_or_default();
    let part = |k: &str| cl.split_once(&format!(" {k}(")).and_then(|c| c.1.split_once(')')).map(|c| c.0.trim().to_string());
    let (key, kind) = match verb {
        "CRTBNDRPG" | "CRTBNDCL" | "CRTBNDCBL" | "CRTBNDC" | "CRTBNDCPP" | "CRTCLPGM" | "CRTRPGPGM" | "CRTCBLPGM" => ("PGM", "*PGM".to_string()),
        "CRTRPGMOD" | "CRTCLMOD" | "CRTCBLMOD" | "CRTCMOD" | "CRTCPPMOD" => ("MODULE", "*MODULE".into()),
        "CRTSQLRPGI" | "CRTSQLCBLI" | "CRTSQLCI" => ("OBJ", part("OBJTYPE").unwrap_or_else(|| "*PGM".into())),
        "CRTDSPF" | "CRTPRTF" | "CRTPF" | "CRTLF" => ("FILE", "*FILE".into()),
        "CRTCMD" => ("CMD", "*CMD".into()), "CRTPNLGRP" => ("PNLGRP", "*PNLGRP".into()),
        _ => return Err("Only commands that compile a member can be run here, such as CRTBNDRPG".into()),
    };
    if !["*PGM", "*MODULE", "*SRVPGM", "*FILE", "*CMD", "*PNLGRP"].contains(&kind.as_str()) { return Err(format!("{kind} isn't a type of object this can make")); }
    let of = part(key).ok_or(format!("The command needs {key}(LIBRARY/NAME)"))?;
    let (l, n) = of.split_once('/').ok_or(format!("Give the library too, as {key}(LIBRARY/NAME)"))?;
    Ok(Object { library: name(l, "library")?, name: name(n, "name")?, kind })
}

/// Something the compiler said.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem { /// 0 for a note, 10 for a warning, and more for errors.
    pub severity: u32, pub id: String, pub text: String, /// From 1. 0 means the whole member, or a line that can't be told.
    pub line: usize, pub column: usize, /// Where it is, if not in the member itself.
    pub elsewhere: Option<String> }
#[derive(Clone, Debug)]
pub struct Compiled { pub object: Object, /// What the system said, if nothing was made.
    pub failed: Option<String>, /// `None` if the compiler left no list.
    pub problems: Option<Vec<Problem>>, pub took: Duration }
pub enum Ran { /// It's there already, and nothing was done.
    Exists(Object), Done(Compiled) }

/// The libraries a compile looks in before the job's own library list. A list that
/// was picked keeps its order; the object's and the member's go first if it lacks them.
pub fn search(object: &str, source: &str, picked: &[String]) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    for l in [object, source].into_iter().filter(|l| !picked.iter().any(|p| p == l)).chain(picked.iter().map(String::as_str)) { if !v.iter().any(|x| x == l) { v.push(l.into()); } }
    v
}
/// Put libraries first in the job's library list, in their order.
pub fn look_in(d: &mut Database, libraries: &[String]) -> Result<()> {
    let there = |d: &mut Database, sql: &str| match d.run(sql, Kind::Query, 0, 1) { Ok(v) => Ok(matches!(v.first(), Some(Outcome::Rows(r)) if !r.rows.is_empty())), Err(Failure::Link(e)) => Err(e), Err(Failure::Sql(e)) => Err(Error::Host(e.to_string())) };
    // Each goes in front of the one before, so the last is added first.
    for l in libraries.iter().rev() {
        let l = name(l, "library").map_err(Error::Host)?;
        // One that's in the list already moves to the front.
        match command::run(d, &format!("RMVLIBLE LIB({l})")) { Err(Failure::Link(e)) => return Err(e), _ => {} }
        match command::run(d, &format!("ADDLIBLE LIB({l}) POSITION(*FIRST)")) {
            Ok(()) => {}
            Err(Failure::Link(e)) => return Err(e),
            // The system part of the list may have it, and then it can't be added.
            Err(Failure::Sql(e)) => if !there(d, &format!("SELECT SYSTEM_SCHEMA_NAME FROM QSYS2.LIBRARY_LIST_INFO WHERE SYSTEM_SCHEMA_NAME = {}", quoted(&l)))? { return Err(Error::Host(format!("Nothing was run: library {l} can't be used. {e}"))); }
        }
    }
    Ok(())
}
/// Run a compile. `d` should have done nothing else: its job's library list gets
/// `libraries` added, and it should be dropped afterwards.
pub fn run(d: &mut Database, m: &Member, cl: &str, libraries: &[String], replace: bool) -> Result<Ran> {
    let cl = cl.split_whitespace().collect::<Vec<_>>().join(" ");
    let object = makes(&cl).map_err(Error::Host)?;
    let upper = cl.to_uppercase();
    let keeps = upper.starts_with("CRTPF ") || upper.starts_with("CRTLF ");
    let plain = |e: Failure| match e { Failure::Sql(e) => Error::Host(e.to_string()), Failure::Link(e) => e };
    let one = |d: &mut Database, sql: &str| Ok::<_, Error>(match d.run(sql, Kind::Query, 0, 1).map_err(plain)?.into_iter().next() { Some(Outcome::Rows(r)) => r.rows.first().and_then(|r| r.first()).map(|v| v.show().trim().to_string()), _ => None });
    if keeps || !replace {
        let there = one(d, &format!("SELECT OBJNAME FROM TABLE(QSYS2.OBJECT_STATISTICS({}, {}, {})) X", quoted(&object.library), quoted(&object.kind), quoted(&object.name)))?.is_some();
        if there && keeps { return Err(Error::Host(format!("{object} is already there. Making this kind of file again means deleting it first, with any data in it, so Halyard doesn't do that."))); }
        if there { return Ok(Ran::Exists(object)); }
    }
    look_in(d, &search(&object.library, &m.library, libraries))?;
    // By the same clock as the compiler's, to tell this compile's list from an older one's.
    let began = one(d, "VALUES VARCHAR_FORMAT(CURRENT TIMESTAMP, 'YYYYMMDDHH24MISS')")?.unwrap_or_default();
    let clock = Instant::now();
    let failed = match command::run(d, &cl) {
        Ok(()) => None,
        Err(Failure::Sql(e)) => Some(e.to_string()),
        Err(Failure::Link(e)) => return Err(Error::Host(format!("The connection was lost, so check whether {object} was made. {e}"))),
    };
    let took = clock.elapsed();
    // Most use the object's library and name. CL is said to use the source's library.
    let mut places: Vec<(&str, &str)> = vec![];
    for l in [&object.library, &m.library] { for n in [&object.name, &m.member] { if !places.contains(&(l, n)) { places.push((l, n)); } } }
    let mut problems = None;
    for (l, n) in places {
        match events(d, l, n) {
            Ok(v) if stamp(&v).is_some_and(|t| t >= began.as_str()) => { problems = Some(read(&v)); break; }
            Err(Failure::Link(e)) => return Err(Error::Host(format!("{}, but the connection was lost before its messages were read. {e}", if failed.is_some() { format!("{object} wasn't made") } else { format!("{object} was made") }))),
            _ => {}
        }
    }
    Ok(Ran::Done(Compiled { object, failed, problems, took }))
}
fn events(d: &mut Database, library: &str, member: &str) -> std::result::Result<Vec<String>, Failure> {
    d.run(&format!("CREATE OR REPLACE ALIAS QTEMP.HALYARDEVF FOR \"{library}\".\"EVFEVENT\"(\"{member}\")"), Kind::Other, 0, 0)?;
    match d.run("SELECT EVFEVENT FROM QTEMP.HALYARDEVF E ORDER BY RRN(E)", Kind::Query, 0, 200_000)?.into_iter().next() {
        // The file often has no code page, so its text comes as bytes.
        Some(Outcome::Rows(r)) => Ok(r.rows.iter().filter_map(|r| r.first()).map(|v| match v { Value::Bytes(b) => ebcdic::decode(b), v => v.show().into_owned() }).collect()),
        _ => Ok(vec![]),
    }
}
fn stamp(v: &[String]) -> Option<&str> { v.iter().find_map(|l| l.strip_prefix("TIMESTAMP")).and_then(|l| l.split_whitespace().nth(1)) }

/// A file the compiler read: its number, the file and line that copied it in, and its length.
struct Read { id: u32, name: String, by: Option<usize>, at: usize, length: usize }
/// Lines a pass wrote in place of others, or left out if `to` is 0.
struct Swap { file: u32, from: (usize, usize), to: (usize, usize) }
/// One run through the source. SQL is worked out first, in passes that write a
/// new version of the source for the next to read.
#[derive(Default)]
struct Pass { writes: bool, files: Vec<Read>, open: Vec<usize>, swaps: Vec<Swap>, wrote: Option<usize>, said: Vec<(u32, Problem)> }
/// The number a pass gives the file it writes.
const WRITTEN: u32 = 999;

impl Pass {
    /// Every line that was read, copied files where they were copied in.
    fn lines(&self) -> Option<Vec<(usize, usize)>> {
        if self.files.iter().map(|f| f.length).sum::<usize>() > 2_000_000 { return None; }
        let mut out = vec![];
        // Each file being gone through, and the last line done.
        let mut todo = vec![(0, 0)];
        let mut done = vec![false; self.files.len()];
        while let Some((i, l)) = todo.pop() {
            if let Some(c) = (l > 0).then(|| (0..self.files.len()).find(|&c| !done[c] && self.files[c].by == Some(i) && self.files[c].at == l)).flatten() { done[c] = true; todo.extend([(i, l), (c, 0)]); continue; }
            if l < self.files.get(i)?.length { out.push((i, l + 1)); todo.push((i, l + 1)); }
        }
        Some(out)
    }
    /// The file and line that a line this pass wrote came from.
    fn origin(&self, line: usize) -> Option<(usize, usize)> {
        let of = |id: u32| self.files.iter().position(|f| f.id == id);
        if let Some(s) = self.swaps.iter().find(|s| s.to.0 > 0 && (s.to.0..=s.to.1).contains(&line)) { return Some((of(s.file)?, s.from.0)).filter(|o| o.1 > 0); }
        let gone = |(i, l): &(usize, usize)| self.swaps.iter().any(|s| s.to.0 == 0 && self.files[*i].id == s.file && (s.from.0..=s.from.1).contains(l));
        let kept: Vec<_> = self.lines()?.into_iter().filter(|l| !gone(l)).collect();
        let added = |before: usize| self.swaps.iter().filter(|s| s.to.0 > 0 && s.to.1 < before).map(|s| s.to.1 + 1 - s.to.0).sum::<usize>();
        // If it doesn't add up, no line is better than a wrong one.
        if self.wrote.is_some_and(|n| n != kept.len() + added(usize::MAX)) { return None; }
        kept.get(line.checked_sub(added(line) + 1)?).copied()
    }
}

/// The problems in an events file, in the order of their lines.
fn read(v: &[String]) -> Vec<Problem> {
    let mut passes: Vec<Pass> = vec![];
    let mut rows = v.iter().peekable();
    while let Some(row) = rows.next() {
        let mut rest = row.as_str();
        // Fields are apart by blanks. Their widths aren't fixed.
        let mut next = || { let s = rest.trim_start(); let (a, b) = s.split_at(s.find(' ').unwrap_or(s.len())); rest = b; a };
        let key = next();
        next();
        if key == "PROCESSOR" { passes.push(Pass { writes: next().parse() == Ok(WRITTEN), ..Default::default() }); continue; }
        if passes.is_empty() { if matches!(key, "FILEID" | "ERROR") { passes.push(Pass::default()); } else { continue; } }
        let Some(p) = passes.last_mut() else { continue };
        let mut number = || next().parse::<usize>().unwrap_or(0);
        match key {
            "FILEID" => {
                let (id, at) = (number() as u32, number());
                number();
                let mut name = rest.trim_start().to_string();
                while let Some(more) = rows.next_if(|r| r.starts_with("FILEIDCONT")) { name.push_str(more.get(28..).unwrap_or_default()); }
                // A time and a flag come last.
                let name = name.trim_end().rsplitn(3, ' ').nth(2).unwrap_or_default().trim().to_string();
                if id != WRITTEN { let by = p.open.last().copied(); p.open.push(p.files.len()); p.files.push(Read { id, name, by, at, length: 0 }); }
            }
            "FILEEND" => {
                let (id, length) = (number() as u32, number());
                if id == WRITTEN { p.wrote = Some(length); }
                else if let Some(at) = p.open.iter().rposition(|&i| p.files[i].id == id) { let i = p.open[at]; p.files[i].length = length; p.open.truncate(at); }
            }
            "EXPANSION" => { let (file, a, b, _, c, d) = (number() as u32, number(), number(), number(), number(), number()); p.swaps.push(Swap { file, from: (a, b), to: (c, d) }); }
            "ERROR" => {
                let file = number() as u32;
                (number(), number());
                let (line, column) = (number(), number());
                (number(), number());
                let id = next().to_string();
                next();
                let severity = next().parse().unwrap_or(0);
                next();
                p.said.push((file, Problem { severity, id, text: rest.trim().into(), line, column, elsewhere: None }));
            }
            _ => {}
        }
    }
    let mut out: Vec<Problem> = vec![];
    for n in 0..passes.len() {
        for (file, said) in &passes[n].said {
            // Names SQL adds for itself, which nobody wrote.
            if said.severity == 0 && said.text.starts_with("The name or indicator SQ") { continue; }
            let mut q = said.clone();
            let (mut n, mut at) = (n, passes[n].files.iter().position(|f| f.id == *file).unwrap_or(0));
            // Back through the passes that wrote what this one read.
            while at == 0 && n > 0 && passes[n - 1].writes {
                n -= 1;
                match (q.line > 0).then(|| passes[n].origin(q.line)).flatten() { Some((f, l)) => (at, q.line) = (f, l), None => (q.line, q.column) = (0, 0) }
            }
            if at > 0 { q.elsewhere = Some(passes[n].files[at].name.clone()); }
            if !out.contains(&q) { out.push(q); }
        }
    }
    out.sort_by_key(|q| (q.elsewhere.is_some(), q.line, std::cmp::Reverse(q.severity)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn lines(s: &str) -> Vec<String> { s.lines().map(|l| l.trim_start().to_string()).collect() }
    fn brief(v: &[Problem]) -> Vec<(usize, usize, &str, u32, Option<&str>)> { v.iter().map(|q| (q.line, q.column, q.id.as_str(), q.severity, q.elsewhere.as_deref())).collect() }
    #[test]
    fn commands_follow_the_type() {
        let m = |k: &str| Member { library: "SRC".into(), file: "QSRC".into(), member: "ONE".into(), kind: k.into() };
        assert_eq!(usual(&m("rpgle"), "lib").unwrap(), "CRTBNDRPG PGM(LIB/ONE) SRCFILE(SRC/QSRC) SRCMBR(ONE) OPTION(*EVENTF) REPLACE(*YES) DBGVIEW(*SOURCE)");
        assert_eq!(usual(&m("CMD"), "LIB").unwrap(), "CRTCMD CMD(LIB/ONE) PGM(LIB/ONE) SRCFILE(SRC/QSRC) SRCMBR(ONE) OPTION(*EVENTF) REPLACE(*YES)");
        assert!(!usual(&m("PF"), "LIB").unwrap().contains("REPLACE") && usual(&m("TXT"), "LIB").is_none());
        for k in ["RPGLE", "SQLRPGLE", "CLLE", "CBLLE", "SQLCBLLE", "C", "DSPF", "PRTF", "PF", "LF", "CMD", "PNLGRP"] { assert_eq!(makes(&usual(&m(k), "LIB").unwrap()).unwrap().to_string(), "LIB/ONE", "{k}"); }
        assert_eq!(makes("crtsqlrpgi obj(a/b) objtype(*module)").unwrap().kind, "*MODULE");
        for bad in ["DLTLIB LIB(A)", "CRTBNDRPG PGM(ONE)", "CRTBNDRPG PGM(*CURLIB/ONE)", "CRTBNDRPG", "", "CRTSQLRPGI OBJ(A/B) OBJTYPE(X'Y)"] { assert!(makes(bad).is_err(), "{bad}"); }
    }
    #[test]
    fn a_picked_list_keeps_its_order() {
        let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(search("OBJ", "SRC", &[]), s(&["OBJ", "SRC"]));
        assert_eq!(search("OBJ", "OBJ", &s(&["A", "B"])), s(&["OBJ", "A", "B"]));
        assert_eq!(search("OBJ", "SRC", &s(&["A", "SRC", "OBJ"])), s(&["A", "SRC", "OBJ"]));
    }
    #[test]
    fn reads_what_the_compiler_said() {
        let v = lines("TIMESTAMP  0 20230524115628
            PROCESSOR  0 000 1
            FILEID     0 001 000000 026 LIAMA/QRPGLESRC(EMPLOYEES) 20230516152429 0
            FILEID     0 002 000003 012 LIAMA/QRPGL
            FILEIDCONT 0 002 000003 000 ESRC(COPIED) 20230516152429 0
            ERROR      0 002 1 000004 000004 007 000004 010 RNF7030 S 30 033 The name or indicator X is not defined.
            FILEEND    0 002 000009
            ERROR      0 001 1 000044 000044 000 000044 000 SQL1001 S 30 048 External file definition for EMPLOYEE not found.
            ERROR      0 001 1 000002 0000000002 0000001001 000002 000 CPD0791 I 00 116 No labels used in program.
            FILEEND    0 001 000151");
        assert_eq!(stamp(&v), Some("20230524115628"));
        let q = read(&v);
        assert_eq!(brief(&q), [(2, 1001, "CPD0791", 0, None), (44, 0, "SQL1001", 30, None), (4, 7, "RNF7030", 30, Some("LIAMA/QRPGLESRC(COPIED)"))]);
        assert_eq!(q[1].text, "External file definition for EMPLOYEE not found.");
        assert!(read(&[]).is_empty() && stamp(&[]).is_none() && read(&lines("ERROR\nFILEID\nEXPANSION 0\nJUNK 1 2")).len() == 1);
    }
    #[test]
    fn lines_go_back_to_what_was_written() {
        // Twelve lines, with a file of three copied in after line 2. SQL on line 5
        // becomes three lines, and line 8 is left out.
        let v = |errors: &str| lines(&format!("PROCESSOR  0 999 1
            FILEID     0 999 000000 010 QTEMP/T(A) 20230524115628 0
            FILEID     0 001 000000 010 L/S(A) 20230524115628 0
            FILEID     0 002 000002 010 L/S(B) 20230524115628 0
            FILEEND    0 002 000003
            EXPANSION  0 001 000005 000005 999 000009 000011
            EXPANSION  0 001 000008 000008 000 000000 000000
            ERROR      0 001 1 000005 000005 001 000005 001 SQL0104 S 30 001 a
            FILEEND    0 001 000012
            FILEEND    0 999 000017
            PROCESSOR  0 000 1
            FILEID     0 001 000000 010 QTEMP/T(A) 20230524115628 1
            {errors}
            FILEEND    0 001 000017"));
        let at = |n: usize| { let q = read(&v(&format!("ERROR      0 001 1 {n:06} {n:06} 003 {n:06} 003 RNF1 S 30 001 b"))); let q = q.into_iter().find(|q| q.id == "RNF1").unwrap(); (q.line, q.elsewhere) };
        let b = || Some("L/S(B)".to_string());
        assert_eq!([1, 2, 3, 5, 6, 8, 10, 12, 13, 14, 17].map(at), [(1, None), (2, None), (1, b()), (3, b()), (3, None), (5, None), (5, None), (6, None), (7, None), (9, None), (12, None)]);
        assert_eq!(at(18), (0, None));
        assert_eq!(brief(&read(&v("")))[0], (5, 1, "SQL0104", 30, None));
        // One that doesn't add up has no line rather than a wrong one.
        let odd: Vec<String> = v("ERROR      0 001 1 000014 000014 003 000014 003 RNF1 S 30 001 b").iter().map(|l| l.replace("999 000017", "999 000020")).collect();
        assert_eq!(brief(&read(&odd))[0], (0, 0, "RNF1", 30, None));
    }
}
