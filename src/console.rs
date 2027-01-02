//! The web console: pages about one system, for a browser on this computer. Each
//! system has a port, so the browser keeps what it remembers about each apart.
//! Anyone on this computer can load the pages, which say no more than the system's
//! name. All else needs a token, which Halyard gives to the browser it opens.
use crate::api::{self, same, Listener, MOST_HEAD};
use crate::live::{self, Live, No};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The first port tried, and how many after it.
pub const PORTS: std::ops::Range<u16> = 8660..8760;
const MOST_BODY: u64 = 256 << 10;
/// How long a browser has to open the page it was sent to.
const OPENING: Duration = Duration::from_secs(120);
/// A browser keeps a few connections waiting for each window.
const MOST_CALLS: usize = 64;

const FILES: [(&str, &str, &[u8]); 11] = [
    ("/", "text/html; charset=utf-8", include_bytes!("../web/index.html")),
    ("/style.css", "text/css; charset=utf-8", include_bytes!("../web/style.css")),
    ("/app.js", "text/javascript; charset=utf-8", include_bytes!("../web/app.js")),
    ("/pages.js", "text/javascript; charset=utf-8", include_bytes!("../web/pages.js")),
    ("/prompts.js", "text/javascript; charset=utf-8", include_bytes!("../web/prompts.js")),
    ("/picker.js", "text/javascript; charset=utf-8", include_bytes!("../web/picker.js")),
    ("/catalogue.json", "application/json", include_bytes!("../web/catalogue.json")),
    ("/icon.svg", "image/svg+xml", include_bytes!("../assets/icon.svg")),
    ("/fonts/regular.otf", "font/otf", crate::ui::theme::SANS),
    ("/fonts/medium.otf", "font/otf", crate::ui::theme::MEDIUM),
    ("/fonts/mono.otf", "font/otf", crate::ui::theme::MONO),
];

/// What the pages say about the system, and the colours they wear.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown { pub name: String, pub production: bool, pub theme: String }

/// Who may use it: codes that work once, for a browser on its way, and tokens for those that came.
#[derive(Default)]
struct Keys { codes: Vec<(String, Instant)>, tokens: Vec<String> }
struct Inside { shown: Mutex<Shown>, keys: Mutex<Keys>, live: Live }
fn hold<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

pub struct Console { at: Listener, inside: Arc<Inside> }
impl Console {
    /// Start on the port it had before, or the first that's free. Never one of `others`.
    pub fn start(had: u16, others: &[u16], shown: Shown, live: Live) -> Result<Console, String> {
        let inside = Arc::new(Inside { shown: Mutex::new(shown), keys: Default::default(), live });
        let free = PORTS.filter(|p| *p != had && !others.contains(p));
        for port in (had > 0).then_some(had).into_iter().chain(free) {
            let i = inside.clone();
            match Listener::start(port, 0, MOST_CALLS, move |c, port| { let _ = answer(&c, port, &i); }) {
                Ok(at) => return Ok(Console { at, inside }),
                // Windows can keep a port to itself and say so this way.
                Err(e) if matches!(e.kind(), std::io::ErrorKind::AddrInUse | std::io::ErrorKind::PermissionDenied) => {}
                Err(e) => return Err(format!("The web console couldn't start. {e}")),
            }
        }
        Err(format!("The web console couldn't start, because ports {} to {} are all in use", PORTS.start, PORTS.end - 1))
    }
    pub fn port(&self) -> u16 { self.at.port }
    /// By number, as the name `localhost` can also lead to another program.
    pub fn address(&self) -> String { format!("http://127.0.0.1:{}/", self.at.port) }
    /// The address for one browser to come in by, once and soon. What follows the # isn't sent with a request.
    pub fn way_in(&self) -> Result<String, String> {
        let code = api::token()?;
        let mut k = hold(&self.inside.keys);
        k.codes.retain(|c| c.1.elapsed() < OPENING);
        k.codes.push((code.clone(), Instant::now()));
        Ok(format!("{}#code={code}", self.address()))
    }
    pub fn show(&self, s: Shown) { *hold(&self.inside.shown) = s; }
}

