//! The web server for the REST API and for AI tools. It only listens on this
//! computer, and every request must carry the token from Preferences. Each has its
//! own, as the REST API reaches terminals that AI tools mustn't.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

pub const PORT: u16 = 8652;
pub const MOST_HEAD: u64 = 16 << 10;
const MOST_BODY: usize = 1 << 20;
const MOST_CALLS: usize = 16;
/// Longer than anything the app lets a call take.
const PATIENCE: Duration = Duration::from_secs(660);

pub enum Answer { Json(u16, Value), Png(Vec<u8>), Text(String), Empty(u16) }
impl Answer {
    pub fn error(code: u16, why: impl Into<String>) -> Answer { Answer::Json(code, json!({ "error": why.into() })) }
}
/// A request waiting for the app. Dropping it unanswered says so to the caller.
pub struct Call { pub method: String, pub path: String, pub body: Value, /// MCP-Protocol-Version, Mcp-Method and Mcp-Name, if sent.
    pub mcp: [Option<String>; 3], pub reply: mpsc::Sender<Answer> }
/// The tokens for the REST API and for AI tools, whichever are on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Keys { pub api: Option<String>, pub ai: Option<String> }

/// A port on this computer that hands each connection to a thread of its own.
pub struct Listener { pub port: u16, stop: Arc<AtomicBool>, thread: Option<std::thread::JoinHandle<()>> }
impl Listener {
    /// Port 0 is any that's free. One in use is tried again `tries` times, and more than `most` connections at once are turned away.
    pub fn start(port: u16, mut tries: u32, most: usize, handle: impl Fn(TcpStream, u16) + Send + Sync + 'static) -> std::io::Result<Listener> {
        let l = loop {
            match TcpListener::bind((Ipv4Addr::LOCALHOST, port)) {
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && tries > 0 => { tries -= 1; std::thread::sleep(Duration::from_millis(50)); }
                l => break l?,
            }
        };
        let port = l.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let (ended, handle, open) = (stop.clone(), Arc::new(handle), Arc::new(AtomicUsize::new(0)));
        let thread = std::thread::spawn(move || for s in l.incoming() {
            if ended.load(Ordering::SeqCst) { return; }
            let Ok(s) = s else { std::thread::sleep(Duration::from_millis(50)); continue };
            if open.fetch_add(1, Ordering::SeqCst) >= most { open.fetch_sub(1, Ordering::SeqCst); continue; }
            let (handle, open) = (handle.clone(), open.clone());
            std::thread::spawn(move || {
                let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
                let _ = s.set_write_timeout(Some(Duration::from_secs(10)));
                handle(s, port);
                open.fetch_sub(1, Ordering::SeqCst);
            });
        });
        Ok(Listener { port, stop, thread: Some(thread) })
    }
}
impl Drop for Listener {
    /// Wait until the port is free, because it may be used again at once.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // The connection wakes the thread up to see that it should stop.
        let woken = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, self.port).into(), Duration::from_millis(200)).is_ok();
        if let Some(t) = self.thread.take().filter(|_| woken) { let _ = t.join(); }
    }
}

pub struct Server { pub port: u16, pub keys: Keys, _at: Listener, pub calls: mpsc::Receiver<Call> }
impl Server {
    /// `wake` runs whenever a call arrives.
    pub fn start(port: u16, keys: &Keys, wake: impl Fn() + Send + Sync + 'static) -> Result<Server, String> {
        if keys.api.iter().chain(&keys.ai).any(|t| t.len() < 16) { return Err("The API needs a token of at least 16 characters".into()); }
        let ((tx, calls), key) = (mpsc::channel(), keys.clone());
        // A Mac can hold on to a port for a moment after the server that had it stops.
        let at = Listener::start(port, 20, MOST_CALLS, move |s, port| {
            let a = match request(&s, &key, port) {
                Err(a) => a,
                Ok((method, path, body, mcp)) => {
                    let (reply, answer) = mpsc::channel();
                    let _ = tx.send(Call { method, path, body, mcp, reply });
                    wake();
                    answer.recv_timeout(PATIENCE).unwrap_or_else(|_| Answer::error(503, "Halyard stopped before answering"))
                }
            };
            let _ = respond(&s, a);
        }).map_err(|e| format!("The API couldn't use port {port}. {e}"))?;
        Ok(Server { port: at.port, keys: keys.clone(), _at: at, calls })
    }
}

