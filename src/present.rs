//! What a change command finds set now, as the command would say it. On a 5250 screen
//! IBM's own programs fill this in, but only the system may call those, so it's read
//! with SQL instead: `present.txt` says from where.
use crate::host::command::{self, quoted};
use crate::host::database::{Rows, Value};
use std::sync::OnceLock;

pub struct Entry { pub name: &'static str, /// The parameters that say what it's about, and what kind of value each has.
    pub keys: Vec<(&'static str, &'static str)>, sql: &'static str, set: Vec<(&'static str, &'static str)> }

fn entries() -> &'static [Entry] {
    static ALL: OnceLock<Vec<Entry>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut all: Vec<Entry> = vec![];
        for part in include_str!("present.txt").split("\n@ ").skip(1) {
            let mut lines = part.lines();
            let mut e = Entry { name: lines.next().unwrap_or_default().trim(), keys: vec![], sql: "", set: vec![] };
            for (k, v) in lines.filter_map(|l| l.split_once(": ")) {
                match k {
                    "key" => e.keys = v.split_whitespace().filter_map(|k| k.split_once('=')).collect(),
                    "sql" => e.sql = v,
                    "same" => e.set = all.iter().find(|a| a.name == v).map(|a| a.set.clone()).unwrap_or_default(),
                    _ => e.set.push((k, v)),
                }
            }
            all.push(e);
        }
        all
    })
}
/// For IBM's command of this name, if there's a way to read what it changes.
pub fn of(command: &str) -> Option<&'static Entry> {
    let (library, name) = command.split_once('/').unwrap_or(("QSYS", command));
    entries().iter().find(|e| matches!(library, "QSYS" | "*LIBL") && e.name == name)
}

/// What a key's value says, ready to go in the statement.
pub enum Key { Ready(Vec<String>), /// An object, and its library if that has to be looked up.
    Object { name: String, library: String }, /// The job that commands run in.
    Own }
