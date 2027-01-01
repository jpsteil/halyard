//! IFS files and shell commands for AI tools. Files are kept to the folders
//! named for them; a shell command goes wherever its user's profile can.
use super::{command, database::{Database, Failure}, files::{Entry, Files}};
use crate::{net::{Error, Result}, text::{self, FileText}};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

type Said<T> = std::result::Result<T, String>;
/// The most a file can be to read or write it as text.
const MOST: u64 = 2 << 20;
/// The most characters of a file or a command's output to show.
const SHOWN: usize = 40_000;
/// The most that can be copied at once.
pub(super) const FILES: usize = 2_000;
pub(super) const BYTES: u64 = 200 << 20;

fn no<T>(why: impl Into<String>) -> Result<T> { Err(Error::Host(why.into())) }

/// A full path, spelled one way only. Nothing in it can lead back out of a folder.
pub fn clean(path: &str) -> Said<String> {
    let path = path.trim();
    let bad = |why: &str| Err(format!("\"{path}\" can't be used: {why}"));
    if !path.starts_with('/') { return bad("give the full path, starting with /"); }
    if path.chars().any(|c| c.is_control() || matches!(c, '*' | '?' | '\\')) { return bad("it has a character that isn't allowed"); }
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    if parts.iter().any(|p| matches!(p.trim(), "." | "..")) { return bad("it has . or .. in it"); }
    // Libraries have rules of their own.
    if parts.iter().any(|p| p.trim().eq_ignore_ascii_case("QSYS.LIB")) { return bad("libraries can't be reached as files"); }
    Ok(format!("/{}", parts.join("/")))
}
/// Folders as typed in the settings, with commas between.
pub fn folders(s: &str) -> Said<Vec<String>> {
    let mut v: Vec<String> = vec![];
    for f in s.split(',').filter(|f| !f.trim().is_empty()) {
        let f = clean(f)?;
        if f == "/" { return Err("Name folders inside /, not all of it".into()); }
        if !v.contains(&f) { v.push(f); }
    }
    Ok(v)
}
/// Upper and lower case are the same everywhere but in /QOpenSys.
fn same(a: &str, b: &str, exact: bool) -> bool { if exact { a == b } else { a.eq_ignore_ascii_case(b) } }
fn exact(path: &str) -> bool { path.split('/').nth(1).is_some_and(|p| p.eq_ignore_ascii_case("QOpenSys")) }
/// The one of these folders a path is in, or is.
fn home<'a>(path: &str, folders: &'a [String]) -> Option<&'a String> {
    folders.iter().find(|f| path.get(..f.len()).is_some_and(|p| same(p, f, exact(path))) && matches!(path.as_bytes().get(f.len()), None | Some(b'/')))
}
/// A path an AI tool may use, or why not.
pub fn allowed(path: &str, folders: &[String]) -> Said<String> {
    let p = clean(path)?;
    if home(&p, folders).is_some() { return Ok(p); }
    Err(if folders.is_empty() { "No folders are open to you. The user can name some in the system's settings in Halyard".into() } else { format!("You may only use files in these folders: {}", folders.join(", ")) })
}
fn above(path: &str) -> &str { path.rsplit_once('/').map_or("", |p| p.0) }

