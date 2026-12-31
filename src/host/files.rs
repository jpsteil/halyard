//! File server client: browse directories and read stream files.
use super::{auth, packet::*, Login};
use crate::net::{Error, Result, Stream};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry { pub name: String, pub directory: bool, pub link: bool, pub size: u64, /** Unix seconds. */ pub modified: i64 }

pub struct Files { s: Stream, level: u16, block: u32 }

/// The most memory one folder's listing may take: over a million files.
const MOST: usize = 256 << 20;
const UNICODE: u16 = 1200;
/// The protocol level to ask for, as IBM's own client does from V6R1 on.
const LEVEL: u16 = 16;

fn failure(rc: u16) -> Error {
    Error::Host(match rc {
        1 | 32 | 33 => "That file is in use".into(),
        2 | 3 => "File or folder not found".into(),
        4 => "Something with that name already exists".into(),
        5 | 13 => "You don't have authority to do that".into(),
        9 => "That folder isn't empty. Only empty folders can be deleted.".into(),
        11 | 12 => "The system is out of space or another resource".into(),
        7 => "That isn't a valid path".into(),
        n => format!("The file server returned code {n}"),
    })
}

/// The template of a request that only names something.
fn names(len: usize) -> Vec<u8> {
    let mut t = vec![0u8; len];
    t[2..4].copy_from_slice(&UNICODE.to_be_bytes());
    t[7] = 1; // working directory handle
    t
}

impl Files {
    /// See `Stream::ended`.
    pub fn ended(&mut self) -> bool { self.s.ended() }
    pub fn connect(l: &Login, password_level: u8) -> Result<Files> {
        let mut s = auth::start(l, FILE, l.ports.file, password_level)?;
        let mut t = vec![0, 0];
        t.extend(LEVEL.to_be_bytes());
        t.extend([0, 0]);
        t.extend(u32::MAX.to_be_bytes());
        Packet::new(FILE, 0x0016, &t).section(0x000A, &UNICODE.to_be_bytes()).send(&mut s)?;
        let r = Packet::receive(&mut s)?;
        if r.id() == 0x8001 { return Err(failure(r.u16(22)?)); }
        // The reply names the newest level the system knows, but the one in use is
        // never newer than what was asked for. 0xF4F4 marks a very old system.
        let level = match r.u16(22)? { 0xF4F4 => 0, n => n.min(LEVEL) };
        Ok(Files { level, block: r.u32(26)?.clamp(4096, 1 << 20), s })
    }

    pub fn list(&mut self, dir: &str) -> Result<Vec<Entry>> {
        let dir = dir.trim_end_matches('/');
        let (mut out, mut rc) = self.find(&format!("{dir}/*"))?;
        // Nothing matched: the folder is empty or isn't there, so look for the folder itself.
        if rc == 2 && (dir.is_empty() || matches!(self.find(dir)?, (v, 0) if v.iter().any(|e| e.directory || e.link))) { rc = 0; }
        if rc != 0 { return Err(failure(rc)); }
        out.sort_by_key(|e| (!e.directory, e.name.to_lowercase()));
        Ok(out)
    }
    /// What matches a path, whose last part may be `*`, and the code it ended with if that wasn't success.
    fn find(&mut self, pattern: &str) -> Result<(Vec<Entry>, u16)> {
        let mut t = vec![0u8; 20];
        t[6..8].copy_from_slice(&UNICODE.to_be_bytes());
        t[8..12].copy_from_slice(&1u32.to_be_bytes());
        t[14..16].copy_from_slice(&0xFFFFu16.to_be_bytes());
        t[16..18].copy_from_slice(&0x0101u16.to_be_bytes());
        Packet::new(FILE, 0x000A, &t).section(0x0002, &utf16(pattern)).send(&mut self.s)?;
        let (mut out, mut held) = (vec![], 0);
        let mut failed = 0;
        loop {
            let r = Packet::receive(&mut self.s)?;
            match r.id() {
                0x8005 => if let Some(e) = self.entry(&r)? {
                    held += size_of::<Entry>() + e.name.len();
                    if held > MOST { return Err(Error::Protocol("a folder listing too large to hold in memory".into())); }
                    out.push(e)
                },
                0x8001 => match r.u16(22)? { 0 | 18 => {} rc => failed = rc },
                id => return Err(Error::Protocol(format!("file reply {id:04X}"))),
            }
            if r.u16(20)? == 0 { break; }
        }
        Ok((out, failed))
    }
    fn entry(&self, r: &Packet) -> Result<Option<Entry>> {
        let sections = r.sections();
        let Some(name) = sections.first().map(|s| from_utf16(s.1)) else { return Ok(None) };
        if name == "." || name == ".." { return Ok(None); }
        let template = r.u16(16)? as usize;
        let long_size = self.level >= 8 && template >= 69;
        Ok(Some(Entry {
            directory: r.u32(50)? & 0x10 != 0 || r.u16(54)? == 2,
            size: if long_size { r.u64(81)? } else { r.u32(46)? as u64 },
            link: template >= 72 && r.0.get(91) == Some(&1),
            modified: r.u32(30)? as i64,
            name,
        }))
    }

