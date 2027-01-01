//! Finding a newer version on GitHub and downloading its installer, or its zip for a Windows copy that was never installed.
use crate::net;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const PROJECT: &str = "jpsteil/halyard";
/// Far more than an installer needs.
const LARGEST: u64 = 200 << 20;

/// A version newer than this one.
#[derive(Clone, Debug, PartialEq)]
pub struct Release { pub version: String, /// Its installer for this computer and that file's SHA-256, if there is one.
    pub file: Option<(String, String)> }
impl Release {
    pub fn page(&self) -> String { format!("https://github.com/{PROJECT}/releases/tag/v{}", self.version) }
}

/// Whether a Windows copy came from the zip: the installer leaves its uninstaller beside halyard.exe.
fn unzipped(exe: &Path) -> bool { !exe.with_file_name("uninstall.exe").exists() }
fn windows(version: &str, unzipped: bool) -> String { if unzipped { format!("halyard-{version}-windows.zip") } else { format!("halyard-setup-{version}.exe") } }
/// What the installer for this computer is called, if there is one.
fn installer(version: &str) -> Option<String> {
    if cfg!(windows) { Some(windows(version, std::env::current_exe().is_ok_and(|e| unzipped(&e)))) }
    else if cfg!(target_os = "macos") { Some(format!("halyard-{version}.dmg")) }
    else if cfg!(all(target_os = "linux", target_arch = "x86_64")) && Path::new("/usr/bin/dpkg").exists() { Some(format!("halyard_{version}_amd64.deb")) }
    else { None }
}

