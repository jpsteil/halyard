//! Network print server client: list, read and manage spooled files.
use super::{auth, command::quoted, database::{Database, Failure, Kind, Outcome}, packet::*, scs, Login};
use crate::ebcdic;
use crate::net::{Error, Result, Stream};
use std::time::{Duration, Instant};

const SPOOLED_FILE: u16 = 1;
/// Set on every reply except the last.
const MORE_REPLIES: u32 = 0x8000_0000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spooled {
    pub name: String, pub number: u32, pub job: String, pub user: String, pub job_number: String,
    pub queue: String, pub library: String, pub status: String, pub pages: u32, pub user_data: String,
    pub form: String, pub date: String, pub time: String, pub kind: String,
    /// The server's own identifier, echoed back when acting on the file.
    id: Vec<u8>,
}

impl Spooled {
    /// Whether it's text that `pages` can lay out.
    pub fn readable(&self) -> bool { self.kind.is_empty() || self.kind == "*SCS" }
    /// Same spooled file, whatever its current status.
    pub fn same(&self, o: &Spooled) -> bool { (&self.name, self.number, &self.job, &self.user, &self.job_number, &self.date, &self.time) == (&o.name, o.number, &o.job, &o.user, &o.job_number, &o.date, &o.time) }
}
/// Whether the system finds this text just as Halyard does: these characters are the same in every code page.
pub fn plain(text: &str) -> bool { !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || " .,:;-_/%&()+*<>=?'\"".contains(c)) }
/// How often text is in each of these files, whatever its case, as the system's own SQL service
/// counts it. Nothing is said of a file it couldn't read, or that's empty. Older systems don't have the service.
pub fn search(d: &mut Database, files: &[Spooled], text: &str) -> std::result::Result<Vec<Option<usize>>, Failure> {
    let list: Vec<String> = files.iter().enumerate().map(|(i, f)| format!("SELECT {i} AS N, {} AS J, {} AS S, {} AS K FROM SYSIBM.SYSDUMMY1", quoted(&format!("{}/{}/{}", f.job_number, f.user, f.job)), quoted(&f.name), f.number)).collect();
    let sql = format!("SELECT F.N, SUM((LENGTH(D.T) - LENGTH(REPLACE(UPPER(D.T), {}, ''))) / {}) AS HITS FROM ({}) F, LATERAL (SELECT SPOOLED_DATA AS T FROM TABLE(SYSTOOLS.SPOOLED_FILE_DATA(JOB_NAME => F.J, SPOOLED_FILE_NAME => F.S, SPOOLED_FILE_NUMBER => F.K, IGNORE_ERRORS => 'YES')) X) D GROUP BY F.N",
        quoted(&text.to_ascii_uppercase()), text.len(), list.join(" UNION ALL "));
    let mut out = vec![None; files.len()];
    for r in d.run(&sql, Kind::Query, 0, files.len())?.iter().filter_map(|o| match o { Outcome::Rows(r) => Some(&r.rows), _ => None }).flatten() {
        let n = |i: usize| r.get(i).and_then(|v| v.show().trim().parse::<usize>().ok());
        if let Some(o) = n(0).and_then(|i| out.get_mut(i)) { *o = n(1); }
    }
    Ok(out)
}
pub fn newest_first(v: &mut [Spooled]) {
    v.sort_by(|a, b| (&b.date, &b.time, b.number).cmp(&(&a.date, &a.time, a.number)));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action { Hold = 6, Release = 7, Delete = 10 }

pub struct Spool { s: Stream, request: u32 }

/// Attribute list: count, entry size, (id, type, length, offset) entries, then values.
fn attributes(items: &[(u16, u16, Vec<u8>)]) -> Vec<u8> {
    let mut head = (items.len() as u16).to_be_bytes().to_vec();
    head.extend(12u16.to_be_bytes());
    let mut values = vec![];
    for (id, kind, v) in items {
        // Offsets count from the start of the section, including its header.
        let at = 6 + 4 + 12 * items.len() + values.len();
        head.extend(id.to_be_bytes());
        head.extend(kind.to_be_bytes());
        head.extend((v.len() as u32).to_be_bytes());
        head.extend((at as u32).to_be_bytes());
        values.extend_from_slice(v);
    }
    head.extend(values);
    head
}
/// Null-terminated text. Requests must use type 5; other string types are ignored as filters.
fn text_attr(id: u16, s: &str) -> (u16, u16, Vec<u8>) { let mut v = ebcdic::encode(s); v.push(0); (id, 5, v) }

struct Attributes<'a>(&'a [u8]);
impl Attributes<'_> {
    fn raw(&self, id: u16) -> Option<(u16, &[u8])> {
        let n = u16::from_be_bytes(self.0.get(..2)?.try_into().ok()?) as usize;
        let step = u16::from_be_bytes(self.0.get(2..4)?.try_into().ok()?) as usize;
        for i in 0..n {
            let e = self.0.get(4 + i * step..4 + i * step + 12)?;
            if u16::from_be_bytes([e[0], e[1]]) != id { continue; }
            let word = |k: usize| u32::from_be_bytes([e[k], e[k + 1], e[k + 2], e[k + 3]]) as usize;
            let at = word(8).checked_sub(6)?;
            return Some((u16::from_be_bytes([e[2], e[3]]), self.0.get(at..at.checked_add(word(4))?)?));
        }
        None
    }
    fn text(&self, id: u16) -> String {
        self.raw(id).map(|(_, b)| ebcdic::decode(b.split(|&c| c == 0).next().unwrap_or_default()).trim().to_string()).unwrap_or_default()
    }
    fn number(&self, id: u16) -> u32 {
        match self.raw(id) {
            Some((1..=4, b)) => b.iter().fold(0, |n, &x| n << 8 | x as u32),
            Some(_) => self.text(id).parse().unwrap_or(0),
            None => 0,
        }
    }
}

