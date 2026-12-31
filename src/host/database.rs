//! Database server client: run SQL, read typed rows, explain errors, cancel.
use super::{auth, packet::*, Login};
use crate::ebcdic;
use crate::net::{Error, Result, Stream};
use std::time::{Duration, Instant};

const RETURN: u32 = 0x8000_0000;
const MESSAGE_ID: u32 = 0x4000_0000;
const MESSAGE: u32 = 0x2000_0000;
const MESSAGE_HELP: u32 = 0x1000_0000;
const FORMAT: u32 = 0x0800_0000;
const RESULT: u32 = 0x0400_0000;
const SQLCA: u32 = 0x0200_0000;
const ATTRIBUTES: u32 = 0x0100_0000;

/// UTF-16, as this server names it.
const UCS2: u16 = 13488;
/// Large objects up to this size arrive in the row; bigger ones are fetched.
const LOB_INLINE: u32 = 32 * 1024;
/// The most read from one large object, and from all of them in one result.
const LOB_LIMIT: u32 = 1 << 20;
const LOB_BUDGET: usize = 64 << 20;
/// The most memory one statement's rows may take, large objects aside.
const ROW_BUDGET: usize = 1 << 30;
/// Db2 allows 8,000 columns. Blocks are asked for at about 256 KB, so even
/// empty values stay far below this many.
const MOST_COLUMNS: usize = 8000;
const MOST_VALUES: usize = 1 << 20;
/// Db2's largest decimal scale.
const MOST_SCALE: usize = 63;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Text(String),
    /// Exact decimal digits, so nothing is lost to floating point.
    Number(String),
    Bytes(Vec<u8>),
    /// The server couldn't produce this value, such as bad packed decimal data.
    Bad,
}
impl Value {
    pub fn show(&self) -> std::borrow::Cow<'_, str> {
        match self {
            Value::Null => "".into(),
            Value::Text(s) | Value::Number(s) => s.as_str().into(),
            Value::Bytes(b) => b.iter().map(|b| format!("{b:02X}")).collect::<String>().into(),
            Value::Bad => "++++".into(),
        }
    }
    /// Roughly the memory this takes.
    fn weight(&self) -> usize { size_of::<Value>() + match self { Value::Text(s) | Value::Number(s) => s.len(), Value::Bytes(b) => b.len(), _ => 0 } }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Column { pub name: String, sql_type: u16, length: usize, pub scale: u16, pub precision: u16, pub ccsid: u16 }
impl Column {
    fn base(&self) -> u16 { self.sql_type & !1 }
    pub fn nullable(&self) -> bool { self.sql_type & 1 == 1 }
    pub fn numeric(&self) -> bool { matches!(self.base(), 480 | 484 | 488 | 492 | 496 | 500 | 996) }
    pub fn type_name(&self) -> &'static str {
        let bits = self.ccsid == 65535;
        match self.base() {
            384 => "DATE", 388 => "TIME", 392 => "TIMESTAMP", 396 => "DATALINK", 404 | 960 => "BLOB", 408 | 964 => "CLOB", 412 | 968 => "DBCLOB",
            448 | 456 if bits => "VARCHAR FOR BIT DATA", 448 | 456 => "VARCHAR", 452 if bits => "CHAR FOR BIT DATA", 452 => "CHAR",
            464 | 472 => "VARGRAPHIC", 468 => "GRAPHIC", 480 if self.length == 4 => "REAL", 480 => "DOUBLE", 484 => "DECIMAL", 488 => "NUMERIC",
            492 => "BIGINT", 496 => "INTEGER", 500 => "SMALLINT", 904 => "ROWID", 908 => "VARBINARY", 912 => "BINARY", 988 | 2452 => "XML", 996 => "DECFLOAT", 2436 => "BOOLEAN",
            _ => "OTHER",
        }
    }
    /// Characters needed to show a value: the declared length for text.
    pub fn display_size(&self) -> usize {
        let p = self.precision as usize;
        match self.base() {
            384 => 10, 388 => 8, 392 => self.length, 448 | 456 | 908 | 396 | 904 => self.length.saturating_sub(2), 464 | 472 => self.length.saturating_sub(2) / 2, 468 => self.length / 2,
            480 => if self.length == 4 { 13 } else { 22 }, 484 | 488 => p + 2, 492 => 20, 496 => 11, 500 => 6, 996 => if self.length == 8 { 23 } else { 42 }, 2436 => 5,
            404 | 408 | 412 => self.length.saturating_sub(4),
            _ => self.length,
        }
    }
    /// Declared precision for numbers, length for text.
    pub fn declared_precision(&self) -> usize {
        match self.base() { 484 | 488 => self.precision as usize, 492 => 19, 496 => 10, 500 => 5, 480 => if self.length == 4 { 24 } else { 53 }, 996 => if self.length == 8 { 16 } else { 34 }, _ => self.display_size() }
    }
    #[cfg(test)]
    pub fn test(name: &str, sql_type: u16) -> Column { Column { name: name.into(), sql_type, length: 4, ..Default::default() } }
}