    /// Open for reading (access 1) or writing (2). `option` says what to do
    /// about a file that is or isn't there; `ccsid` labels a new file's text.
    fn open(&mut self, path: &str, access: u16, option: u16, ccsid: u16) -> Result<u32> {
        let mut t = vec![0u8; if self.level < 16 { 36 } else { 44 }];
        let mut put = |at: usize, v: u16| t[at - 20..at - 18].copy_from_slice(&v.to_be_bytes());
        put(22, UNICODE);
        put(26, 1); // working directory handle, low half
        put(28, ccsid);
        put(30, access);
        put(36, option);
        put(46, 1);
        Packet::new(FILE, 0x0002, &t).section(0x0002, &utf16(path)).send(&mut self.s)?;
        let r = Packet::receive(&mut self.s)?;
        if r.id() != 0x8002 { return Err(failure(r.u16(22)?)); }
        r.u32(22)
    }
    fn close(&mut self, handle: u32) -> Result<()> {
        let mut c = vec![0u8; 21];
        c[2..6].copy_from_slice(&handle.to_be_bytes());
        c[6..8].copy_from_slice(&2u16.to_be_bytes());
        c[8..10].copy_from_slice(&0xFFFFu16.to_be_bytes());
        c[10..12].copy_from_slice(&100u16.to_be_bytes());
        Packet::new(FILE, 0x0009, &c).send(&mut self.s)?;
        let r = Packet::receive(&mut self.s)?;
        match (r.id(), r.u16(22)) { (0x8001, Ok(rc)) if rc != 0 => Err(failure(rc)), _ => Ok(()) }
    }
    /// Send a request that only succeeds or fails.
    fn order(&mut self, p: Packet) -> Result<()> {
        p.send(&mut self.s)?;
        let r = Packet::receive(&mut self.s)?;
        if r.id() != 0x8001 { return Err(Error::Protocol(format!("file reply {:04X}", r.id()))); }
        match r.u16(22)? { 0 => Ok(()), rc => Err(failure(rc)) }
    }
    pub fn make_folder(&mut self, path: &str) -> Result<()> { self.order(Packet::new(FILE, 0x000D, &names(8)).section(0x0001, &utf16(path))) }
    pub fn delete_file(&mut self, path: &str) -> Result<()> { self.order(Packet::new(FILE, 0x000C, &names(8)).section(0x0002, &utf16(path))) }
    /// The system refuses a folder that isn't empty.
    pub fn delete_folder(&mut self, path: &str) -> Result<()> { self.order(Packet::new(FILE, 0x000E, &names(10)).section(0x0001, &utf16(path))) }
    /// Never replaces something that already has the new name.
    pub fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        let mut t = [0u8; 16];
        for at in [2, 4] { t[at..at + 2].copy_from_slice(&UNICODE.to_be_bytes()); }
        (t[9], t[13]) = (1, 1);
        self.order(Packet::new(FILE, 0x000F, &t).section(0x0003, &utf16(from)).section(0x0004, &utf16(to)))
    }

    /// Write a file in binary. Without `replace`, an existing file is an error
    /// and stays as it was. A new file that fails part way is removed again.
    /// `ccsid` tells the system how the text is encoded.
    pub fn write(&mut self, path: &str, replace: bool, ccsid: u16, from: impl std::io::Read, progress: impl FnMut(u64)) -> Result<u64> {
        let handle = self.open(path, 2, if replace { 2 } else { 4 }, ccsid)?;
        self.fill(handle, path, replace, from, progress)
    }
    /// Replace the contents of a file that must already be there. It keeps
    /// its encoding label, owner and authorities.
    pub fn rewrite(&mut self, path: &str, from: impl std::io::Read) -> Result<u64> {
        let handle = self.open(path, 2, 16, 0)?;
        self.fill(handle, path, true, from, |_| {})
    }
    fn fill(&mut self, handle: u32, path: &str, replace: bool, mut from: impl std::io::Read, mut progress: impl FnMut(u64)) -> Result<u64> {
        let r = self.write_blocks(handle, &mut from, &mut progress);
        let r = match (r, self.close(handle)) { (Ok(n), c) => c.map(|_| n), (e, _) => e };
        match r {
            Err(e) if replace => Err(Error::Host(format!("{e}. The copy on the system may be incomplete."))),
            Err(e) => { let _ = self.delete_file(path); Err(e) }
            ok => ok,
        }
    }
    fn write_blocks(&mut self, handle: u32, from: &mut impl std::io::Read, progress: &mut impl FnMut(u64)) -> Result<u64> {
        let mut at = 0u64;
        // Leave room for the request around the data.
        let mut buf = vec![0u8; self.block as usize - 64];
        loop {
            let mut n = 0;
            while n < buf.len() { match from.read(&mut buf[n..]) { Ok(0) => break, Ok(k) => n += k, Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {} Err(e) => return Err(e.into()) } }
            if n == 0 { return Ok(at); }
            let mut t = vec![0u8; if self.level < 16 { 18 } else { 34 }];
            t[2..6].copy_from_slice(&handle.to_be_bytes());
            if self.level < 16 {
                // This field is signed.
                let low = i32::try_from(at + n as u64).map_err(|_| Error::Host("Files over 2 GB can't be sent to this system".into()))? as u32 - n as u32;
                t[10..14].copy_from_slice(&low.to_be_bytes());
            } else { t[26..34].copy_from_slice(&at.to_be_bytes()); }
            t[14..16].copy_from_slice(&2u16.to_be_bytes()); // reply to each block
            t[16..18].copy_from_slice(&0xFFFFu16.to_be_bytes());
            Packet::new(FILE, 0x0004, &t).section(0x0020, &buf[..n]).send(&mut self.s)?;
            let r = Packet::receive(&mut self.s)?;
            match (r.id(), r.u16(22)?) {
                (0x800B, 0) => if r.u32(28)? != 0 { return Err(Error::Host("The system stored only part of the file; it may be out of space".into())); },
                (0x800B | 0x8001, rc) if rc != 0 => return Err(failure(rc)),
                (id, _) => return Err(Error::Protocol(format!("file reply {id:04X}"))),
            }
            at += n as u64;
            progress(at);
        }
    }

    /// Read a file in binary, handing over blocks as they arrive. Return
    /// `false` from `sink` to stop early. `size` is the listed size, if known.
    pub fn read(&mut self, path: &str, size: Option<u64>, mut sink: impl FnMut(&[u8]) -> std::io::Result<bool>) -> Result<()> {
        let handle = self.open(path, 1, 8, 0)?; // must exist
        let result = self.read_blocks(handle, size, &mut sink);
        // Everything has been read by now, so only a lost connection matters.
        match self.close(handle) { Err(e) if !matches!(e, Error::Host(_)) => result.and(Err(e)), _ => result }
    }
    fn read_blocks(&mut self, handle: u32, size: Option<u64>, sink: &mut impl FnMut(&[u8]) -> std::io::Result<bool>) -> Result<()> {
        let (mut at, mut short) = (0u64, false);
        let mut start: Vec<u8> = vec![];
        loop {
            // This read should find the end. A file may have grown since it was
            // listed, but one that begins again would never finish.
            let ending = at > 0 && size.map_or(short, |n| at >= n);
            let mut t = vec![0u8; if self.level < 16 { 22 } else { 38 }];
            t[2..6].copy_from_slice(&handle.to_be_bytes());
            if self.level < 16 {
                let low = u32::try_from(at).map_err(|_| Error::Host("Files over 4 GB aren't supported on this system".into()))?;
                t[10..14].copy_from_slice(&low.to_be_bytes());
            } else { t[30..38].copy_from_slice(&at.to_be_bytes()); }
            t[14..18].copy_from_slice(&self.block.to_be_bytes());
            Packet::new(FILE, 0x0003, &t).send(&mut self.s)?;
            let mut got = 0;
            let mut more = true;
            let mut repeated = false;
            loop {
                let r = Packet::receive(&mut self.s)?;
                match r.id() {
                    0x8003 => if let Some((_, d)) = r.sections_at(24).first() {
                        if at == 0 && start.len() < 4096 { start.extend_from_slice(&d[..d.len().min(4096 - start.len())]); }
                        if ending && got == 0 && !d.is_empty() && start.starts_with(&d[..d.len().min(start.len())]) { repeated = true; }
                        if repeated { more = false; }
                        got += d.len() as u64;
                        if more { more = sink(d)?; }
                    },
                    0x8001 => match r.u16(22)? { 0 | 22 => {} rc => return Err(failure(rc)) },
                    id => return Err(Error::Protocol(format!("file reply {id:04X}"))),
                }
                if r.u16(20)? == 0 { break; }
            }
            if repeated { return Err(Error::Protocol("the system keeps sending this file from the beginning".into())); }
            if got == 0 || !more { return Ok(()); }
            short = got < self.block as u64;
            at += got;
        }
    }
}