fn request(action: u16) -> Packet {
    let mut t = action.to_be_bytes().to_vec();
    t.resize(12, 0);
    Packet::new(PRINT, SPOOLED_FILE, &t)
}
fn failure(r: &Packet, rc: u16) -> Error {
    let msg = r.sections().iter().find(|s| s.0 == 8).map(|s| Attributes(s.1)).map(|a| (a.text(0x93), a.text(0x80)));
    Error::Host(match (msg, rc) {
        (Some((id, text)), _) if !text.is_empty() => format!("{text} ({id})"),
        (_, 8) => "You don't have authority to this SPOOL file".into(),
        (_, 0x1E) => "That SPOOL file no longer exists".into(),
        _ => format!("The print server returned code {rc:04X}"),
    })
}

/// CYYMMDD to ISO.
fn date(s: &str) -> String {
    if s.len() == 7 && s.bytes().all(|b| b.is_ascii_digit()) {
        format!("{}{}-{}-{}", if &s[..1] == "0" { "19" } else { "20" }, &s[1..3], &s[3..5], &s[5..7])
    } else { s.to_string() }
}
fn time(s: &str) -> String {
    if s.len() == 6 && s.is_ascii() { format!("{}:{}:{}", &s[..2], &s[2..4], &s[4..6]) } else { s.to_string() }
}

impl Spool {
    pub fn connect(l: &Login, password_level: u8) -> Result<Spool> {
        Ok(Spool { s: auth::start(l, PRINT, l.ports.print, password_level)?, request: 0 })
    }

    pub fn socket(&self) -> std::io::Result<std::net::TcpStream> { self.s.socket() }
    /// See `Stream::ended`.
    pub fn ended(&mut self) -> bool { self.s.ended() }

    /// List files, handing them over in batches as they arrive in the server's
    /// order. `user` may be a profile name, `*CURRENT` or `*ALL`.
    ///
    /// Return `false` from `batch` to stop; the result is then `Ok(false)` and
    /// this connection must be dropped, since replies are still in flight.
    pub fn list(&mut self, user: &str, batch: impl FnMut(Vec<Spooled>) -> bool) -> Result<bool> {
        // A busy system can take minutes to begin answering.
        self.s.set_read_timeout(Some(Duration::from_secs(600)))?;
        let r = self.list_batches(user, batch);
        self.s.set_read_timeout(Some(Duration::from_secs(60)))?;
        r
    }
    fn list_batches(&mut self, user: &str, mut batch: impl FnMut(Vec<Spooled>) -> bool) -> Result<bool> {
        // Over a million files; each arrives in about 400 bytes.
        const MOST: usize = 1 << 30;
        let mut held = 0;
        const WANTED: [u16; 14] = [0x68, 0x69, 0x3B, 0x3E, 0x3C, 0x4A, 0x49, 0x6A, 0x6F, 0x74, 0x30, 0x22, 0x6E, 0x5A];
        let mut ids = (WANTED.len() as u16).to_be_bytes().to_vec();
        ids.extend(2u16.to_be_bytes());
        ids.extend(WANTED.iter().flat_map(|i| i.to_be_bytes()));
        let ask = request(0x16).section(6, &attributes(&[text_attr(0x3E, &user.to_uppercase())])).section(7, &ids);
        self.send(ask)?;
        let mut out = vec![];
        let mut flushed: Option<Instant> = None;
        let mut failed = None;
        loop {
            let r = self.receive()?;
            held += r.0.len();
            if held > MOST { return Err(Error::Protocol("a list too large to hold in memory".into())); }
            match r.u16(26)? {
                0 => {
                    let sec = r.sections();
                    let id = sec.iter().find(|s| s.0 == 1).map(|s| s.1);
                    if let (Some(id), Some(a)) = (id, sec.iter().find(|s| s.0 == 8).map(|s| Attributes(s.1))) {
                        out.push(Spooled {
                            name: a.text(0x68), number: a.number(0x69), job: a.text(0x3B), user: a.text(0x3E), job_number: a.text(0x3C),
                            queue: a.text(0x4A), library: a.text(0x49), status: a.text(0x6A), pages: a.number(0x6F), user_data: a.text(0x74),
                            form: a.text(0x30), date: date(&a.text(0x22)), time: time(&a.text(0x6E)), kind: a.text(0x5A), id: id.to_vec(),
                        });
                    }
                }
                0x14 => {}
                rc => failed = Some(failure(&r, rc)),
            }
            if r.u32(22)? & MORE_REPLIES == 0 { break; }
            if !out.is_empty() && flushed.is_none_or(|t| t.elapsed() > Duration::from_millis(200)) {
                if !batch(std::mem::take(&mut out)) { return Ok(false); }
                flushed = Some(Instant::now());
            }
        }
        if !out.is_empty() { batch(out); }
        failed.map_or(Ok(true), Err)
    }