/// What the server said about a statement.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SqlError { pub code: i32, pub state: String, pub id: String, pub text: String, pub help: String }
impl std::fmt::Display for SqlError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        if self.text.is_empty() { write!(f, "The system refused this statement")?; } else { write!(f, "{}", self.text)?; }
        write!(f, " (SQL{:04}", self.code)?;
        if !self.state.is_empty() { write!(f, ", state {}", self.state)?; }
        write!(f, ")")
    }
}
/// A refused statement leaves the connection usable; a broken connection doesn't.
#[derive(Debug)]
pub enum Failure { Sql(SqlError), Link(Error) }
impl From<Error> for Failure { fn from(e: Error) -> Self { Failure::Link(e) } }
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { match self { Failure::Sql(e) => e.fmt(f), Failure::Link(e) => e.fmt(f) } }
}
type Sql<T> = std::result::Result<T, Failure>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rows { pub columns: Vec<Column>, pub rows: Vec<Vec<Value>>, /// Nothing follows these rows.
    pub complete: bool }

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome { Rows(Rows), Changed(u64), Done }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind { Query, Call, Other }

/// Enough to interrupt a statement from another connection.
#[derive(Clone)]
pub struct Canceller { login: Login, level: u8, job: Vec<u8> }
impl Canceller {
    pub fn cancel(&self) -> Result<()> {
        let mut d = Database::connect(&self.login, self.level)?;
        let mut job = 37u16.to_be_bytes().to_vec();
        job.extend((self.job.len() as u16).to_be_bytes());
        job.extend(&self.job);
        let r = d.call(request(0x1818, RETURN).section(0x3826, &job))?;
        match status(&r)? { (0, _) => Ok(()), (_, rc) => Err(Error::Host(format!("The system couldn't cancel the statement (code {rc})"))) }
    }
}

pub struct Database { s: Stream, request: u32, login: Login, level: u8, job: Vec<u8>, /// Memory taken by the last statement's rows.
    held: usize,
    /// How long the last statement took to run, and to deliver its rows.
    pub took: (Duration, Duration) }

fn request(id: u16, bitmap: u32) -> Packet {
    const HANDLE: [u8; 2] = [0, 1];
    let mut t = [0u8; 20];
    t[..4].copy_from_slice(&bitmap.to_be_bytes());
    // Where results go, and the request block: this connection uses one of each.
    for at in [8, 10, 14] { t[at..at + 2].copy_from_slice(&HANDLE); }
    if id == 0x1F80 { for at in [8, 10, 14] { t[at..at + 2].copy_from_slice(&[0, 0]); } }
    Packet::new(DATABASE, id, &t)
}
/// EBCDIC text preceded by its code page and length.
fn name(s: &str) -> Vec<u8> {
    let b = ebcdic::encode(s);
    [&37u16.to_be_bytes()[..], &(b.len() as u16).to_be_bytes(), &b].concat()
}
fn status(r: &Packet) -> Result<(u16, i32)> { Ok((r.u16(34)?, r.u32(36)? as i32)) }
fn find(r: &Packet, cp: u16) -> Option<&[u8]> { r.sections().into_iter().find(|s| s.0 == cp && !s.1.is_empty()).map(|s| s.1) }
fn be16(b: &[u8], at: usize) -> Option<u16> { Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?)) }
fn be32(b: &[u8], at: usize) -> Option<u32> { Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?)) }
fn short() -> Error { Error::Protocol("the database reply is too short".into()) }

/// SQLCA fields used here: rows changed, result sets left by a call, SQLSTATE.
fn ca(r: &Packet) -> (u32, u32, String) {
    let Some(b) = find(r, 0x3807) else { return Default::default() };
    (be32(b, 104).unwrap_or(0), be32(b, 100).unwrap_or(0), b.get(131..136).map(ebcdic::decode).unwrap_or_default().trim().to_string())
}