/// Finds its way about the named folders, looking at each folder once. A link
/// isn't followed, as it could lead anywhere.
struct Walk<'a> { f: &'a mut Files, folders: &'a [String], seen: HashMap<String, Vec<Entry>> }
impl Walk<'_> {
    fn at(&mut self, dir: &str) -> Result<&[Entry]> {
        if !self.seen.contains_key(dir) { let v = self.f.list(dir)?; self.seen.insert(dir.into(), v); }
        Ok(&self.seen[dir])
    }
    /// What has this path, if anything. Every folder on the way there is looked at.
    fn find(&mut self, path: &str) -> Result<Option<Entry>> {
        let Some(top) = home(path, self.folders) else { return no("That isn't in a folder you may use") };
        let (mut dir, mut found) = (path[..top.len()].to_string(), None);
        for part in path[top.len()..].split('/').filter(|p| !p.is_empty()) {
            let e = self.at(&dir)?.iter().find(|e| same(&e.name, part, exact(path))).cloned();
            dir = format!("{dir}/{part}");
            match &e { None => return Ok(None), Some(e) if e.link => return no(format!("{dir} is a link, so it isn't followed")), _ => {} }
            found = e;
        }
        Ok(found)
    }
    /// Make a folder and those above it, up to the one that was named.
    fn make(&mut self, dir: &str) -> Result<()> {
        let Some(top) = home(dir, self.folders).cloned() else { return no("That isn't in a folder you may use") };
        if self.at(&dir[..top.len()]).is_err() {
            if let Err(e) = self.f.make_folder(&dir[..top.len()]) { return no(format!("{top} can't be used, or made. {e}")); }
            self.seen.insert(dir[..top.len()].into(), vec![]);
        }
        let mut at = dir[..top.len()].to_string();
        for part in dir[top.len()..].split('/').filter(|p| !p.is_empty()) {
            let up = at.clone();
            at = format!("{at}/{part}");
            match self.find(&at)? {
                Some(e) if e.directory => {}
                Some(_) => return no(format!("{at} is a file, not a folder")),
                None => {
                    self.f.make_folder(&at).map_err(|e| Error::Host(format!("{at} wasn't made. {e}")))?;
                    self.seen.insert(at.clone(), vec![]);
                    self.seen.entry(up).or_default().push(Entry { name: part.into(), directory: true, link: false, size: 0, modified: 0 });
                }
            }
        }
        Ok(())
    }
}
fn walk<'a>(f: &'a mut Files, folders: &'a [String]) -> Walk<'a> { Walk { f, folders, seen: HashMap::new() } }

pub fn list(f: &mut Files, path: &str, folders: &[String]) -> Result<String> {
    let mut w = walk(f, folders);
    if folders.iter().all(|t| t != path) { match w.find(path)? { Some(e) if !e.directory => return no(format!("{path} is a file")), None if home(path, folders).is_some_and(|h| h.len() < path.len()) => return no(format!("{path} isn't there")), _ => {} } }
    let v = w.at(path)?;
    if v.is_empty() { return Ok(format!("{path} is empty")); }
    let mut out: Vec<String> = v.iter().take(1_000).map(|e| if e.link { format!("{}  link", e.name) } else if e.directory { format!("{}/", e.name) } else { format!("{}  {} bytes", e.name, e.size) }).collect();
    if v.len() > 1_000 { out.push(format!("And {} more", v.len() - 1_000)); }
    Ok(out.join("\n"))
}
fn bytes(f: &mut Files, path: &str, size: u64) -> Result<Vec<u8>> {
    let mut b = vec![];
    if size > 0 { f.read(path, Some(size), |d| { b.extend_from_slice(d); Ok(b.len() as u64 <= MOST) })?; }
    if b.len() as u64 > MOST { return no(format!("{path} is over 2 MB, so it can't be read whole. A shell command can show part of it")); }
    Ok(b)
}
/// A file's text, with `version` to tell it from another.
fn load(w: &mut Walk, path: &str) -> Result<Option<(FileText, String)>> {
    let Some(e) = w.find(path)? else { return Ok(None) };
    if e.directory { return no(format!("{path} is a folder")); }
    let b = bytes(w.f, path, e.size)?;
    FileText::open(b, None).map(Some).map_err(|e| Error::Host(format!("{path}: {e}")))
}
pub fn read(f: &mut Files, path: &str, folders: &[String], from: usize, lines: usize, version: impl Fn(&str) -> String) -> Result<String> {
    let Some((t, text)) = load(&mut walk(f, folders), path)? else { return no(format!("{path} isn't there")) };
    let all: Vec<&str> = text.split('\n').collect();
    let first = from.clamp(1, all.len());
    let (mut shown, mut size) = (0, 0);
    for l in all[first - 1..].iter().take(lines) { size += l.chars().count() + 1; if size > SHOWN && shown > 0 { break; } shown += 1; }
    let part = if shown < all.len() { format!(", showing {first} to {}", first - 1 + shown) } else { String::new() };
    Ok(format!("{path}, {}, version {}, {} lines{part}\n\n{}", text::encoding_name(t.encoding), version(&text), all.len(), all[first - 1..first - 1 + shown].join("\n")))
}
/// Make a file, or replace the version of one that was read.
pub fn write(f: &mut Files, path: &str, folders: &[String], new: &str, was: Option<&str>, version: impl Fn(&str) -> String) -> Result<String> {
    let mut w = walk(f, folders);
    if was.is_none() { w.make(above(path))?; }
    match (load(&mut w, path)?, was) {
        (None, None) => { f.write(path, false, 1208, new.as_bytes(), |_| {})?; Ok(format!("Created {path}, version {}", version(new))) }
        (None, Some(_)) => no(format!("{path} isn't there any more")),
        (Some(_), None) => no(format!("{path} is there already. Read it first, then send its version to replace it")),
        (Some((_, old)), Some(v)) if version(&old) != v => no(format!("{path} has changed since you read it, so nothing was written. Read it again")),
        (Some((t, _)), Some(_)) => {
            let new = new.replace("\r\n", "\n");
            let b = t.encode(&new).map_err(Error::Host)?;
            f.rewrite(path, &b[..])?;
            Ok(format!("Saved {path}, version {}", version(&new)))
        }
    }
}

