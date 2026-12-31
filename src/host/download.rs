//! Source members and IFS files an AI tool copies to this computer. What there is
//! to copy is found first, so the user can be shown all of it before any is saved.
use super::{database::Database, files::Files, ifs, source::{self, Member, Source}};
use crate::{net::{Error, Result}, system::file_name};
use std::collections::HashSet;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

type Said<T> = std::result::Result<T, String>;
fn no<T>(why: impl Into<String>) -> Result<T> { Err(Error::Host(why.into())) }

/// What to copy.
#[derive(Clone, Debug)]
pub enum Wanted {
    /// A library, or one source file or member of it, and whether to name files in lower case.
    Source(String, Option<String>, Option<String>, bool),
    /// An IFS file or folder, and the folders it has to be in.
    Files(String, Vec<String>),
}
#[derive(Clone, Debug)]
enum What { Member(Member), File(String, u64) }
/// One file to save: its path inside the folder here, and whether it's there already.
#[derive(Clone, Debug)]
struct One { what: What, to: String, there: bool }
/// What was found, ready to be copied.
#[derive(Clone, Debug)]
pub struct Found { from: String, pub to: PathBuf, list: Vec<One>, skipped: usize, folders: Vec<String> }

/// The folder on this computer to copy into, with any links in it followed, so
/// the user is shown where files really go.
pub fn place(to: &str) -> Said<PathBuf> {
    let p = Path::new(to.trim());
    if !p.is_absolute() || p.components().any(|c| c == Component::ParentDir) { return Err("Give the full path of a folder on this computer, without ..".into()); }
    let there = p.ancestors().find(|a| a.symlink_metadata().is_ok()).ok_or_else(|| format!("{to} isn't on this computer"))?;
    let real = there.canonicalize().map_err(|e| format!("{} can't be used. {e}", there.display()))?;
    if !real.is_dir() { return Err(format!("{} is a file, not a folder", there.display())); }
    // Windows gives its long form, which is hard to read.
    let short = real.to_str().and_then(|s| s.strip_prefix(r"\\?\")).filter(|s| s.as_bytes().get(1) == Some(&b':')).map(PathBuf::from);
    let mut real = short.unwrap_or(real);
    real.extend(p.strip_prefix(there).unwrap_or(Path::new("")).components());
    if private(&real, std::env::home_dir().as_deref()) { return Err(format!("Nothing can be copied to {}: it's a hidden or settings folder. Use an ordinary one", real.display())); }
    Ok(real)
}
/// Hidden folders, and those where programs keep settings or are started from.
fn private(p: &Path, home: Option<&Path>) -> bool {
    let plain = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    p.components().any(|c| matches!(c, Component::Normal(n) if { let n = n.to_string_lossy(); n.starts_with('.') || n.eq_ignore_ascii_case("AppData") }))
        || cfg!(target_os = "macos") && home.is_some_and(|h| plain(p).starts_with(plain(&h.join("Library"))))
}
/// Whether a file is there already. Links and folders in its way are refused.
fn there(to: &Path, name: &str) -> Said<bool> {
    let (mut at, parts) = (to.to_path_buf(), name.split('/').collect::<Vec<_>>());
    for (i, p) in parts.iter().enumerate() {
        at.push(p);
        let m = match at.symlink_metadata() { Ok(m) => m, Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false), Err(e) => return Err(format!("{} can't be used. {e}", at.display())) };
        let last = i + 1 == parts.len();
        if m.is_symlink() { return Err(format!("{} is a link, so it isn't followed", at.display())); }
        if last && !m.is_file() { return Err(format!("{} is there already, and isn't a file", at.display())); }
        if !last && !m.is_dir() { return Err(format!("{} is a file, not a folder", at.display())); }
    }
    Ok(true)
}

/// Find what there is to copy. Nothing is saved yet.
pub fn find(w: Wanted, to: PathBuf, replace: bool, connect: &dyn Fn() -> Result<Database>, files: &dyn Fn() -> Result<Files>) -> Result<Found> {
    let mut f = Found { from: String::new(), to, list: vec![], skipped: 0, folders: vec![] };
    let mut add = |what, to: String| { f.list.push(One { what, to, there: false }); if f.list.len() > ifs::FILES { no(format!("That's too much to copy at once: over {} files", ifs::FILES)) } else { Ok(()) } };
    match w {
        Wanted::Source(l, file, member, lower) => {
            let d = &mut connect()?;
            let all = match &file { Some(n) => vec![n.clone()], None => source::list(d, &l)?.1.into_iter().map(|i| i.name).collect() };
            if all.is_empty() { return no(if source::there(d, &l)? { format!("{l} has no source files") } else { format!("{l} isn't there, or you aren't authorized to it") }); }
            for n in &all {
                for i in source::list(d, &format!("{l}/{n}"))?.1.into_iter().filter(|i| member.as_ref().is_none_or(|m| *m == i.name)) {
                    let base = format!("{}/{}", file_name(n), file_name(&i.name));
                    let to = format!("{}.{}", if lower { base.to_lowercase() } else { base }, if i.kind.is_empty() { "txt".into() } else { file_name(&i.kind.to_lowercase()) });
                    add(What::Member(Member { library: l.clone(), file: n.clone(), member: i.name, kind: i.kind }), to)?;
                }
            }
            f.from = match (file, member) { (Some(n), Some(m)) => format!("{l}/{n}({m})"), (Some(n), None) => format!("{l}/{n}"), _ => l };
        }
        Wanted::Files(from, folders) => {
            let (v, skipped) = ifs::under(&mut files()?, &from, &folders)?;
            for (path, name, size) in v { add(What::File(path, size), name.split('/').map(file_name).collect::<Vec<_>>().join("/"))?; }
            (f.from, f.skipped, f.folders) = (from, skipped, folders);
        }
    }
    if f.list.is_empty() { return no(format!("There's nothing to copy in {}{}", f.from, f.left_out())); }
    // Two names there can be one here.
    let mut seen = HashSet::new();
    if let Some(o) = f.list.iter().find(|o| !seen.insert(if cfg!(target_os = "linux") { o.to.clone() } else { o.to.to_lowercase() })) { return no(format!("Nothing was copied. Two of them would both be saved as {}", o.to)); }
    for o in &mut f.list { o.there = there(&f.to, &o.to).map_err(|e| Error::Host(format!("Nothing was copied. {e}")))?; }
    let old: Vec<&str> = f.list.iter().filter(|o| o.there).map(|o| o.to.as_str()).collect();
    if !replace && !old.is_empty() { return no(format!("Nothing was copied. Already in {}: {}{}. Send replace as true to replace them", f.to.display(), old[..old.len().min(10)].join(", "), if old.len() > 10 { format!(" and {} more", old.len() - 10) } else { String::new() })); }
    Ok(f)
}

impl Found {
    fn left_out(&self) -> String { if self.skipped > 0 { format!(". Left out: {} hidden files, links or node_modules", self.skipped) } else { String::new() } }
    fn count(&self, n: usize) -> String { format!("{n} {}{}", if matches!(self.list[0].what, What::Member(_)) { "member" } else { "file" }, if n == 1 { "" } else { "s" }) }
    /// What the user is asked, starting with a line that says it all.
    pub fn describe(&self) -> String {
        let old = self.list.iter().filter(|o| o.there).count();
        let size: u64 = self.list.iter().map(|o| if let What::File(_, n) = o.what { n } else { 0 }).sum();
        let mut s = format!("Copy {}{} from {} to {} on this computer{}\n", self.count(self.list.len()), if size > 0 { format!(" ({})", ifs::amount(size)) } else { String::new() }, self.from, self.to.display(), if old > 0 { format!(", replacing {old} already there") } else { String::new() });
        for o in &self.list { s += &format!("\n{}{}", o.to, if o.there { "  (replaced)" } else { "" }); }
        if self.skipped > 0 { s += &format!("\n\n{}", &self.left_out()[2..]); }
        s
    }
    /// Copy it all. One that can't be read is passed over, and told about at the end.
    pub fn save(&self, connect: &dyn Fn() -> Result<Database>, files: &dyn Fn() -> Result<Files>) -> Result<String> {
        if place(&self.to.to_string_lossy()).map_err(Error::Host)? != self.to { return no(format!("Nothing was copied. {} leads somewhere else now", self.to.display())); }
        let (mut d, mut f) = (None, None);
        let (mut new, mut changed, mut same, mut left, mut failed) = (0, 0, 0, ifs::BYTES, vec![]);
        for o in &self.list {
            let saved = (|| {
                let to = self.to.join(&o.to);
                let old = there(&self.to, &o.to).map_err(Error::Protocol)?;
                if old && !o.there { return Err(Error::Protocol(format!("{} has appeared since the user was asked", to.display()))); }
                match &o.what {
                    What::Member(m) => {
                        if d.is_none() { d = Some(connect()?); }
                        let t = Source::load(d.as_mut().unwrap(), m)?.text();
                        keep(&to, old, |w| Ok(if t.is_empty() { 0 } else { writeln!(w, "{t}").map(|_| t.len() as u64)? }))
                    }
                    What::File(path, size) => {
                        if f.is_none() { f = Some(files()?); }
                        let f = f.as_mut().unwrap();
                        ifs::still(f, path, &self.folders)?;
                        keep(&to, old, |w| {
                            let (mut n, mut bad) = (0, None);
                            if *size > 0 { f.read(path, Some(*size), |b| { n += b.len() as u64; if n > left { bad = Some("that's over 200 MB in all".into()); } else if let Err(e) = w.write_all(b) { bad = Some(e.to_string()); } Ok(bad.is_none()) })?; }
                            match bad { Some(e) => Err(Error::Protocol(e)), None => Ok(n) }
                        })
                    }
                }
            })();
            match saved {
                Ok((n, how)) => { left = left.saturating_sub(n); *match how { How::New => &mut new, How::Changed => &mut changed, How::Same => &mut same } += 1; }
                Err(Error::Host(e)) => failed.push(format!("{}: {e}", o.to)),
                Err(e) => return no(format!("Stopped after {} of {}, at {}. {e}", new + changed + same, self.count(self.list.len()), o.to)),
            }
        }
        let done = format!("Copied {} to {}: {new} new, {changed} changed, {same} the same as before{}", self.count(new + changed + same), self.to.display(), self.left_out());
        if failed.is_empty() { return Ok(done); }
        no(format!("{done}\n\nNot copied:\n{}", failed.join("\n")))
    }
}
enum How { New, Changed, Same }
/// Save one file. It's written beside its place first, so one that goes wrong
/// leaves what was there, and one that hasn't changed keeps its date.
fn keep(to: &Path, old: bool, fill: impl FnOnce(&mut std::fs::File) -> Result<u64>) -> Result<(u64, How)> {
    // A failure here isn't about the one file, so the rest isn't tried.
    let here = |e: std::io::Error| Error::Protocol(format!("{} can't be saved. {e}", to.display()));
    let mut id = [0u8; 6];
    getrandom::fill(&mut id).map_err(|e| Error::Protocol(e.to_string()))?;
    let beside = to.with_file_name(format!(".halyard-{}", id.iter().map(|b| format!("{b:02x}")).collect::<String>()));
    if let Some(d) = to.parent() { std::fs::create_dir_all(d).map_err(here)?; }
    let mut f = std::fs::File::create_new(&beside).map_err(here)?;
    let r = (|| {
        let n = fill(&mut f)?;
        drop(f);
        if !old { std::fs::rename(&beside, to).map_err(here)?; return Ok((n, How::New)); }
        let was = to.metadata().map_err(here)?;
        if was.len() == beside.metadata().map_err(here)?.len() && std::fs::read(to).map_err(here)? == std::fs::read(&beside).map_err(here)? { return Ok((n, How::Same)); }
        std::fs::set_permissions(&beside, was.permissions()).map_err(here)?;
        std::fs::rename(&beside, to).map_err(here)?;
        Ok((n, How::Changed))
    })();
    if !matches!(r, Ok((_, How::New | How::Changed))) { let _ = std::fs::remove_file(&beside); }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_ordinary_folders_are_used() {
        let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join(format!("test-place-{}", std::process::id()));
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::write(d.join("a.txt"), "x").unwrap();
        let at = |s: &str| place(d.join(s).to_str().unwrap());
        assert!(at("src/new/deep").unwrap().ends_with("src/new/deep") && at("src").unwrap().ends_with("src"));
        for p in [".git", "src/.ssh/x", "a.txt", "a.txt/x", "src/../y", "AppData/x"] { assert!(at(p).is_err(), "{p}"); }
        assert!(place("src").is_err() && place("").is_err());
        assert_eq!((there(&d, "a.txt"), there(&d, "src/b.txt"), there(&d, "none/b.txt")), (Ok(true), Ok(false), Ok(false)));
        assert!(there(&d, "src").is_err() && there(&d, "a.txt/b").is_err());
        #[cfg(unix)]
        {
            // The real folder is shown, and one inside it can't lead away.
            std::fs::create_dir_all(d.join(".hidden")).unwrap();
            for (from, to) in [("src", "link"), (".hidden", "way"), ("none", "broken")] { std::os::unix::fs::symlink(d.join(from), d.join(to)).unwrap(); }
            assert!(at("link/x").unwrap().ends_with("src/x"));
            for p in ["way", "way/x", "broken"] { assert!(at(p).is_err(), "{p}"); }
            for p in ["link/b.txt", "broken"] { assert!(there(&d, p).unwrap_err().contains("is a link"), "{p}"); }
        }
        std::fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn a_file_is_replaced_whole_or_not_at_all() {
        let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join(format!("test-keep-{}", std::process::id()));
        let to = d.join("a/b.txt");
        let put = |s: &'static str, old| keep(&to, old, |w| { w.write_all(s.as_bytes())?; Ok(1) }).map(|r| r.1);
        assert!(matches!(put("one", false), Ok(How::New)) && matches!(put("one", true), Ok(How::Same)) && matches!(put("two", true), Ok(How::Changed)));
        assert!(keep(&to, true, |w| { w.write_all(b"half")?; no("lost") }).is_err());
        assert_eq!((std::fs::read_to_string(&to).unwrap(), std::fs::read_dir(d.join("a")).unwrap().count()), ("two".into(), 1));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