impl Database {
    pub fn connect(l: &Login, password_level: u8) -> Result<Database> {
        let s = auth::start(l, DATABASE, l.ports.database, password_level)?;
        let mut d = Database { s, request: 0, login: l.clone(), level: password_level, job: vec![], held: 0, took: Default::default() };
        let text = |s: &str| [&37u16.to_be_bytes()[..], &ebcdic::encode(s)].concat();
        let set = request(0x1F80, RETURN | ATTRIBUTES)
            .section(0x3801, &UCS2.to_be_bytes()).section(0x3802, &text("2924")).section(0x3803, &text("V7R2M01   "))
            .section(0x3805, &[0xF0]) // leave data in its own code page
            .section(0x3824, &[0xE8]).section(0x380E, &[0, 0]) // each statement stands alone
            .section(0x3807, &5u16.to_be_bytes()).section(0x3809, &2u16.to_be_bytes()) // ISO dates and times
            .section(0x380B, &[0, 0]).section(0x380C, &[0, 0]) // decimal point, SQL naming
            .section(0x3823, &[0, 0]).section(0x3821, &[0xF2]).section(0x3822, &LOB_INLINE.to_be_bytes())
            .section(0x3811, &1u16.to_be_bytes()).section(0x3825, &0xF200_0000u32.to_be_bytes())
            .section(0x3827, &[0, 31, 0, 31, 0, 0]);
        let r = d.call(set)?;
        match status(&r)? {
            // Class 7 with a positive code is a warning about one attribute.
            (0, _) | (7, 0..) => {}
            (c, rc) => return Err(Error::Host(format!("The database server refused the connection settings (class {c}, code {rc})"))),
        }
        d.job = find(&r, 0x3804).and_then(|a| a.get(90..116)).map(<[u8]>::to_vec).unwrap_or_default();
        // Names for the one statement and cursor this connection uses. No reply is sent.
        d.send(request(0x1D00, 0).section(0x3806, &name("STMT0001")).section(0x380B, &name("CRSR0001")))?;
        Ok(d)
    }
    pub fn socket(&self) -> std::io::Result<std::net::TcpStream> { self.s.socket() }
    /// See `Stream::ended`.
    pub fn ended(&mut self) -> bool { self.s.ended() }
    /// `None` when the server didn't name its job.
    pub fn canceller(&self) -> Option<Canceller> { (!self.job.is_empty()).then(|| Canceller { login: self.login.clone(), level: self.level, job: self.job.clone() }) }

    fn send(&mut self, mut p: Packet) -> Result<()> {
        self.request = self.request.wrapping_add(1);
        p.0[12..16].copy_from_slice(&self.request.to_be_bytes());
        let n = p.sections().len() as u16;
        p.0[38..40].copy_from_slice(&n.to_be_bytes());
        p.send(&mut self.s)
    }
    fn call(&mut self, p: Packet) -> Result<Packet> {
        self.send(p)?;
        let r = Packet::receive(&mut self.s)?;
        if r.u32(12)? != self.request { return Err(Error::Protocol("a reply to a different request; try again".into())); }
        if r.u32(24)? & 0x8000_0000 != 0 { return Err(Error::Protocol("the database server compressed a reply that wasn't meant to be".into())); }
        Ok(r)
    }
    /// Ask for the message behind a failure.
    fn explain(&mut self, code: i32) -> Failure {
        let r = match self.call(request(0x1F00, RETURN | SQLCA | MESSAGE_ID | MESSAGE | MESSAGE_HELP)) { Ok(r) => r, Err(e) => return e.into() };
        let text = |cp, at: usize| find(&r, cp).and_then(|b| Some(decode(b.get(at..)?, be16(b, 0)?))).unwrap_or_default().trim().to_string();
        Failure::Sql(SqlError { code, state: ca(&r).2, id: text(0x3801, 2), text: text(0x3802, 4), help: tidy(&text(0x3803, 4)) })
    }
    fn check(&mut self, r: &Packet) -> Sql<()> {
        match status(r)? { (0, _) | (_, 0..) => Ok(()), (_, rc) => Err(self.explain(rc)) }
    }

    /// Whether each statement takes effect at once, or waits for `end`. Waiting
    /// changes keep their rows locked; reading locks nothing either way.
    pub fn auto_commit(&mut self, on: bool) -> Sql<()> {
        // Isolation level *NONE, or *CHG, which this server numbers 2.
        let (level, auto) = if on { (0u16, 0xE8) } else { (2, 0xD5) };
        let r = self.call(request(0x1F80, RETURN | ATTRIBUTES).section(0x3824, &[auto]).section(0x380E, &level.to_be_bytes()))?;
        match status(&r)? {
            (0, _) | (7, 0..) => Ok(()),
            (c, rc) => Err(Error::Host(format!("The system couldn't turn Auto-commit {} (class {c}, code {rc})", if on { "on" } else { "off" })).into()),
        }
    }
    /// Keep or undo everything since the last time.
    pub fn end(&mut self, commit: bool) -> Sql<()> {
        // Giving up early would leave it unknown whether the changes were kept.
        self.s.set_read_timeout(None).map_err(Error::from)?;
        let start = Instant::now();
        let r = self.call(request(if commit { 0x1807 } else { 0x1808 }, RETURN | SQLCA).section(0x380F, &[1]))?;
        self.took = (start.elapsed(), Duration::ZERO);
        self.s.set_read_timeout(Some(Duration::from_secs(60))).map_err(Error::from)?;
        match status(&r)? { (0, _) => Ok(()), (_, rc) => Err(self.explain(rc)) }
    }