/// Files on this computer to copy, and where each goes.
#[derive(Clone, Debug)]
pub struct Load { pub from: PathBuf, pub to: String, pub files: Vec<(PathBuf, String, u64)>, pub skipped: usize }
/// Folders that are made again rather than copied.
const SKIPPED: [&str; 2] = [".git", "node_modules"];
/// Find what to copy into the folder `to`: one file, or all that's in a folder.
pub fn gather(from: &str, to: &str) -> Said<Load> {
    let p = Path::new(from.trim());
    if !p.is_absolute() { return Err("Give the full path on this computer".into()); }
    let p = p.canonicalize().map_err(|e| format!("{from} can't be read. {e}"))?;
    let mut l = Load { from: p.clone(), to: to.into(), files: vec![], skipped: 0 };
    if p.is_dir() { look(&p, "", &mut l)?; } else { let n = p.file_name().unwrap_or_default().to_string_lossy().into_owned(); add(&mut l, p, n)?; }
    if l.files.is_empty() { return Err(format!("There are no files to copy in {from}")); }
    Ok(l)
}
fn add(l: &mut Load, p: PathBuf, name: String) -> Said<()> {
    let m = p.symlink_metadata().map_err(|e| format!("{} can't be read. {e}", p.display()))?;
    // Links, pipes and the like.
    if !m.is_file() { l.skipped += 1; return Ok(()); }
    let to = clean(&format!("{}/{name}", l.to))?;
    l.files.push((p, to, m.len()));
    if l.files.len() > FILES || l.files.iter().map(|f| f.2).sum::<u64>() > BYTES { return Err(format!("That's too much to copy at once: over {FILES} files or {} MB", BYTES >> 20)); }
    Ok(())
}
fn look(dir: &Path, under: &str, l: &mut Load) -> Said<()> {
    let mut v = std::fs::read_dir(dir).and_then(|d| d.collect::<std::io::Result<Vec<_>>>()).map_err(|e| format!("{} can't be read. {e}", dir.display()))?;
    v.sort_by_key(|e| e.file_name());
    for e in v {
        let n = e.file_name().into_string().map_err(|n| format!("{} has a name that can't be copied", n.to_string_lossy()))?;
        if e.file_type().is_ok_and(|t| t.is_dir()) { if SKIPPED.contains(&n.as_str()) { l.skipped += 1; } else { look(&e.path(), &format!("{under}{n}/"), l)?; } } else { add(l, e.path(), format!("{under}{n}"))?; }
    }
    Ok(())
}
pub(super) fn amount(n: u64) -> String { if n < 1024 { format!("{n} bytes") } else if n < 1 << 20 { format!("{} KB", n >> 10) } else { format!("{:.1} MB", n as f64 / 1048576.0) } }
impl Load {
    /// What the user is asked, starting with a line that says it all.
    pub fn describe(&self, replace: bool) -> String {
        let n = self.files.len();
        let mut s = format!("Copy {} ({}) from {} on this computer to {}{}\n", if n == 1 { "1 file".into() } else { format!("{n} files") }, amount(self.files.iter().map(|f| f.2).sum()), self.from.display(), self.to, if replace { ", replacing any already there" } else { "" });
        for f in &self.files { s += &format!("\n{}", &f.1[self.to.trim_end_matches('/').len() + 1..]); }
        if self.skipped > 0 { s += &format!("\n\nLeft out: {} links, .git or node_modules", self.skipped); }
        s
    }
}
pub fn upload(f: &mut Files, l: &Load, folders: &[String], replace: bool) -> Result<String> {
    let mut w = walk(f, folders);
    // All are checked before any is copied.
    let mut there = vec![];
    if w.at(&l.to[..home(&l.to, folders).map_or(0, String::len)]).is_ok() {
        for (_, to, _) in &l.files { match w.find(to)? { Some(e) if e.directory => return no(format!("Nothing was copied. {to} is a folder")), Some(_) => there.push(to.as_str()), None => {} } }
    }
    if !there.is_empty() && !replace { return no(format!("Nothing was copied. Already there: {}{}. Send replace as true to replace them", there.iter().take(10).copied().collect::<Vec<_>>().join(", "), if there.len() > 10 { format!(" and {} more", there.len() - 10) } else { String::new() })); }
    let (mut n, mut size) = (0, 0);
    for (from, to, _) in &l.files {
        let one = (|| {
            w.make(above(to))?;
            let b = std::fs::read(from)?;
            let ccsid = if !b.contains(&0) && std::str::from_utf8(&b).is_ok() { 1208 } else { 1252 };
            if there.contains(&to.as_str()) { w.f.rewrite(to, &b[..]) } else { w.f.write(to, false, ccsid, &b[..], |_| {}) }
        })();
        match one { Ok(b) => { n += 1; size += b; } Err(e) => return no(format!("Stopped after {n} of {} files, at {to}. {e}", l.files.len())) }
    }
    Ok(format!("Copied {n} files, {}, to {}{}", amount(size), l.to, if l.skipped > 0 { format!(". Left out {} links, .git or node_modules", l.skipped) } else { String::new() }))
}