/// None if it doesn't name one thing, such as a generic name or nothing yet.
pub fn key(kind: &str, v: &str) -> Option<Key> {
    let v = v.trim();
    let plain = |v: &str| v.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')).map_or(v.to_string(), |v| v.replace("''", "'"));
    Some(Key::Ready(match kind {
        "name" => vec![quoted(&command::name(v, "name").ok()?)],
        // *ONLY, or not said: fine as long as there is only one.
        "number" => vec![if v.is_empty() || v.eq_ignore_ascii_case("*ONLY") { "0".into() } else { v.parse::<u32>().ok()?.to_string() }],
        "word" => { let v = v.to_uppercase(); if v.len() < 2 || v.len() > 10 || !v.starts_with('*') || !v[1..].bytes().all(|b| b.is_ascii_alphanumeric()) { return None; } vec![quoted(&v)] }
        "level" => vec![quoted(match v.to_uppercase().as_str() { "*SYS" => "SYSTEM", "*JOB" | "" => "JOB", _ => return None })],
        "function" => { let v = v.to_uppercase(); if v.is_empty() || v.len() > 30 || !v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') { return None; } vec![quoted(&v)] }
        "text" => { let v = plain(v); if v.is_empty() || v.len() > 1024 || v.chars().any(char::is_control) { return None; } vec![quoted(&v)] }
        "job" => {
            if v == "*" { return Some(Key::Own); }
            let p: Vec<String> = v.to_uppercase().split('/').map(String::from).collect();
            if p.len() != 3 || p[0].len() != 6 || !p[0].bytes().all(|b| b.is_ascii_digit()) { return None; }
            let (user, name) = (command::name(&p[1], "user").ok()?, command::name(&p[2], "job").ok()?);
            vec![quoted(&format!("{}/{user}/{name}", p[0])), quoted(&user), quoted(&name)]
        }
        k if k.starts_with('*') => {
            // A data area also says which part of it. Only all of it can be shown.
            let v = v.strip_suffix(" *ALL").unwrap_or(v);
            let (library, name) = v.split_once('/').unwrap_or(("*LIBL", v));
            let library = library.to_uppercase();
            if !matches!(library.as_str(), "*LIBL" | "*CURLIB") { command::name(&library, "library").ok()?; }
            return Some(Key::Object { name: command::name(name, "object").ok()?, library });
        }
        _ => return None,
    }))
}

impl Entry {
    /// The statement that reads it. Values go in with one pass, so one that looks like another's place stays as it is.
    pub fn statement(&self, values: &[String], me: &str) -> String {
        let (mut out, mut rest) = (String::new(), self.sql);
        while let Some(i) = rest.find(':') {
            out += &rest[..i];
            rest = &rest[i + 1..];
            if let Some(r) = rest.strip_prefix("me") { out += &quoted(me); rest = r; continue; }
            match rest.chars().next().and_then(|c| c.to_digit(10)).and_then(|n| values.get((n as usize).wrapping_sub(1))) { Some(v) => { out += v; rest = &rest[1..]; } None => out.push(':') }
        }
        out + rest
    }
    /// What each parameter is now. None unless it's about exactly one thing. An older
    /// release has fewer columns, and what needs those is left out.
    pub fn read(&self, r: &Rows) -> Option<Vec<(&'static str, String)>> {
        let [row] = r.rows.as_slice() else { return None };
        let get = |n: &str| r.columns.iter().position(|c| c.name.eq_ignore_ascii_case(n)).map(|i| &row[i]);
        let mut out: Vec<(&str, String)> = vec![];
        for (k, t) in &self.set { if !out.iter().any(|o| o.0 == *k) && let Some(v) = said(t, &get) { out.push((k, v)); } }
        Some(out)
    }
}
/// A value as a command has it, from its columns.
fn said<'a>(template: &str, get: &impl Fn(&str) -> Option<&'a Value>) -> Option<String> {
    let (mut out, mut rest) = (String::new(), template);
    while let Some((before, t)) = rest.split_once('{') {
        let (inside, after) = t.split_once('}')?;
        out += before;
        rest = after;
        let end = inside.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(inside.len());
        let (name, mut how) = inside.split_at(end);
        let value = get(name)?;
        if matches!(value, Value::Bad) { return None; }
        let mut v = value.show().trim_end().to_string();
        let (mut quote, mut library) = (false, false);
        loop {
            match how.chars().next() { Some('\'') => quote = true, Some('/') => library = true, Some(',') => v = v.replace(',', " "), _ => break }
            how = &how[1..];
        }
        if v.trim().is_empty() {
            if library { continue; }
            out += how.strip_prefix('|')?;
            continue;
        }
        // It's there, but this user may not see it.
        if v.trim() == "*NOTAVL" || v.chars().any(char::is_control) { return None; }
        if let Some((strict, pairs)) = how.strip_prefix('!').map(|p| (true, p)).or(how.strip_prefix('?').map(|p| (false, p))) {
            match pairs.split(',').filter_map(|p| p.split_once('=')).find(|p| p.0 == v.trim()) { Some(p) => v = p.1.into(), None if strict => return None, None => {} }
        }
        let special = v.strip_prefix('*').is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()));
        out += &if quote && !special { quoted(&v) } else { v.trim().to_string() };
        if library { out.push('/'); }
    }
    Some(out + rest)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn values(kind: &str, v: &str) -> Option<Vec<String>> { match key(kind, v)? { Key::Ready(v) => Some(v), _ => None } }
    #[test]
    fn every_entry_is_whole() {
        let commands: serde_json::Value = serde_json::from_slice(include_bytes!("../web/catalogue.json")).unwrap();
        assert!(entries().len() > 25);
        for e in entries() {
            assert!(commands["commands"][e.name].is_array() && !e.set.is_empty(), "{}", e.name);
            assert!(e.sql.starts_with("SELECT ") && crate::sql::risk(e.sql, true).is_none(), "{}", e.name);
            let n: usize = e.keys.iter().map(|k| match k.1 { "job" => 3, k if k.starts_with('*') => 2, k => { assert!(["name", "number", "word", "level", "function", "text"].contains(&k), "{k}"); 1 } }).sum();
            for i in 1..=9 { assert_eq!(e.sql.contains(&format!(":{i}")), i <= n && !(e.name == "CHGSPLFA" && matches!(i, 3 | 4)), "{} {i}", e.name); }
            for (k, t) in &e.set { assert!(k.len() <= 10 && t.matches('{').count() > 0 && t.matches('{').count() == t.matches('}').count(), "{} {k}", e.name); }
        }
        assert!(of("CHGUSRPRF").is_some() && of("QSYS/CHGUSRPRF").is_some() && of("MYLIB/CHGUSRPRF").is_none() && of("DSPLIB").is_none());
    }
    #[test]
    fn keys_stay_values() {
        assert_eq!(values("name", "jim").unwrap(), ["'JIM'"]);
        assert!(values("name", "X' OR '1").is_none() && values("name", "*ALL").is_none() && values("name", "AB*").is_none() && values("name", "").is_none());
        assert_eq!(values("text", "'it''s :2'").unwrap(), ["'it''s :2'"]);
        assert_eq!(values("job", "012345/jim/a#1").unwrap(), ["'012345/JIM/A#1'", "'JIM'", "'A#1'"]);
        assert!(values("job", "A").is_none() && matches!(key("job", "*"), Some(Key::Own)));
        assert!(values("number", "1 OR 1").is_none() && values("word", "*A' B").is_none() && values("level", "X").is_none() && values("function", "A'").is_none());
        assert!(matches!(key("*FILE", "a/b"), Some(Key::Object { name, library }) if name == "B" && library == "A"));
        assert!(matches!(key("*FILE", "b"), Some(Key::Object { library, .. }) if library == "*LIBL") && key("*FILE", "a/b (1 5)").is_none() && key("*DTAARA", "a/b *ALL").is_some() && key("*FILE", "a'/b").is_none());
        assert_eq!(of("CHGENVVAR").unwrap().statement(&["'a :2'".into(), "'JOB'".into()], "ME").split(" WHERE ").nth(1).unwrap(), "ENVIRONMENT_VARIABLE_NAME = 'a :2' AND ENVIRONMENT_VARIABLE_TYPE = 'JOB'");
        assert!(of("CHGPRF").unwrap().statement(&[], "ME").ends_with("= 'ME'"));
    }
    #[test]
    fn values_are_said_as_in_a_command() {
        let all = [("A", Value::Text("it's  ".into())), ("B", Value::Null), ("C", Value::Number("0".into())), ("D", Value::Text("*SYSVAL".into())), ("E", Value::Text("*NOTAVL".into())), ("F", Value::Text("*X       *Y".into())), ("G", Value::Text("LIB".into())), ("H", Value::Text("A, B".into()))];
        let get = |n: &str| all.iter().find(|a| a.0 == n).map(|a| &a.1);
        for (t, want) in [("{A'}", Some("'it''s'")), ("{A}", Some("it's")), ("{B}", None), ("{B'|*BLANK}", Some("*BLANK")), ("{B/}{D}", Some("*SYSVAL")), ("{G/}{D}", Some("LIB/*SYSVAL")), ("{D'}", Some("*SYSVAL")), ("{C?0=*NONE}", Some("*NONE")), ("{G?0=*NONE}", Some("LIB")), ("{G!0=*NONE}", None), ("{E}", None), ("{F}", Some("*X       *Y")), ("*{G}", Some("*LIB")), ("{MISSING|*NONE}", None), ("{C} {G}", Some("0 LIB")), ("{C} {B}", None), ("{H,}", Some("A  B"))] { assert_eq!(said(t, &get).as_deref(), want, "{t}"); }
    }
}