    /// Run one statement. Queries skip `skip` rows, then return at most `limit`.
    pub fn run(&mut self, sql: &str, kind: Kind, skip: usize, limit: usize) -> Sql<Vec<Outcome>> {
        // Large queries can take a long time to produce their first row.
        self.s.set_read_timeout(None).map_err(Error::from)?;
        let start = Instant::now();
        self.took = Default::default();
        self.held = 0;
        let r = self.statement(sql, kind, skip, limit);
        self.took.0 = start.elapsed().saturating_sub(self.took.1);
        self.s.set_read_timeout(Some(Duration::from_secs(60))).map_err(Error::from)?;
        r
    }
    fn statement(&mut self, sql: &str, kind: Kind, skip: usize, limit: usize) -> Sql<Vec<Outcome>> {
        let text = utf16(sql);
        if text.len() > 2 << 20 { return Err(Failure::Sql(SqlError { text: "This statement is longer than the 2 MB the system accepts".into(), code: -101, ..Default::default() })); }
        let body = [&UCS2.to_be_bytes()[..], &(text.len() as u32).to_be_bytes(), &text].concat();
        let native: u16 = match kind { Kind::Query => 2, Kind::Call => 3, Kind::Other => 1 };
        let r = self.call(request(0x1803, RETURN | FORMAT | SQLCA).section(0x3831, &body).section(0x3812, &native.to_be_bytes()).section(0x3808, &[0]))?;
        self.check(&r)?;
        if kind == Kind::Query {
            let columns = columns(find(&r, 0x3812).ok_or_else(|| Error::Protocol("the database server didn't describe the columns".into()))?)?;
            let open = request(0x1804, RETURN | SQLCA).section(0x3809, &[0x80]).section(0x380D, &[0, 0]).section(0x3830, &[0xE8]);
            let r = self.call(open)?;
            self.check(&r)?;
            return Ok(vec![Outcome::Rows(self.fetch(columns, skip, limit)?)]);
        }
        let r = self.call(request(0x1805, RETURN | SQLCA))?;
        self.check(&r)?;
        let (changed, sets, _) = ca(&r);
        if kind == Kind::Call {
            let mut out = vec![];
            for _ in 0..sets.min(50) {
                let r = self.call(request(0x1804, RETURN | SQLCA | FORMAT).section(0x3809, &[0x80]).section(0x380D, &[0, 0]))?;
                self.check(&r)?;
                let columns = columns(find(&r, 0x3812).ok_or_else(|| Error::Protocol("the database server didn't describe a result set".into()))?)?;
                out.push(Outcome::Rows(self.fetch(columns, 0, limit)?));
            }
            if out.is_empty() { out.push(Outcome::Done); }
            return Ok(out);
        }
        Ok(vec![if counts_rows(sql) { Outcome::Changed(changed as u64) } else { Outcome::Done }])
    }

    /// Read from the open cursor, then close it.
    fn fetch(&mut self, columns: Vec<Column>, skip: usize, limit: usize) -> Sql<Rows> {
        let start = Instant::now();
        let r = self.fetch_all(columns, skip, limit);
        self.took.1 += start.elapsed();
        r
    }
    fn fetch_all(&mut self, columns: Vec<Column>, mut skip: usize, limit: usize) -> Sql<Rows> {
        let width: usize = columns.iter().map(|c| c.length).sum();
        // Blocks of about 256 KB.
        let block = ((256 << 10) / (width + 2 * columns.len()).max(1)).clamp(1, 2000);
        let mut out = Rows { columns, ..Default::default() };
        let (mut closed, mut budget) = (false, LOB_BUDGET);
        let result = loop {
            // One extra row tells whether anything follows.
            let want = (skip + limit + 1 - out.rows.len()).min(block);
            let r = match self.call(request(0x180B, RETURN | RESULT).section(0x380E, &[0, 0]).section(0x380C, &(want as u32).to_be_bytes())) { Ok(r) => r, Err(e) => return Err(e.into()) };
            let end = match status(&r)? { (1, 100) | (2, 701) => true, (2, 700) => { closed = true; true } (0, _) | (_, 0..) => false, (_, rc) => break Err(self.explain(rc)) };
            let before = out.rows.len();
            let mut got = 0;
            if let Some(b) = find(&r, 0x380E) {
                match rows(b, &out.columns, &mut skip) { Ok((v, n)) => { got = n; out.rows.extend(v) } Err(e) => break Err(e.into()) }
            }
            self.held += out.rows[before..].iter().map(|r| size_of::<Vec<Value>>() + r.iter().map(Value::weight).sum::<usize>()).sum::<usize>();
            if self.held > ROW_BUDGET { break Err(Failure::Sql(SqlError { text: "This result is too large to hold in memory (over 1 GB). Load fewer rows, or select fewer columns".into(), code: -904, ..Default::default() })); }
            if let Err(e) = self.large_objects(&out.columns, &mut out.rows[before..], &mut budget) { break Err(e); }
            if end || got == 0 { out.complete = true; }
            if out.rows.len() > limit { out.rows.truncate(limit); out.complete = false; break Ok(()); }
            if out.complete { break Ok(()); }
        };
        // Closing sends no reply.
        if !closed { self.send(request(0x180A, 0).section(0x3810, &[0xF0]))?; }
        result.map(|_| out)
    }