/// A new random token.
pub fn token() -> Result<String, String> {
    let mut b = [0u8; 24];
    getrandom::fill(&mut b).map_err(|e| format!("Couldn't make a token. {e}"))?;
    Ok(b.iter().map(|b| format!("{b:02x}")).collect())
}
/// Compare without giving away how much matched.
pub fn same(a: &str, b: &str) -> bool { a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |n, (a, b)| n | (a ^ b)) == 0 }

type Request = (String, String, Value, [Option<String>; 3]);
fn request(s: &TcpStream, keys: &Keys, port: u16) -> Result<Request, Answer> {
    let bad = |why: &str| Answer::error(400, why);
    let mut r = BufReader::new(s.take(MOST_HEAD));
    let mut line = || { let mut l = String::new(); match r.read_line(&mut l) { Ok(n) if n > 0 && l.ends_with('\n') => Ok(l.trim_end().to_string()), _ => Err(bad("The request couldn't be read")) } };
    let first = line()?;
    let mut parts = first.split(' ');
    let (Some(method), Some(path), Some("HTTP/1.1" | "HTTP/1.0")) = (parts.next(), parts.next(), parts.next()) else { return Err(bad("This isn't an HTTP request")) };
    let (mut auth, mut host, mut length, mut browser) = (String::new(), String::new(), 0usize, false);
    let mut mcp = [None, None, None];
    loop {
        let l = line()?;
        if l.is_empty() { break; }
        let Some((k, v)) = l.split_once(':') else { return Err(bad("A header couldn't be read")) };
        match k.to_ascii_lowercase().as_str() {
            "authorization" => auth = v.trim().into(),
            "host" => host = v.trim().into(),
            "origin" => browser = true,
            "mcp-protocol-version" => mcp[0] = Some(v.trim().into()),
            "mcp-method" => mcp[1] = Some(v.trim().into()),
            "mcp-name" => mcp[2] = Some(v.trim().into()),
            "content-length" => length = v.trim().parse().map_err(|_| bad("Content-Length isn't a number"))?,
            "transfer-encoding" => return Err(bad("Send the body with a Content-Length")),
            _ => {}
        }
    }
    // Web pages have no business here, even ones that reach this computer by another name.
    if browser || ![format!("127.0.0.1:{port}"), format!("localhost:{port}")].contains(&host) { return Err(Answer::error(403, "Only programs on this computer can use the API")); }
    let path = path.trim_end_matches('/');
    let Some(token) = (if path == "/mcp" { &keys.ai } else { &keys.api }) else { return Err(Answer::error(404, "This is turned off in Halyard's preferences")) };
    if !auth.split_once(' ').is_some_and(|(k, t)| k.eq_ignore_ascii_case("bearer") && same(t.trim(), token)) { return Err(Answer::error(401, "Send the token from Halyard's preferences, as Authorization: Bearer <token>")); }
    if length > MOST_BODY { return Err(Answer::error(413, "The body is larger than 1 MB")); }
    r.get_mut().set_limit(length as u64);
    let mut body = vec![0u8; length];
    r.read_exact(&mut body).map_err(|_| bad("The body is shorter than its Content-Length"))?;
    let body = if body.is_empty() { Value::Null } else { serde_json::from_slice(&body).map_err(|e| bad(&format!("The body isn't valid JSON: {e}")))? };
    Ok((method.into(), path.into(), body, mcp))
}
fn respond(mut s: &TcpStream, a: Answer) -> std::io::Result<()> {
    let (code, kind, body) = match a { Answer::Json(c, v) => (c, "application/json", format!("{v}\n").into_bytes()), Answer::Png(b) => (200, "image/png", b), Answer::Text(t) => (200, "text/plain; charset=utf-8", t.into_bytes()), Answer::Empty(c) => (c, "text/plain", vec![]) };
    let word = match code { 200 => "OK", 201 => "Created", 202 => "Accepted", 400 => "Bad Request", 401 => "Unauthorized", 403 => "Forbidden", 404 => "Not Found", 405 => "Method Not Allowed", 409 => "Conflict", 413 => "Content Too Large", 504 => "Gateway Timeout", _ => "Error" };
    write!(s, "HTTP/1.1 {code} {word}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n", body.len())?;
    s.write_all(&body)?;
    s.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ask(port: u16, text: &str) -> String { let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap(); s.write_all(text.as_bytes()).unwrap(); let mut o = String::new(); let _ = s.read_to_string(&mut o); o }
    #[test]
    fn only_lets_in_programs_with_the_token() {
        let t = token().unwrap();
        let keys = |t: &str| Keys { api: Some(t.into()), ai: None };
        assert!(t.len() == 48 && Server::start(0, &keys("short"), || {}).is_err());
        let s = Server::start(0, &keys(&t), || {}).unwrap();
        let p = s.port;
        let get = |extra: &str| ask(p, &format!("GET /v1/x HTTP/1.1\r\n{extra}\r\n"));
        let host = format!("Host: localhost:{p}\r\n");
        assert!(get(&host).starts_with("HTTP/1.1 401"));
        assert!(get(&format!("{host}Authorization: Bearer {}\r\n", "0".repeat(48))).starts_with("HTTP/1.1 401"));
        assert!(get(&format!("{host}Authorization: Bearer {t}\r\nOrigin: http://evil.example\r\n")).starts_with("HTTP/1.1 403"));
        assert!(get(&format!("Host: evil.example\r\nAuthorization: Bearer {t}\r\n")).starts_with("HTTP/1.1 403"));
        assert!(ask(p, &format!("POST /v1/x HTTP/1.1\r\n{host}Authorization: Bearer {t}\r\nContent-Length: 9999999\r\n\r\n")).starts_with("HTTP/1.1 413"));
        assert!(ask(p, &format!("POST /v1/x HTTP/1.1\r\n{host}Authorization: Bearer {t}\r\nContent-Length: 2\r\n\r\n{{x")).contains("isn't valid JSON"));
        assert!(s.calls.try_recv().is_err());
        let h = std::thread::spawn(move || ask(p, &format!("POST /v1/x/ HTTP/1.1\r\n{host}Authorization: Bearer {t}\r\nContent-Length: 7\r\n\r\n{{\"a\":1}}")));
        let c = s.calls.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!((c.method.as_str(), c.path.as_str(), &c.body), ("POST", "/v1/x", &json!({"a": 1})));
        c.reply.send(Answer::Json(200, json!({"ok": true}))).unwrap();
        assert!(h.join().unwrap().ends_with("{\"ok\":true}\n"));
        // It can start again on the same port at once, as it does for a new token.
        // Below the ports the system hands out, so nothing else takes it in between.
        drop(s);
        let (p, mut s) = (20_000..30_000).find_map(|p| Some((p, Server::start(p, &keys(&token().unwrap()), || {}).ok()?))).unwrap();
        for _ in 0..20 { drop(s); s = Server::start(p, &keys(&token().unwrap()), || {}).unwrap(); }
    }
    #[test]
    fn each_token_opens_one_door() {
        let (api, ai) = (token().unwrap(), token().unwrap());
        let code = |s: &Server, path: &str, t: &str| ask(s.port, &format!("GET {path} HTTP/1.1\r\nHost: localhost:{}\r\nAuthorization: Bearer {t}\r\n\r\n", s.port))[9..12].to_string();
        let s = Server::start(0, &Keys { api: Some(api.clone()), ai: Some(ai.clone()) }, || {}).unwrap();
        assert_eq!([code(&s, "/v1/sessions", &ai), code(&s, "/mcp", &api), code(&s, "/mcp/", &api), code(&s, "//mcp", &ai)], ["401"; 4]);
        let s = Server::start(0, &Keys { api: None, ai: Some(ai.clone()) }, || {}).unwrap();
        assert_eq!([code(&s, "/v1/sessions", &ai), code(&s, "/v1/sessions", &api)], ["404"; 2]);
    }
}
