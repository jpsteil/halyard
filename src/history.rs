//! What was run on each system, and queries kept by name.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub const KEEP: usize = 500;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry { /// Local time, `YYYY-MM-DD HH:MM:SS`.
    pub time: String, pub sql: String, pub seconds: f64, pub rows: u64, pub error: Option<String> }

/// The query log for one system. Without a file it lasts as long as the tab.
#[derive(Clone, Default)]
pub struct Log { file: Option<PathBuf>, system: String, pub entries: Vec<Entry> }
type Book = BTreeMap<String, Vec<Entry>>;

fn read<T: serde::de::DeserializeOwned + Default>(p: &PathBuf) -> Result<T, String> {
    match std::fs::read_to_string(p) {
        Ok(s) => serde_json::from_str(&s).map_err(|e| format!("{}: {e}", p.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}
/// Statements can hold private values, so only the owner may read these files.
fn write<T: Serialize>(p: &PathBuf, v: &T) -> Result<(), String> {
    let go = || crate::system::write_private(p, &serde_json::to_vec(v)?);
    go().map_err(|e| format!("{}: {e}", p.display()))
}

impl Log {
    pub fn open(file: Option<PathBuf>, system: &str) -> Result<Log, String> {
        let mut l = Log { file, system: system.to_lowercase(), entries: vec![] };
        l.reload()?;
        Ok(l)
    }
    /// Pick up what other tabs and windows have added.
    pub fn reload(&mut self) -> Result<(), String> {
        if let Some(f) = &self.file { self.entries = read::<Book>(f)?.remove(&self.system).unwrap_or_default(); }
        Ok(())
    }
    pub fn add(&mut self, new: Vec<Entry>) -> Result<(), String> { self.change(|v| { v.extend(new); let n = v.len(); if n > KEEP { v.drain(..n - KEEP); } }) }
    pub fn clear(&mut self) -> Result<(), String> { self.change(Vec::clear) }
    fn change(&mut self, f: impl FnOnce(&mut Vec<Entry>)) -> Result<(), String> {
        // Tabs share one file, so changes take turns.
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let Some(p) = &self.file else { f(&mut self.entries); return Ok(()) };
        let mut book: Book = read(p)?;
        let v = book.entry(self.system.clone()).or_default();
        f(v);
        self.entries = v.clone();
        write(p, &book)
    }
}

/// Something in the recent list: its path, with a member after its source file, and its source type if it has one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Spot { pub place: String, #[serde(skip_serializing_if = "String::is_empty")] pub kind: String }
/// What was opened lately on one system, newest first.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Places { pub members: Vec<Spot>, pub sources: Vec<Spot>, pub files: Vec<Spot>, pub folders: Vec<Spot> }
impl Places {
    pub fn add(list: &mut Vec<Spot>, place: &str, kind: &str) {
        list.retain(|s| s.place != place);
        list.insert(0, Spot { place: place.into(), kind: kind.into() });
        list.truncate(20);
    }
}
/// Libraries kept together under a name, for one system, and the set used last.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sets { pub sets: BTreeMap<String, Vec<String>>, pub chosen: Option<String>, /// The set compiles use, or empty for the library list. `None` until one is picked.
    pub compile: Option<String> }
/// Something remembered for each system in a file. Without one it lasts as long as the tab.
#[derive(Clone, Default)]
pub struct Kept<T> { file: Option<PathBuf>, system: String, pub now: T }
pub type Recent = Kept<Places>;
impl<T: Clone + Default + Serialize + serde::de::DeserializeOwned> Kept<T> {
    pub fn open(file: Option<PathBuf>, system: &str) -> Result<Kept<T>, String> { let mut r = Kept { file, system: system.to_lowercase(), now: T::default() }; r.reload()?; Ok(r) }
    pub fn reload(&mut self) -> Result<(), String> {
        if let Some(f) = &self.file { self.now = read::<BTreeMap<String, T>>(f)?.remove(&self.system).unwrap_or_default(); }
        Ok(())
    }
    pub fn change(&mut self, f: impl FnOnce(&mut T)) -> Result<(), String> {
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let Some(p) = &self.file else { f(&mut self.now); return Ok(()) };
        let mut all: BTreeMap<String, T> = read(p)?;
        let v = all.entry(self.system.clone()).or_default();
        f(v);
        let now = v.clone();
        write(p, &all)?;
        self.now = now;
        Ok(())
    }
}

/// Named queries, shared by every system.
#[derive(Clone, Default)]
pub struct Saved { file: Option<PathBuf>, pub queries: BTreeMap<String, String> }
impl Saved {
    pub fn open(file: Option<PathBuf>) -> Result<Saved, String> { let mut s = Saved { file, ..Default::default() }; s.reload()?; Ok(s) }
    pub fn reload(&mut self) -> Result<(), String> { if let Some(f) = &self.file { self.queries = read(f)?; } Ok(()) }
    pub fn put(&mut self, name: &str, sql: &str) -> Result<(), String> { self.reload()?; self.queries.insert(name.into(), sql.into()); self.save() }
    pub fn remove(&mut self, name: &str) -> Result<(), String> { self.reload()?; self.queries.remove(name); self.save() }
    fn save(&self) -> Result<(), String> { self.file.as_ref().map_or(Ok(()), |f| write(f, &self.queries)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recent_places_are_shared_and_per_system() {
        let d = std::env::temp_dir().join(format!("halyard-recent-{}", std::process::id()));
        let f = Some(d.join("recent.json"));
        let (mut a, mut b, mut c) = (Recent::open(f.clone(), "HostA").unwrap(), Recent::open(f.clone(), "hosta").unwrap(), Recent::open(f.clone(), "other").unwrap());
        for i in 0..25 { a.change(|p| Places::add(&mut p.files, &format!("/f{i}"), "")).unwrap(); }
        b.change(|p| { Places::add(&mut p.files, "/f10", ""); Places::add(&mut p.members, "L/F/M", "RPGLE"); }).unwrap();
        a.reload().unwrap();
        // Newest first, once each, and no more than 20.
        let files: Vec<_> = a.now.files.iter().map(|s| s.place.as_str()).collect();
        assert_eq!((files.len(), &files[..3], files[19]), (20, &["/f10", "/f24", "/f23"][..], "/f5"));
        assert_eq!(a.now.members, [Spot { place: "L/F/M".into(), kind: "RPGLE".into() }]);
        c.reload().unwrap();
        assert_eq!(c.now, Places::default());
        std::fs::write(d.join("recent.json"), "{oops").unwrap();
        assert!(c.change(|p| p.files.clear()).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn library_sets_are_kept_per_system() {
        let d = std::env::temp_dir().join(format!("halyard-sets-{}", std::process::id()));
        let f = Some(d.join("library-sets.json"));
        let open = |s: &str| Kept::<Sets>::open(f.clone(), s).unwrap();
        open("HostA").change(|s| { s.sets.insert("Payroll".into(), vec!["PAYLIB".into()]); s.chosen = Some("Payroll".into()); }).unwrap();
        assert_eq!((open("hosta").now.sets["Payroll"].as_slice(), open("hosta").now.chosen.as_deref()), (&["PAYLIB".to_string()][..], Some("Payroll")));
        assert_eq!(open("other").now, Sets::default());
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn log_is_shared_trimmed_and_per_system() {
        let d = std::env::temp_dir().join(format!("halyard-log-{}", std::process::id()));
        let f = Some(d.join("log.json"));
        let e = |s: &str| Entry { sql: s.into(), ..Default::default() };
        let (mut a, mut b, mut c) = (Log::open(f.clone(), "HostA").unwrap(), Log::open(f.clone(), "hosta").unwrap(), Log::open(f.clone(), "other").unwrap());
        a.add((0..KEEP).map(|i| e(&i.to_string())).collect()).unwrap();
        b.add(vec![e("last")]).unwrap();
        c.add(vec![e("x")]).unwrap();
        a.reload().unwrap();
        assert_eq!((a.entries.len(), a.entries[0].sql.as_str(), a.entries[KEEP - 1].sql.as_str()), (KEEP, "1", "last"));
        a.clear().unwrap();
        c.reload().unwrap();
        assert_eq!(c.entries.len(), 1);
        #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; assert_eq!(std::fs::metadata(d.join("log.json")).unwrap().permissions().mode() & 0o777, 0o600); }
        // A damaged file is reported, never replaced.
        std::fs::write(d.join("log.json"), "{oops").unwrap();
        assert!(c.add(vec![e("y")]).is_err());
        assert_eq!(std::fs::read_to_string(d.join("log.json")).unwrap(), "{oops");
        std::fs::remove_dir_all(d).unwrap();
    }
}