    /// Replace locators with the data they stand for.
    fn large_objects(&mut self, columns: &[Column], rows: &mut [Vec<Value>], budget: &mut usize) -> Sql<()> {
        for (i, c) in columns.iter().enumerate().filter(|(_, c)| c.locator()) {
            for row in rows.iter_mut() {
                let Value::Bytes(h) = &row[i] else { continue };
                if *budget == 0 { row[i] = Value::Text("(not loaded: this result already holds 64 MB of large objects)".into()); continue; }
                let graphic = c.base() == 968;
                let ask = if graphic { LOB_LIMIT / 2 } else { LOB_LIMIT };
                let r = self.call(request(0x1816, RETURN | RESULT).section(0x3818, h).section(0x3819, &ask.to_be_bytes()).section(0x381A, &[0; 4])
                    .section(0x381B, &[0xF0]).section(0x3821, &[0xF1]).section(0x3828, &(i as u32 + 1).to_be_bytes()))?;
                self.check(&r)?;
                let b = find(&r, 0x380F).unwrap_or_default();
                let ccsid = be16(b, 0).filter(|c| *c != 0).unwrap_or(c.ccsid);
                let data = b.get(6..).unwrap_or_default();
                let n = (be32(b, 2).unwrap_or(0) as usize * if graphic { 2 } else { 1 }).min(data.len());
                let total = find(&r, 0x3810).and_then(|b| match be16(b, 0)? { 4 => be32(b, 2).map(u64::from), 8 => Some(u64::from_be_bytes(b.get(2..10)?.try_into().ok()?)), _ => None });
                *budget = budget.saturating_sub(n);
                row[i] = if c.base() == 960 { Value::Bytes(data[..n].to_vec()) } else { Value::Text(decode(&data[..n], ccsid)) };
                let read = if graphic { n / 2 } else { n } as u64;
                if let Some(t) = total.filter(|t| *t > read) { row[i] = Value::Text(format!("{}\n… (cut: {read} of {t} loaded)", row[i].show().trim_end_matches('\u{FFFD}'))); }
            }
        }
        Ok(())
    }
}
impl Column { fn locator(&self) -> bool { matches!(self.base(), 960 | 964 | 968 | 988 | 2452) } }

fn counts_rows(sql: &str) -> bool {
    matches!(crate::sql::verb(sql).as_str(), "INSERT" | "UPDATE" | "DELETE" | "MERGE")
}
/// Message help carries formatting codes such as `&N` and `&P`.
pub(crate) fn tidy(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '&' && matches!(it.peek(), Some('N' | 'P' | 'B')) { it.next(); if !out.is_empty() { out = out.trim_end().into(); out.push('\n'); } while it.peek() == Some(&' ') { it.next(); } }
        else { out.push(c); }
    }
    out
}

fn columns(b: &[u8]) -> Result<Vec<Column>> {
    let n = be32(b, 4).ok_or_else(short)? as usize;
    if n > MOST_COLUMNS { return Err(Error::Protocol(format!("a result with {n} columns"))); }
    let mut out = vec![];
    for i in 0..n {
        let f = b.get(16 + i * 48..).filter(|f| f.len() >= 48).ok_or_else(short)?;
        let (g16, g32) = (|at| be16(f, at).unwrap_or(0), |at| be32(f, at).unwrap_or(0) as usize);
        if g32(21) >> 30 & 1 == 1 { return Err(Error::Host("Array columns aren't supported".into())); }
        let variable = f.get(g32(32)..g32(32).saturating_add(g32(36))).unwrap_or_default();
        let mut at = 0;
        let mut name = String::new();
        while let (Some(len), Some(cp)) = (be32(variable, at), be16(variable, at + 4)) {
            let Some(d) = variable.get(at + 6..at.saturating_add(len as usize)) else { break };
            if cp == 0x3840 && d.len() >= 2 { name = decode(&d[2..], be16(d, 0).unwrap_or(37)).trim().to_string(); }
            at += len as usize;
        }
        if name.is_empty() { name = format!("{:05}", i + 1); }
        out.push(Column { name, sql_type: g16(2), length: g32(4), scale: g16(8), precision: g16(10), ccsid: g16(12) });
    }
    Ok(out)
}