    fn call(&mut self, p: Packet) -> Result<Packet> {
        self.send(p)?;
        self.receive()
    }
    /// Number each request so a stray reply can't be taken for its answer.
    fn send(&mut self, mut p: Packet) -> Result<()> {
        self.request = self.request.wrapping_add(1);
        p.0[12..16].copy_from_slice(&self.request.to_be_bytes());
        p.send(&mut self.s)
    }
    fn receive(&mut self) -> Result<Packet> {
        let r = Packet::receive(&mut self.s)?;
        if r.u32(12)? == self.request { Ok(r) } else { Err(Error::Protocol("a reply to a different request; try again".into())) }
    }

    /// Fetch the raw printer data stream, up to `limit` bytes.
    pub fn data(&mut self, f: &Spooled, limit: usize) -> Result<Vec<u8>> {
        let r = self.call(request(2).section(1, &f.id))?;
        let rc = r.u16(26)?;
        if rc != 0 { return Err(failure(&r, rc)); }
        let handle = r.sections().iter().find(|s| s.0 == 0x0C).map(|s| s.1.to_vec()).ok_or_else(|| Error::Protocol("no SPOOL file handle".into()))?;
        let mut data = vec![];
        let result = loop {
            let want = attributes(&[(0x7D, 3, 32_000u32.to_be_bytes().to_vec())]);
            let r = self.call(request(3).section(0x0C, &handle).section(8, &want))?;
            let rc = r.u16(26)?;
            if !matches!(rc, 0 | 0x12 | 0x13) { break Err(failure(&r, rc)); }
            let before = data.len();
            for (_, d) in r.sections().iter().filter(|s| s.0 == 9) { data.extend_from_slice(d); }
            if rc == 0x13 || data.len() == before || data.len() >= limit { break Ok(()); }
        };
        self.call(request(5).section(0x0C, &handle))?;
        result.map(|_| data)
    }

    /// The file as text pages, and whether it was too big to fetch whole.
    pub fn pages(&mut self, f: &Spooled) -> Result<(Vec<String>, bool)> {
        if !f.readable() { return Err(Error::Host(format!("Preview supports *SCS SPOOL files; this one is {}", f.kind))); }
        const LIMIT: usize = 32 << 20;
        let d = self.data(f, LIMIT)?;
        let (p, cut) = scs::lay_out(&d, 256 << 20);
        Ok((p, cut || d.len() >= LIMIT))
    }

    pub fn act(&mut self, f: &Spooled, a: Action) -> Result<()> {
        let r = self.call(request(a as u16).section(1, &f.id))?;
        match r.u16(26)? { 0 => Ok(()), rc => Err(failure(&r, rc)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn attribute_lists_round_trip() {
        let v = attributes(&[text_attr(0x68, "QSYSPRT"), (0x6F, 3, 12u32.to_be_bytes().to_vec())]);
        let a = Attributes(&v);
        assert_eq!((a.text(0x68).as_str(), a.number(0x6F), a.number(0x99)), ("QSYSPRT", 12, 0));
        assert_eq!((date("1261228"), time("093005")), ("2026-12-28".into(), "09:30:05".into()));
    }
}