fn answer(s: &TcpStream, port: u16, inside: &Inside) -> std::io::Result<()> {
    let mut r = BufReader::new(s.take(MOST_HEAD));
    // None once the browser has nothing to ask after all.
    let mut line = || { let mut l = String::new(); r.read_line(&mut l).ok().filter(|_| l.ends_with('\n')).map(|_| l.trim_end().to_string()) };
    let Some(first) = line().filter(|l| !l.is_empty()) else { return Ok(()) };
    let (mut host, mut origin, mut token, mut length) = (String::new(), None, String::new(), None);
    loop {
        let Some(l) = line() else { return Ok(()) };
        if l.is_empty() { break; }
        match l.split_once(':') {
            Some((k, v)) if k.eq_ignore_ascii_case("host") => host = v.trim().to_string(),
            Some((k, v)) if k.eq_ignore_ascii_case("origin") => origin = Some(v.trim().to_string()),
            Some((k, v)) if k.eq_ignore_ascii_case("x-halyard") => token = v.trim().to_string(),
            Some((k, v)) if k.eq_ignore_ascii_case("content-length") => length = v.trim().parse::<u64>().ok(),
            _ => {}
        }
    }
    // Not for other web pages, even ones that reach this computer by another name.
    let ours = [format!("127.0.0.1:{port}"), format!("localhost:{port}")].contains(&host) && origin.is_none_or(|o| o == format!("http://{host}"));
    let mut parts = first.split(' ');
    let (method, path) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    let path = path.split('?').next().unwrap_or_default();
    let now = || hold(&inside.shown).clone();
    let plain = "text/plain; charset=utf-8";
    if !ours { return send(s, "403 Forbidden", plain, b"Only a browser on this computer can use this"); }
    if let Some(what) = path.strip_prefix("/api/") {
        let say = |code: &str, v: Value| send(s, code, "application/json", v.to_string().as_bytes());
        if method != "POST" { return say("405 Method Not Allowed", json!({ "error": "Send a POST" })); }
        let allowed = hold(&inside.keys).tokens.iter().any(|t| same(t, &token));
        if what != "enter" && !allowed { return say("401 Unauthorized", json!({ "error": "Open this page from Halyard" })); }
        let Some(length) = length.filter(|n| *n <= MOST_BODY) else { return say("413 Content Too Large", json!({ "error": "That's too long to send" })) };
        r.get_mut().set_limit(length);
        let mut body = vec![0; length as usize];
        if r.read_exact(&mut body).is_err() { return Ok(()); }
        let Ok(v) = serde_json::from_slice::<Value>(&body) else { return say("400 Bad Request", json!({ "error": "That isn't JSON" })) };
        let text = |k: &str| v[k].as_str().unwrap_or_default();
        let live = &inside.live;
        let a = match what {
            "enter" => {
                let mut k = hold(&inside.keys);
                let Some(i) = k.codes.iter().position(|c| c.1.elapsed() < OPENING && same(&c.0, text("code"))) else { drop(k); return say("401 Unauthorized", json!({ "error": "Open this page from Halyard" })) };
                k.codes.remove(i);
                api::token().map_err(No::Said).map(|t| { k.tokens.push(t.clone()); json!({ "token": t }) })
            }
            "state" => Ok(json!({ "user": live.user() })),
            "list" => live.list(text("name"), &v["values"].as_array().map(|a| a.iter().map(|v| v.as_str().unwrap_or_default().to_string()).collect::<Vec<_>>()).unwrap_or_default()),
            "command" => live.describe(text("name")).map(|x| json!({ "xml": &*x, "present": crate::present::of(text("name")).map(|e| e.keys.iter().map(|k| k.0).collect::<Vec<_>>()) })),
            "names" => live.names(&v),
            "present" => live.present(text("name"), &v["given"]),
            "run" => live.run(text("command"), v["sure"] == true, now().production),
            "may" => live.may(&v["commands"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect::<Vec<_>>()).unwrap_or_default(), &v["given"]),
            "stop" => live.stop(),
            _ => return say("404 Not Found", json!({ "error": "There's no such thing to ask for" })),
        };
        return match a {
            Ok(v) => say("200 OK", v),
            Err(No::Said(e)) => say("200 OK", json!({ "error": e })),
            Err(No::Ask(why)) => say("200 OK", json!({ "ask": why })),
            Err(No::Busy) => say("200 OK", json!({ "error": "Another command is still running. Wait for it to finish, or stop it" })),
        };
    }
    if method != "GET" { return send(s, "405 Method Not Allowed", plain, b"There's nothing to send here"); }
    match path {
        "/system.json" => { let n = now(); send(s, "200 OK", "application/json", json!({ "name": n.name, "production": n.production }).to_string().as_bytes()) }
        "/lists.json" => send(s, "200 OK", "application/json", live::about().to_string().as_bytes()),
        "/theme.css" => send(s, "200 OK", "text/css; charset=utf-8", now().theme.as_bytes()),
        _ => match FILES.iter().find(|f| f.0 == path) { Some((_, kind, body)) => send(s, "200 OK", kind, body), None => send(s, "404 Not Found", plain, b"There's no such page") },
    }
}
fn send(mut s: &TcpStream, code: &str, kind: &str, body: &[u8]) -> std::io::Result<()> {
    write!(s, "HTTP/1.1 {code}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nContent-Security-Policy: default-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCross-Origin-Resource-Policy: same-origin\r\nConnection: close\r\n\r\n", body.len())?;
    s.write_all(body)?;
    s.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    fn ask(port: u16, text: &str) -> String { let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap(); s.write_all(text.as_bytes()).unwrap(); let mut b = vec![]; let _ = s.read_to_end(&mut b); String::from_utf8_lossy(&b).into_owned() }
    /// Lists and commands are answered by the demo system.
    struct Demo(crate::host::Login);
    impl live::Reach for Demo {
        fn user(&self) -> String { "demo".into() }
        fn database(&self) -> Result<crate::host::database::Database, crate::net::Error> { crate::host::database::Database::connect(&self.0, 3) }
        fn files(&self) -> Result<crate::host::files::Files, crate::net::Error> { crate::host::files::Files::connect(&self.0, 3) }
    }
    fn live() -> Live { on(crate::demo::start().unwrap()) }
    fn on(d: crate::demo::Demo) -> Live { Live::new(Box::new(Demo(crate::host::Login { host: "127.0.0.1".into(), user: "DEMO".into(), secret: Arc::new(crate::host::secret::Secret::typed(zeroize::Zeroizing::new("demo".to_string()))), tls: false, pin: String::new(), ports: d.ports, level: None }))) }
    fn shown(name: &str) -> Shown { Shown { name: name.into(), production: true, theme: ":root{--bg:#123456}".into() } }
    #[test]
    fn limited_users_run_only_what_they_may() {
        let l = on(crate::demo::limited().unwrap());
        // However it's written.
        for c in ["CRTLIB LIB(X)", "crtlib x", "QSYS/CRTLIB LIB(X)", "?CRTLIB LIB(X)", "A: CRTLIB LIB(X)", "/* DSPLIBL */ CRTLIB X", "SBMJOB CMD(DSPLIBL)"] { assert!(matches!(l.run(c, true, false), Err(No::Said(e)) if e.contains("limited capability")), "{c}"); }
        assert_eq!(l.run("DSPLIBL", false, false).unwrap()["ok"], true);
        let no = l.may(&["CRTLIB".into(), "DSPLIBL".into()], &json!({})).unwrap()["no"].clone();
        assert!(no["CRTLIB"].is_string() && no["DSPLIBL"].is_null());
    }
    #[test]
    fn prompts_list_names() {
        let l = live();
        let names = |v: Value| { let r = l.names(&v).unwrap(); (r["rows"].as_array().unwrap().iter().map(|r| r[0].as_str().unwrap().to_string()).collect::<Vec<_>>(), r["complete"] == true) };
        assert_eq!(names(json!({ "kind": "*LIB" })), (vec!["DEMOLIB".into(), "QGPL".into(), "APPLIB".into(), "SHARED".into()], true));
        // The system's are only looked through for something.
        assert_eq!(names(json!({ "kind": "*PGM" })), (vec!["CUS001".into(), "ORD100".into()], false));
        assert_eq!(names(json!({ "kind": "*PGM", "start": "qc" })), (vec!["QCMD".into(), "QCMDEXC".into()], true));
        assert_eq!(names(json!({ "kind": "*PGM", "library": "demolib" })), (vec!["CUS001".into(), "ORD100".into()], true));
        assert!(l.names(&json!({ "kind": "*PGM", "library": "A' OR '1" })).is_err() && l.names(&json!({ "kind": "*P'" })).is_err() && l.names(&json!({ "kind": "member", "file": "" })).is_err());
    }
    #[test]
    fn change_commands_know_what_is_set_now() {
        let l = live();
        let v = l.present("CHGUSRPRF", &json!({ "USRPRF": "rpatel" })).unwrap();
        assert_eq!(v["values"], json!({ "STATUS": "*ENABLED", "INLPGM": "APPLIB/CUS001", "TEXT": "'Rina''s orders desk'", "PWDEXPITV": "*SYSVAL", "SPCAUT": "*JOBCTL   *SPLCTL" }));
        let v = l.present("CHGUSRPRF", &json!({ "USRPRF": "MGARCIA" })).unwrap();
        assert_eq!((&v["values"]["SPCAUT"], &v["values"]["TEXT"], &v["values"]["INLPGM"]), (&json!("*NONE"), &json!("*BLANK"), &json!("*NONE")));
        assert_eq!(l.run("CHGUSRPRF USRPRF(MGARCIA) TEXT('Mia''s desk')", true, false).unwrap()["ok"], true);
        assert_eq!(l.present("CHGUSRPRF", &json!({ "USRPRF": "MGARCIA" })).unwrap()["values"]["TEXT"], "'Mia''s desk'");
        assert_eq!(l.present("CHGUSRPRF", &json!({ "USRPRF": "NOBODY" })).unwrap(), json!({ "missing": true }));
        assert_eq!(l.present("CHGUSRPRF", &json!({ "USRPRF": "*ALL" })).unwrap(), json!({}));
        assert_eq!(l.present("CRTLIB", &json!({})).unwrap(), json!({}));
    }
    #[test]
    fn serves_its_pages_to_this_computer_only() {
        let c = Console::start(0, &[], shown("A \"B\""), live()).unwrap();
        let p = c.port();
        let get = |path: &str, more: &str| ask(p, &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\n{more}\r\n"));
        for (path, kind, body) in FILES { let a = get(path, ""); assert!(a.starts_with("HTTP/1.1 200") && a.contains(&format!("Content-Type: {kind}\r\nContent-Length: {}\r\n", body.len())) && a.contains("frame-ancestors 'none'"), "{path}"); }
        assert!(get("/?x", "").contains("<!DOCTYPE html>"));
        assert!(get("/theme.css", "").ends_with("#123456}"));
        assert!(get("/system.json", &format!("Origin: http://127.0.0.1:{p}\r\n")).ends_with(r#"{"name":"A \"B\"","production":true}"#));
        c.show(shown("New"));
        assert!(get("/system.json", "").contains(r#""New""#));
        assert!(get("/system.json", "Origin: http://evil.example\r\n").starts_with("HTTP/1.1 403"));
        assert!(ask(p, "GET / HTTP/1.1\r\nHost: evil.example\r\n\r\n").starts_with("HTTP/1.1 403"));
        assert!(!get("/lists.json", "").contains(" FROM "));
        assert!(ask(p, &format!("POST / HTTP/1.1\r\nHost: localhost:{p}\r\n\r\n")).starts_with("HTTP/1.1 405"));
        assert!(get("/../Cargo.toml", "").starts_with("HTTP/1.1 404"));
        assert_eq!(ask(p, "\r\n"), "");
    }
    #[test]
    fn only_a_browser_that_halyard_opened_gets_in() {
        let c = Console::start(0, &[], shown("A"), live()).unwrap();
        let p = c.port();
        let post = |what: &str, key: &str, more: &str, body: Value| {
            let b = body.to_string();
            let a = ask(p, &format!("POST /api/{what} HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nX-Halyard: {key}\r\n{more}Content-Length: {}\r\n\r\n{b}", b.len()));
            (a.split(' ').nth(1).unwrap_or_default().to_string(), serde_json::from_str::<Value>(a.split_once("\r\n\r\n").map_or("", |x| x.1)).unwrap_or_default())
        };
        assert_eq!(post("state", "", "", json!({})).0, "401");
        assert_eq!(post("enter", "", "", json!({ "code": "" })).0, "401");
        let way = c.way_in().unwrap();
        let code = way.split_once("#code=").unwrap().1;
        assert_eq!(post("state", code, "", json!({})).0, "401");
        assert_eq!(post("enter", "", "Origin: http://evil.example\r\n", json!({ "code": code })).0, "403");
        let token = post("enter", "", "", json!({ "code": code })).1["token"].as_str().unwrap().to_string();
        assert_eq!(post("enter", "", "", json!({ "code": code })).0, "401", "a code works once");
        assert_eq!(post("state", &token, "", json!({})).1["user"], "DEMO");
        // A list, a command's description, and a command that's asked about first.
        let l = post("list", &token, "", json!({ "name": "work/active-jobs", "values": [] })).1;
        assert!(l["rows"].as_array().is_some_and(|r| !r.is_empty() && r[0].as_array().unwrap().len() == 11), "{l}");
        assert!(post("list", &token, "", json!({ "name": "db/files", "values": ["A'B"] })).1["error"].is_string());
        assert!(post("list", &token, "", json!({ "name": "nope" })).1["error"].is_string());
        let x = post("command", &token, "", json!({ "name": "CRTLIB" })).1;
        assert!(x["xml"].as_str().is_some_and(|x| x.starts_with("<QcdCLCmd")), "{x}");
        assert!(post("command", &token, "", json!({ "name": "X') Y('" })).1["error"].is_string());
        assert!(post("command", &token, "", json!({ "name": "NOSUCH" })).1["error"].as_str().unwrap().contains("NOSUCH"));
        let r = post("run", &token, "", json!({ "command": "DSPLIBL" })).1;
        assert!(r["ask"].is_null() && r["ok"] == true && r["printed"][0]["lines"][0].as_str().unwrap().contains("Library List") && r["printed"][0]["kept"] == false, "{r}");
        // What the user can't do is known before they try, and so is whose it is.
        let may = |given: Value| post("may", &token, "", json!({ "commands": ["CLRLIB", "DLTLIB", "DSPLIB", "ENDJOB"], "given": given })).1;
        let r = may(json!({ "LIB": "APPLIB", "JOB": "123456/OPERATOR/NIGHTLY" }));
        assert!(r["no"]["DLTLIB"].as_str().unwrap().contains("*OBJEXIST") && r["no"]["DSPLIB"].is_null() && r["no"]["ENDJOB"].as_str().unwrap().contains("*JOBCTL") && r["owner"] == "OPERATOR", "{r}");
        assert_eq!(may(json!({ "LIB": "SHARED", "JOB": "123456/DEMO/MINE" })), json!({ "no": {}, "owner": "MGARCIA" }));
        assert_eq!(may(json!({ "LIB": "DEMOLIB" })), json!({ "no": {}, "owner": "" }));
        let r = post("run", &token, "", json!({ "command": "DLTLIB LIB(OLD)" })).1;
        assert!(r["ask"].is_string() && r["ok"].is_null(), "{r}");
        let r = post("run", &token, "", json!({ "command": "DLTLIB LIB(OLD)", "sure": true })).1;
        assert!(r["ok"] == true && r["messages"][0]["id"] == "CPC2110", "{r}");
        let r = post("run", &token, "", json!({ "command": "NOSUCH", "sure": true })).1;
        assert!(r["ok"] == false && r["error"].is_string(), "{r}");
        assert!(post("stop", &token, "", json!({})).1["error"].is_string());
        // Gone with the console.
        drop(c);
        let c = Console::start(p, &[], shown("A"), live()).unwrap();
        let p = c.port();
        assert!(ask(p, &format!("POST /api/state HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nX-Halyard: {token}\r\nContent-Length: 2\r\n\r\n{{}}")).starts_with("HTTP/1.1 401"));
    }
    #[test]
    fn each_has_its_own_port() {
        let a = Console::start(0, &[], shown("A"), live()).unwrap();
        let b = Console::start(a.port(), &[], shown("B"), live()).unwrap();
        assert!(a.port() != b.port() && PORTS.contains(&b.port()));
        let c = Console::start(0, &PORTS.take(50).collect::<Vec<_>>(), shown("C"), live()).unwrap();
        assert!(c.port() >= PORTS.start + 50);
    }
    #[test]
    fn every_command_is_on_one_page() {
        let v: serde_json::Value = serde_json::from_slice(include_bytes!("../web/catalogue.json")).unwrap();
        let commands = v["commands"].as_object().unwrap();
        let (mut seen, mut pages) = (std::collections::HashSet::new(), std::collections::HashSet::new());
        for a in v["areas"].as_array().unwrap() { for p in a["pages"].as_array().unwrap() {
            assert!(pages.insert(format!("{}/{}", a["id"], p["id"])) && !p["name"].as_str().unwrap().is_empty());
            for c in p["commands"].as_array().unwrap() { let c = c.as_str().unwrap(); assert!(commands.contains_key(c) && seen.insert(c), "{c}"); }
        } }
        assert!(seen.len() == commands.len() && seen.len() > 2000, "{} of {}", seen.len(), commands.len());
        assert!(commands.values().all(|c| !c[0].as_str().unwrap().is_empty()));
        // Left out on purpose.
        for c in ["STRSEU", "STRPDM", "STRSST", "RTVJOBA", "DCL", "GOTO"] { assert!(!seen.contains(c), "{c}"); }
    }
}