/// Decode a block, dropping the first `skip` rows. Also returns the row count.
fn rows(b: &[u8], columns: &[Column], skip: &mut usize) -> Result<(Vec<Vec<Value>>, usize)> {
    let (n, cols, flag, size) = (be32(b, 4).ok_or_else(short)? as usize, be16(b, 8).ok_or_else(short)? as usize, be16(b, 10).ok_or_else(short)? as usize, be32(b, 16).ok_or_else(short)? as usize);
    if n == 0 { return Ok((vec![], 0)); }
    if cols != columns.len() { return Err(Error::Protocol(format!("expected {} columns, got {cols}", columns.len()))); }
    if n.checked_mul(cols).is_none_or(|v| v > MOST_VALUES) { return Err(Error::Protocol(format!("a block of {n} rows, more than was asked for"))); }
    let data = 20 + n * cols * flag;
    if n.checked_mul(size).and_then(|x| x.checked_add(data)).is_none_or(|end| end > b.len()) { return Err(short()); }
    let mut out = vec![];
    for r in 0..n {
        if *skip > 0 { *skip -= 1; continue; }
        let mut at = data + r * size;
        let mut row = Vec::with_capacity(cols);
        for (i, c) in columns.iter().enumerate() {
            let d = b.get(at..at + c.length).ok_or_else(short)?;
            at += c.length;
            row.push(match if flag >= 2 { be16(b, 20 + (r * cols + i) * flag).unwrap_or(0) as i16 } else { 0 } { 0.. => value(c, d).ok_or_else(short)?, -2 => Value::Bad, _ => Value::Null });
        }
        out.push(row);
    }
    Ok((out, n))
}

fn counted(d: &[u8], head: usize, unit: usize) -> Option<&[u8]> {
    let n = if head == 2 { be16(d, 0)? as usize } else { be32(d, 0)? as usize };
    d.get(head..head + n * unit)
}
fn text(b: &[u8], ccsid: u16) -> Value {
    if ccsid != 65535 { return Value::Text(decode(b, ccsid)); }
    // Untagged data is usually EBCDIC text on older files; show it as text when it reads as text.
    if b.iter().all(|&x| x >= 0x40 && x != 0xFF && !ebcdic::to_char(x).is_control()) { Value::Text(ebcdic::decode(b)) } else { Value::Bytes(b.to_vec()) }
}
fn trimmed(v: Value) -> Value { match v { Value::Text(mut s) => { s.truncate(s.trim_end_matches([' ', '\u{3000}']).len()); Value::Text(s) } v => v } }

fn value(c: &Column, d: &[u8]) -> Option<Value> {
    Some(match c.base() {
        384 => Value::Text(digits(d)),
        388 => Value::Text(digits(d).replace('.', ":")),
        392 => {
            let mut s: Vec<char> = digits(d).chars().collect();
            for (at, ch) in [(10, ' '), (13, ':'), (16, ':')] { if let Some(x) = s.get_mut(at) { *x = ch; } }
            Value::Text(s.into_iter().collect())
        }
        448 | 456 | 396 => text(counted(d, 2, 1)?, c.ccsid),
        452 => trimmed(text(d, c.ccsid)),
        464 | 472 => Value::Text(decode(counted(d, 2, 2)?, wide(c.ccsid))),
        468 => trimmed(Value::Text(decode(d, wide(c.ccsid)))),
        404 => Value::Bytes(counted(d, 4, 1)?.to_vec()),
        408 => text(counted(d, 4, 1)?, c.ccsid),
        412 => Value::Text(decode(counted(d, 4, 2)?, wide(c.ccsid))),
        480 if d.len() == 4 => float(f32::from_be_bytes(d.try_into().ok()?).to_string()),
        480 => float(f64::from_be_bytes(d.try_into().ok()?).to_string()),
        484 => packed(d, c.scale as usize),
        488 => zoned(d, c.scale as usize),
        492 => scaled(i64::from_be_bytes(d.try_into().ok()?) as i128, c.scale as usize),
        496 => scaled(i32::from_be_bytes(d.try_into().ok()?) as i128, c.scale as usize),
        500 => scaled(i16::from_be_bytes(d.try_into().ok()?) as i128, c.scale as usize),
        904 | 908 => Value::Bytes(counted(d, 2, 1)?.to_vec()),
        996 => decfloat(d)?,
        2436 => Value::Text(if d.first() == Some(&0xF0) { "false" } else { "true" }.into()),
        // Binary, and locators, which are read afterwards.
        _ => Value::Bytes(d.to_vec()),
    })
}
fn wide(ccsid: u16) -> u16 { if ccsid == 65535 { UCS2 } else { ccsid } }
/// Dates and times: digits and separators in either EBCDIC or ASCII.
fn digits(d: &[u8]) -> String {
    if d.iter().any(|b| *b >= 0xF0) { ebcdic::decode(d) } else { d.iter().map(|&b| b as char).collect() }
}
/// Rust prints whole floats without an exponent and names the special values.
fn float(s: String) -> Value { match s.as_str() { "NaN" => Value::Text(s), "inf" => Value::Text("Infinity".into()), "-inf" => Value::Text("-Infinity".into()), _ => Value::Number(s) } }

