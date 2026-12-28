//! What was run on each system, and queries kept by name.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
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
    let go = || -> std::io::Result<()> {
        if let Some(d) = p.parent() { std::fs::create_dir_all(d)?; }
        let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; o.mode(0o600); }
        o.open(&tmp)?.write_all(&serde_json::to_vec(v)?)?;
        std::fs::rename(tmp, p)
    };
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