/// The newest version, if it's newer than this one.
pub fn check() -> Result<Option<Release>, String> {
    // Not GitHub's "latest", which leaves out pre-releases.
    let list = get(&format!("https://api.github.com/repos/{PROJECT}/releases?per_page=30"), 4 << 20)?;
    newest(&list, VERSION, installer)
}
fn number(s: &str) -> Option<[u32; 3]> {
    let v: Vec<u32> = s.split('.').map(|n| n.parse().ok().filter(|_| n.bytes().all(|b| b.is_ascii_digit()))).collect::<Option<_>>()?;
    v.try_into().ok()
}
fn newest(list: &[u8], now: &str, installer: impl Fn(&str) -> Option<String>) -> Result<Option<Release>, String> {
    #[derive(Deserialize)]
    struct Entry { tag_name: String, #[serde(default)] draft: bool, #[serde(default)] assets: Vec<Asset> }
    #[derive(Deserialize)]
    struct Asset { name: String, digest: Option<String> }
    let all: Vec<Entry> = serde_json::from_slice(list).map_err(|_| "GitHub's answer wasn't a list of versions")?;
    let newer = all.into_iter().filter(|e| !e.draft).filter_map(|e| {
        let version = e.tag_name.strip_prefix('v')?.to_string();
        let n = number(&version).filter(|n| Some(*n) > number(now))?;
        // One without an installer for this computer is no use to it.
        let file = match installer(&version) { None => None, Some(name) => {
            let sum = e.assets.iter().find(|a| a.name == name)?.digest.as_deref()?.strip_prefix("sha256:")?.to_ascii_lowercase();
            Some((name, sum))
        } };
        Some((n, Release { version, file }))
    });
    Ok(newer.max_by_key(|r| r.0).map(|r| r.1))
}

/// Download a version's installer to a folder. It's kept only if it is what GitHub says it should be.
pub fn download(r: &Release, folder: &Path) -> Result<PathBuf, String> {
    let (name, sum) = r.file.as_ref().ok_or("There's no installer for this computer")?;
    keep(name, sum, folder, || get(&format!("https://github.com/{PROJECT}/releases/download/v{}/{name}", r.version), LARGEST))
}
fn keep(name: &str, sum: &str, folder: &Path, fetch: impl FnOnce() -> Result<Vec<u8>, String>) -> Result<PathBuf, String> {
    let same = |d: &[u8]| Sha256::digest(d).iter().map(|b| format!("{b:02x}")).collect::<String>() == sum;
    let p = folder.join(name);
    // It may be there from last time.
    if std::fs::metadata(&p).is_ok_and(|m| m.is_file() && m.len() <= LARGEST) && std::fs::read(&p).is_ok_and(|d| same(&d)) { return Ok(p); }
    let data = fetch()?;
    if !same(&data) { return Err("The download was damaged, so it wasn't kept. Try again".into()); }
    let (p, mut f) = crate::ui::create_new(p).map_err(|e| format!("The download couldn't be saved: {e}"))?;
    if let Err(e) = f.write_all(&data) { drop(f); let _ = std::fs::remove_file(&p); return Err(format!("The download couldn't be saved: {e}")); }
    Ok(p)
}

/// Fetch a page or file over HTTPS, following redirects.
fn get(url: &str, most: u64) -> Result<Vec<u8>, String> {
    let mut url = url.to_string();
    for _ in 0..5 {
        let rest = url.strip_prefix("https://").ok_or("GitHub sent Halyard to an address that isn't secure")?;
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        if url.chars().any(|c| c.is_control() || c == ' ') { return Err("GitHub sent an address that can't be used".into()); }
        let failed = |e: String| format!("Couldn't reach {host}: {e}");
        let mut s = net::connect(host, 443, Some("")).map_err(|e| failed(e.to_string()))?;
        s.set_read_timeout(Some(Duration::from_secs(30))).map_err(|e| failed(e.to_string()))?;
        s.write_all(format!("GET /{path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Halyard\r\nAccept: */*\r\nConnection: close\r\n\r\n").as_bytes()).and_then(|_| s.flush()).map_err(|e| failed(e.to_string()))?;
        match answer(BufReader::new(s), most).map_err(failed)? { Answer::Body(b) => return Ok(b), Answer::Moved(to) => url = to }
    }
    Err("GitHub kept sending Halyard somewhere else".into())
}

#[derive(Debug, PartialEq)]
enum Answer { Body(Vec<u8>), Moved(String) }
fn answer(mut r: impl BufRead, most: u64) -> Result<Answer, String> {
    fn line(r: &mut impl BufRead) -> Result<String, String> {
        let mut l = String::new();
        r.take(16 << 10).read_line(&mut l).map_err(|e| e.to_string())?;
        l.strip_suffix('\n').map(|l| l.trim_end().to_string()).ok_or_else(|| "the answer was cut short".into())
    }
    fn exactly(r: &mut impl BufRead, n: u64, most: u64, out: &mut Vec<u8>) -> Result<(), String> {
        if n > most.saturating_sub(out.len() as u64) { return Err("the answer was too long".into()); }
        if r.take(n).read_to_end(out).map_err(|e| e.to_string())? as u64 == n { Ok(()) } else { Err("the answer was cut short".into()) }
    }
    let first = line(&mut r)?;
    let code = first.split(' ').nth(1).filter(|_| first.starts_with("HTTP/1.")).ok_or("the answer made no sense")?.to_string();
    let (mut length, mut chunked, mut to) = (None, false, None);
    for n in 0.. {
        let l = line(&mut r)?;
        if l.is_empty() { break; }
        if n > 200 { return Err("the answer made no sense".into()); }
        let Some((k, v)) = l.split_once(':') else { continue };
        match k.to_ascii_lowercase().as_str() {
            "content-length" => length = v.trim().parse::<u64>().ok(),
            "transfer-encoding" => chunked = v.trim().eq_ignore_ascii_case("chunked"),
            "location" => to = Some(v.trim().to_string()),
            _ => {}
        }
    }
    match code.as_str() {
        "200" => {}
        "301" | "302" | "303" | "307" | "308" => return to.map(Answer::Moved).ok_or_else(|| "the answer made no sense".into()),
        "403" | "429" => return Err("it has had too many requests from your network. Try again in an hour".into()),
        c => return Err(format!("it answered with error {c}")),
    }
    let mut out = vec![];
    if chunked {
        loop {
            let l = line(&mut r)?;
            let n = u64::from_str_radix(l.split(';').next().unwrap_or("").trim(), 16).map_err(|_| "the answer made no sense")?;
            if n == 0 { break; }
            exactly(&mut r, n, most, &mut out)?;
            line(&mut r)?;
        }
    } else { exactly(&mut r, length.ok_or("the answer didn't say how long it is")?, most, &mut out)?; }
    Ok(Answer::Body(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn deb(v: &str) -> Option<String> { Some(format!("halyard_{v}_amd64.deb")) }
    #[test]
    fn only_newer_versions_count() {
        let entry = |v: &str, draft: bool, files: &[&str]| format!(r#"{{"tag_name":"{v}","draft":{draft},"prerelease":true,"assets":[{}]}}"#, files.iter().map(|f| format!(r#"{{"name":"{f}","digest":"sha256:AB12"}}"#)).collect::<Vec<_>>().join(","));
        let list = format!("[{}]", [
            entry("v0.1.9", false, &["halyard_0.1.9_amd64.deb"]), entry("v0.1.10", false, &["halyard-0.1.10.dmg", "halyard_0.1.10_amd64.deb"]),
            // Not published, not for this computer, and not versions.
            entry("v0.3.0", true, &["halyard_0.3.0_amd64.deb"]), entry("v0.2.0", false, &["halyard-0.2.0.dmg"]), entry("v9.9", false, &[]), entry("v9.9.9/../x", false, &[]), entry("v+9.9.9", false, &[]),
        ].join(","));
        let find = |now| newest(list.as_bytes(), now, deb).unwrap().map(|r| (r.version, r.file));
        assert_eq!(find("0.1.5"), Some(("0.1.10".into(), Some(("halyard_0.1.10_amd64.deb".into(), "ab12".into())))));
        assert_eq!((find("0.1.10"), find("1.0.0")), (None, None));
        // Without an installer for this computer there's still the web page.
        let r = newest(list.as_bytes(), "0.1.5", |_| None).unwrap().unwrap();
        assert_eq!((r.page().as_str(), r.file), ("https://github.com/jpsteil/halyard/releases/tag/v0.2.0", None));
        assert!(newest(b"{\"message\":\"no\"}", "0.1.5", deb).is_err());
        assert!(number(VERSION).is_some());
    }
    #[test]
    fn an_unzipped_copy_gets_the_zip() {
        let d = std::env::temp_dir().join(format!("halyard-unzipped-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let name = || windows("0.2.0", unzipped(&d.join("halyard.exe")));
        assert_eq!(name(), "halyard-0.2.0-windows.zip");
        std::fs::write(d.join("uninstall.exe"), "").unwrap();
        assert_eq!(name(), "halyard-setup-0.2.0.exe");
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn answers_are_read_to_the_end() {
        let a = |s: &str| answer(s.as_bytes(), 10);
        assert_eq!(a("HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello"), Ok(Answer::Body(b"hello".into())));
        assert_eq!(a("HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n3\r\nhel\r\n2;x\r\nlo\r\n0\r\n\r\n"), Ok(Answer::Body(b"hello".into())));
        assert_eq!(a("HTTP/1.1 302 Found\r\nLocation: https://x/y\r\nContent-Length: 0\r\n\r\n"), Ok(Answer::Moved("https://x/y".into())));
        for bad in ["", "HTTP/1.1 200 OK\r\n", "HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nhello", "HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\nhello world", "HTTP/1.1 200 OK\r\n\r\nhello", "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffffffffffff\r\nx", "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nhel\r\n"] { assert!(a(bad).is_err(), "{bad}"); }
        assert!(get("http://example.com/", 10).is_err());
    }
    #[test]
    fn only_the_right_file_is_kept() {
        let d = std::env::temp_dir().join(format!("halyard-update-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let sum: String = Sha256::digest(b"good").iter().map(|b| format!("{b:02x}")).collect();
        assert!(keep("a.deb", &sum, &d, || Ok(b"bad".into())).is_err());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0);
        let p = keep("a.deb", &sum, &d, || Ok(b"good".into())).unwrap();
        assert_eq!(p, d.join("a.deb"));
        // It isn't fetched twice, and another file of that name isn't replaced.
        assert_eq!(keep("a.deb", &sum, &d, || panic!("fetched again")).unwrap(), p);
        std::fs::write(&p, "mine").unwrap();
        let q = keep("a.deb", &sum, &d, || Ok(b"good".into())).unwrap();
        assert_eq!((std::fs::read(&p).unwrap(), std::fs::read(&q).unwrap()), (b"mine".to_vec(), b"good".to_vec()));
        std::fs::remove_dir_all(d).unwrap();
    }
    /// Needs the internet, so it only runs when asked: `cargo test --lib asks_github -- --ignored`.
    #[test]
    #[ignore]
    fn asks_github() {
        let list = get(&format!("https://api.github.com/repos/{PROJECT}/releases?per_page=30"), 4 << 20).unwrap();
        for name in [|v: &str| windows(v, false), |v: &str| windows(v, true), |v: &str| format!("halyard-{v}.dmg"), |v: &str| format!("halyard_{v}_amd64.deb")] {
            let r = newest(&list, "0.1.3", |v| Some(name(v))).unwrap().unwrap();
            let d = std::env::temp_dir().join(format!("halyard-github-{}", std::process::id()));
            std::fs::create_dir_all(&d).unwrap();
            let p = download(&r, &d).unwrap();
            println!("{} {} bytes", p.display(), std::fs::metadata(&p).unwrap().len());
            std::fs::remove_dir_all(d).unwrap();
        }
        println!("this version: {:?}", check().unwrap());
    }
}