/// Place a decimal point in a run of digits.
fn point(neg: bool, digits: &str, scale: usize) -> Value {
    if scale > MOST_SCALE { return Value::Bad; }
    let d = digits.trim_start_matches('0');
    let d = format!("{d:0>w$}", w = scale + 1);
    let (whole, part) = d.split_at(d.len() - scale);
    let zero = d.bytes().all(|b| b == b'0');
    Value::Number(format!("{}{whole}{}{part}", if neg && !zero { "-" } else { "" }, if scale > 0 { "." } else { "" }))
}
fn scaled(n: i128, scale: usize) -> Value { point(n < 0, &n.unsigned_abs().to_string(), scale) }
fn packed(d: &[u8], scale: usize) -> Value {
    let mut s = String::new();
    for (i, b) in d.iter().enumerate() {
        let (hi, lo) = (b >> 4, b & 15);
        if hi > 9 { return Value::Bad; }
        s.push((b'0' + hi) as char);
        if i + 1 < d.len() { if lo > 9 { return Value::Bad; } s.push((b'0' + lo) as char); }
    }
    match d.last().map(|b| b & 15) { Some(0xB | 0xD) => point(true, &s, scale), Some(0xA..) => point(false, &s, scale), _ => Value::Bad }
}
fn zoned(d: &[u8], scale: usize) -> Value {
    if d.is_empty() || d.iter().any(|b| b & 15 > 9) { return Value::Bad; }
    let s: String = d.iter().map(|b| (b'0' + (b & 15)) as char).collect();
    point(matches!(d[d.len() - 1] >> 4, 0xB | 0xD), &s, scale)
}

/// Ten bits hold three decimal digits (IEEE 754 densely packed decimal).
fn declet(v: u32) -> u32 {
    let b = |i: u32| v >> i & 1;
    let (hi, mid, lo) = (v >> 7 & 7, v >> 4 & 7, v & 7);
    let small = |a: u32, x: u32, y: u32| a << 2 | x << 1 | y;
    if b(3) == 0 { return hi * 100 + mid * 10 + lo; }
    let (h0, m0, l0) = (b(7), b(4), b(0));
    let (x, y, z) = match (b(2), b(1)) {
        (0, 0) => (hi, mid, 8 + l0),
        (0, 1) => (hi, 8 + m0, small(b(6), b(5), l0)),
        (1, 0) => (8 + h0, mid, small(b(9), b(8), l0)),
        _ => match (b(6), b(5)) {
            (0, 0) => (8 + h0, 8 + m0, small(b(9), b(8), l0)),
            (0, 1) => (8 + h0, small(b(9), b(8), m0), 8 + l0),
            (1, 0) => (hi, 8 + m0, 8 + l0),
            _ => (8 + h0, 8 + m0, 8 + l0),
        },
    };
    x * 100 + y * 10 + z
}
fn decfloat(d: &[u8]) -> Option<Value> {
    // Bits after the sign: 5 combined, then the rest of the exponent, then declets.
    let (v, bits, more, bias) = match d.len() { 8 => (u64::from_be_bytes(d.try_into().ok()?) as u128, 64, 8, 398), 16 => (u128::from_be_bytes(d.try_into().ok()?), 128, 12, 6176), _ => return None };
    let neg = v >> (bits - 1) & 1 == 1;
    let g = (v >> (bits - 6) & 31) as u32;
    if g >= 30 { return Some(Value::Text(match (g, neg) { (31, _) => "NaN", (_, true) => "-Infinity", _ => "Infinity" }.into())); }
    let (top, first) = if g >= 24 { (g >> 1 & 3, 8 + (g & 1)) } else { (g >> 3, g & 7) };
    let low = (v >> (bits - 6 - more) & ((1 << more) - 1)) as u32;
    let exp = ((top << more | low) as i32) - bias;
    let mut s = first.to_string();
    let count = (bits - 6 - more) / 10;
    for i in (0..count).rev() { s.push_str(&format!("{:03}", declet((v >> (i * 10) & 1023) as u32))); }
    let s = s.trim_start_matches('0');
    let s = if s.is_empty() { "0" } else { s };
    let sign = if neg { "-" } else { "" };
    Some(Value::Number(match exp {
        0 => format!("{sign}{s}"),
        // Plain notation while it stays short.
        -40..0 => match point(neg, s, -exp as usize) { Value::Number(n) => n, _ => return None },
        _ => { let e = exp + s.len() as i32 - 1; format!("{sign}{}{}{}E{e:+}", &s[..1], if s.len() > 1 { "." } else { "" }, &s[1..]) }
    }))
}

/// Text in any code page this client knows; others are read as code page 37.
pub fn decode(b: &[u8], ccsid: u16) -> String {
    match ccsid {
        1200 | 13488 | 61952 => from_utf16(b),
        1208 => String::from_utf8_lossy(b).into_owned(),
        819 | 1252 | 367 => b.iter().map(|&c| c as char).collect(),
        c => ebcdic::decode_ccsid(b, c),
    }
}
pub fn known_ccsid(c: u16) -> bool { matches!(c, 0 | 1200 | 13488 | 61952 | 1208 | 819 | 1252 | 367 | 65535) || ebcdic::known(c) }

#[cfg(test)]
mod tests {
    use super::*;
    fn num(v: Value) -> String { match v { Value::Number(s) => s, v => format!("{v:?}") } }
    fn col(sql_type: u16, length: usize, scale: u16) -> Column { Column { sql_type, length, scale, ccsid: 37, ..Default::default() } }