/// The files to copy from a path: each one's full path, its name from there and
/// its size. Also returns how many were left out: links, and what's hidden or made again.
pub(super) fn under(f: &mut Files, from: &str, folders: &[String]) -> Result<(Vec<(String, String, u64)>, usize)> {
    let mut w = walk(f, folders);
    match w.find(from)? {
        Some(e) if !e.directory => return if e.name.starts_with('.') { no(format!("{from} is a hidden file, so it isn't copied")) } else { Ok((vec![(from.into(), e.name, e.size)], 0)) },
        None if home(from, folders).is_some_and(|h| h.len() < from.len()) => return no(format!("{from} isn't there")),
        _ => {}
    }
    let (mut out, mut skipped, mut dirs, mut size) = (vec![], 0, vec![String::new()], 0);
    let mut looked = 0;
    while let Some(d) = dirs.pop() {
        looked += 1;
        for e in w.at(format!("{from}/{d}").trim_end_matches('/'))? {
            if e.link || e.name.starts_with('.') || e.name == "node_modules" { skipped += 1; continue; }
            if e.directory { dirs.push(format!("{d}{}/", e.name)); continue; }
            size += e.size;
            out.push((format!("{from}/{d}{}", e.name), format!("{d}{}", e.name), e.size));
        }
        if looked + dirs.len() > FILES || out.len() > FILES || size > BYTES { return no(format!("That's too much to copy at once: over {FILES} files or folders, or {} MB", BYTES >> 20)); }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    Ok((out, skipped))
}
/// Check that a file is still where it was found, and no link has been put in its way.
pub(super) fn still(f: &mut Files, path: &str, folders: &[String]) -> Result<()> { match walk(f, folders).find(path)? { Some(e) if !e.directory => Ok(()), _ => no("it isn't there any more") } }

/// Text as one word of a shell command.
pub fn word(s: &str) -> String { format!("'{}'", s.replace('\'', "'\\''")) }
/// What starts the user's command: it finds a shell and a folder, and keeps the output and exit code.
fn script(at: &str, folder: Option<&str>) -> String {
    let to = folder.map_or("\"$HOME\"".into(), word);
    format!("export PATH=/QOpenSys/pkgs/bin:/QOpenSys/usr/bin:/usr/ccs/bin:/usr/bin:$PATH LANG=EN_US.UTF-8 TERM=dumb NO_COLOR=1
shell=/QOpenSys/pkgs/bin/bash
[ -x $shell ] || shell=/QOpenSys/usr/bin/sh
[ \"${{HOME:-/}}\" != / ] || HOME=$(unset HOME; $shell -c 'echo ~')
export HOME
cd {to} 2> {at}/output && $shell {at}/command < /dev/null > {at}/output 2>&1
echo $? > {at}/status
")
}
/// The start and end of a long output, which are what matter.
fn ends(b: &[u8]) -> String {
    let s = match std::str::from_utf8(b) { Ok(s) => s.to_string(), Err(_) => text::windows(b) };
    let (s, n) = (s.trim_end(), s.trim_end().chars().count());
    if n <= SHOWN { return s.into(); }
    let head: String = s.chars().take(SHOWN / 4).collect();
    format!("{head}\n\n… {} characters left out …\n\n{}", n - SHOWN, s.chars().skip(n - SHOWN * 3 / 4).collect::<String>())
}
/// The settings Qshell needs in a job without a screen. Node needs threads.
const SETTINGS: [(&str, &str); 5] = [("QIBM_QSH_CMD_OUTPUT", "NONE"), ("QIBM_QSH_CMD_ESCAPE_MSG", "Y"), ("QIBM_MULTI_THREADED", "Y"), ("PASE_LANG", "EN_US.UTF-8"), ("QIBM_PASE_CCSID", "1208")];
/// Run a shell command and wait for it. It goes in a file, so nothing in it has
/// to survive being quoted, in a folder nobody else can read.
pub fn shell(d: &mut Database, files: &dyn Fn() -> Result<Files>, cmd: &str, folder: Option<&str>) -> Result<String> {
    let mut id = [0u8; 12];
    getrandom::fill(&mut id).map_err(|e| Error::Host(e.to_string()))?;
    let at = format!("/tmp/halyard-{}", id.iter().map(|b| format!("{b:02x}")).collect::<String>());
    // Getting ready for it. If any of this fails, the user's command isn't run.
    let run = |d: &mut Database, cl: &str| command::run(d, cl).map_err(|e| match e { Failure::Sql(e) => { let t = e.to_string(); Error::Host(format!("The shell command wasn't run, as Halyard couldn't get ready for it with {}. {t}{}", cl.split('(').next().unwrap_or(cl), command::reasons(d, &t))) } Failure::Link(e) => e });
    // Nobody else has any authority to it. The system refuses *NONE for both.
    run(d, &format!("MKDIR DIR('{at}') DTAAUT(*EXCLUDE) OBJAUT(*NONE)"))?;
    let r = (|| {
        let mut f = files()?;
        f.write(&format!("{at}/command"), false, 1208, format!("{}\n", cmd.replace("\r\n", "\n")).as_bytes(), |_| {})?;
        f.write(&format!("{at}/run"), false, 1208, script(&at, folder).as_bytes(), |_| {})?;
        drop(f);
        for (n, v) in SETTINGS { run(d, &format!("ADDENVVAR ENVVAR({n}) VALUE('{v}') REPLACE(*YES)"))?; }
        let ended = command::run(d, &format!("QSH CMD('exec /QOpenSys/usr/bin/sh {at}/run')"));
        if let Err(Failure::Link(e)) = ended { return Err(Error::Protocol(format!("the connection was lost, so check whether the command finished. {e}"))); }
        let why = match &ended { Err(Failure::Sql(e)) => { let t = e.to_string(); format!(" {t}{}", command::reasons(d, &t)) } _ => String::new() };
        // The system may give this job to someone else next.
        for (n, _) in SETTINGS { let _ = command::run(d, &format!("RMVENVVAR ENVVAR({n})")); }
        let mut f = files()?;
        let mut get = |n: &str| { let mut b = vec![]; f.read(&format!("{at}/{n}"), None, |d| { b.extend_from_slice(d); Ok(b.len() < 64 << 20) }).map(|_| b) };
        let code = get("status").ok().and_then(|b| String::from_utf8_lossy(&b).trim().parse::<i32>().ok());
        let Some(code) = code else { return no(format!("The shell didn't start, or was stopped before it finished.{why}")) };
        let out = ends(&get("output")?);
        let said = format!("Exit code {code}\n\n{}", if out.is_empty() { "(no output)" } else { &out });
        if code == 0 { Ok(said) } else { no(said) }
    })();
    // If the connection was lost, it may still be running from there.
    if matches!(r, Ok(_) | Err(Error::Host(_))) && let Ok(mut f) = files() {
        for n in ["command", "run", "output", "status"] { let _ = f.delete_file(&format!("{at}/{n}")); }
        let _ = f.delete_folder(&at);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths_stay_in_their_folders() {
        let f = folders("/home/jim/keel, /www/My Site ,/home/jim/keel/,/QOpenSys/x").unwrap();
        assert_eq!(f, ["/home/jim/keel", "/www/My Site", "/QOpenSys/x"]);
        for (p, want) in [("/home/jim/keel", "/home/jim/keel"), ("//HOME/jim//keel/a b.js/", "/HOME/jim/keel/a b.js"), ("/www/my site/x", "/www/my site/x"), ("/QOpenSys/x/y", "/QOpenSys/x/y")] { assert_eq!(allowed(p, &f).unwrap(), want); }
        for p in ["/home/jim", "/home/jim/keeler", "/home/jim/keel/../x", "/home/jim/keel/./x", "/home/jim/keel/.. /x", "home/jim/keel", "", "/home/jim/keel/*", "/home/jim/keel/a\nb", "/QOpenSys/X/y", "/home/jim/keel/qsys.lib/a", "/home/jim/kéel"] { assert!(allowed(p, &f).is_err(), "{p}"); }
        assert!(folders("/").is_err() && folders("/QSYS.LIB/A.LIB").is_err() && folders("x").is_err() && folders(" , ").unwrap().is_empty());
        assert!(allowed("/a", &[]).unwrap_err().contains("No folders"));
    }
    #[test]
    fn gathers_what_there_is_to_copy() {
        let d = std::env::temp_dir().join(format!("halyard-gather-{}", std::process::id()));
        for n in ["src", "node_modules/x", ".git"] { std::fs::create_dir_all(d.join(n)).unwrap(); }
        for n in ["package.json", "src/a.js", "node_modules/x/b.js", ".git/config", ".env"] { std::fs::write(d.join(n), "x").unwrap(); }
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc/passwd", d.join("link")).unwrap();
        let l = gather(d.to_str().unwrap(), "/home/jim/keel");
        let one = gather(d.join("src/a.js").to_str().unwrap(), "/home/jim/keel").unwrap();
        std::fs::remove_dir_all(&d).unwrap();
        let l = l.unwrap();
        assert_eq!(l.files.iter().map(|f| f.1.as_str()).collect::<Vec<_>>(), ["/home/jim/keel/.env", "/home/jim/keel/package.json", "/home/jim/keel/src/a.js"]);
        assert_eq!(l.skipped, if cfg!(unix) { 3 } else { 2 });
        let t = l.describe(false);
        assert!(t.starts_with("Copy 3 files (3 bytes) from ") && t.contains("\n.env\npackage.json\nsrc/a.js\n"), "{t}");
        assert_eq!(one.files[0].1, "/home/jim/keel/a.js");
        assert!(gather("src", "/x").is_err() && gather("/no/such/place", "/x").is_err());
    }
    #[test]
    fn long_output_keeps_its_ends() {
        assert_eq!((ends(b"a\n\n"), ends(b"caf\xe9")), ("a".into(), "café".into()));
        let s = ends(format!("start{}end", "x".repeat(100_000)).as_bytes());
        assert!(s.starts_with("start") && s.ends_with("end") && s.contains("60008 characters left out") && s.len() < 41_000);
    }
    /// The script itself, with this computer's shell in place of the system's.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_script_keeps_the_output_and_exit_code() {
        let d = std::env::temp_dir().join(format!("halyard-script-{}", std::process::id()));
        std::fs::create_dir_all(d.join("it's here")).unwrap();
        let at = d.to_str().unwrap();
        let go = |cmd: &str, folder: Option<&str>| {
            std::fs::write(d.join("command"), cmd).unwrap();
            std::fs::write(d.join("run"), script(at, folder).replace("/QOpenSys/usr/bin/sh", "/bin/sh")).unwrap();
            assert!(std::process::Command::new("/bin/sh").arg(d.join("run")).env("HOME", at).status().unwrap().success());
            let get = |n: &str| std::fs::read_to_string(d.join(n)).unwrap().trim().to_string();
            (get("status"), get("output"))
        };
        let here = format!("{at}/it's here");
        let r = [go("echo \"it's $((1+1))\"\npwd; echo no >&2\nexit 3\n", Some(&here)), go("pwd", None), go("echo never", Some("/no/such"))];
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(r[0], ("3".into(), format!("it's 2\n{here}\nno")));
        assert_eq!(r[1], ("0".into(), at.to_string()));
        assert!(r[2].0 != "0" && r[2].1.contains("/no/such") && !r[2].1.contains("never"), "{:?}", r[2]);
    }
}