    #[test]
    fn absurd_replies_are_refused() {
        assert_eq!((scaled(5, 63), scaled(5, 64), scaled(-5, 65535)), (Value::Number(format!("0.{}5", "0".repeat(62))), Value::Bad, Value::Bad));
        assert_eq!((packed(&[0x1C], 65535), zoned(&[0xF1], 65535)), (Value::Bad, Value::Bad));
        // Rows that take no space cost the sender nothing, however many are claimed.
        let block = |n: u32, cols: u16, flag: u16, size: u32, data: &[u8]| { let mut b = vec![0u8; 20]; b[4..8].copy_from_slice(&n.to_be_bytes()); b[8..10].copy_from_slice(&cols.to_be_bytes()); b[10..12].copy_from_slice(&flag.to_be_bytes()); b[16..20].copy_from_slice(&size.to_be_bytes()); b.extend(data); b };
        let empty = |n: usize| vec![Column { sql_type: 452, ..Default::default() }; n];
        assert!(rows(&block(u32::MAX, 1, 0, 0, &[]), &empty(1), &mut 0).is_err());
        assert!(rows(&block(2000, 8000, 0, 0, &[]), &empty(8000), &mut 0).is_err());
        assert!(rows(&block(u32::MAX, 8000, u16::MAX, u32::MAX, &[]), &empty(8000), &mut 0).is_err());
        // The most ever asked for is fine.
        assert_eq!(rows(&block(2000, 1, 0, 1, &[0x40; 2000]), &[Column { length: 1, ..empty(1).remove(0) }], &mut 0).unwrap().1, 2000);
        assert_eq!(rows(&block(1, 8000, 0, 0, &[]), &empty(8000), &mut 0).unwrap().1, 1);
        let mut many = vec![0u8; 16 + 48 * 8001];
        many[4..8].copy_from_slice(&8001u32.to_be_bytes());
        assert!(columns(&many).is_err());
    }
    #[test]
    fn decimals_keep_every_digit() {
        assert_eq!(num(packed(&[0x12, 0x34, 0x5F], 2)), "123.45");
        assert_eq!(num(packed(&[0x00, 0x00, 0x5D], 2)), "-0.05");
        assert_eq!(num(packed(&[0x00, 0x0D], 2)), "0.00");
        assert_eq!(num(packed(&[0x07, 0x5C], 0)), "75");
        assert_eq!(packed(&[0x40, 0x40], 0), Value::Bad);
        assert_eq!(num(zoned(&[0xF1, 0xF2, 0xD3], 1)), "-12.3");
        assert_eq!(num(scaled(i64::MIN as i128, 0)), "-9223372036854775808");
        assert_eq!(num(scaled(-5, 2)), "-0.05");
    }
    #[test]
    fn decimal_floats() {
        // Encodings from the General Decimal Arithmetic test suite (dqEncode, ddEncode).
        let hex = |s: &str| (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect::<Vec<_>>();
        for (h, want) in [("A2300000000003D0", "-7.50"), ("2238000000000000", "0"), ("7800000000000000", "Infinity"), ("7C00000000000000", "NaN"),
            ("A20780000000000000000000000003D0", "-7.50"), ("77FCFF3FCFF3FCFF", "9.999999999999999E+384")] {
            let got = decfloat(&hex(h)).unwrap();
            assert_eq!(got.show(), want, "{h}");
        }
        let all: std::collections::BTreeSet<u32> = (0..1024).map(declet).collect();
        assert_eq!((all.len(), all.first().copied(), all.last().copied()), (1000, Some(0), Some(999)));
    }
    #[test]
    fn text_dates_and_untagged_data() {
        let e = ebcdic::encode;
        assert_eq!(value(&col(452, 6, 0), &e("AB  \u{20} ")).unwrap(), Value::Text("AB".into()));
        let v = [&[0u8, 3][..], &e("abc"), &[0; 4]].concat();
        assert_eq!(value(&col(449, 9, 0), &v).unwrap(), Value::Text("abc".into()));
        assert_eq!(value(&col(392, 26, 0), &e("2026-12-28-09.30.05.123456")).unwrap().show(), "2026-12-28 09:30:05.123456");
        assert_eq!(value(&col(388, 8, 0), &e("09.30.05")).unwrap().show(), "09:30:05");
        assert_eq!(value(&Column { ccsid: 65535, ..col(452, 3, 0) }, &e("A1 ")).unwrap().show(), "A1");
        assert_eq!(value(&Column { ccsid: 65535, ..col(452, 2, 0) }, &[1, 0xFF]).unwrap(), Value::Bytes(vec![1, 0xFF]));
        // A length that runs past the field is refused, not read.
        assert!(value(&col(448, 4, 0), &[0, 9, 0, 0]).is_none());
        assert_eq!(tidy("Cause: x.&P A &Nnext &B two"), "Cause: x.\nA\nnext\ntwo");
    }
}
