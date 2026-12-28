//! The 20-byte header and length/code-point sections shared by all host servers.
use crate::net::{Error, Result};
use std::io::{Read, Write};

pub const FILE: u16 = 0xE002;
pub const PRINT: u16 = 0xE003;
pub const DATABASE: u16 = 0xE004;
pub const SIGNON: u16 = 0xE009;

#[derive(Clone, Debug)]
pub struct Packet(pub Vec<u8>);

impl Packet {
    pub fn new(server: u16, id: u16, template: &[u8]) -> Self {
        let mut v = vec![0; 20];
        v[6..8].copy_from_slice(&server.to_be_bytes());
        v[16..18].copy_from_slice(&(template.len() as u16).to_be_bytes());
        v[18..20].copy_from_slice(&id.to_be_bytes());
        v.extend_from_slice(template);
        Packet(v)
    }
    pub fn attributes(mut self, client: u8) -> Self { self.0[4] = client; self }
    pub fn section(mut self, cp: u16, data: &[u8]) -> Self {
        self.0.extend((data.len() as u32 + 6).to_be_bytes());
        self.0.extend(cp.to_be_bytes());
        self.0.extend_from_slice(data);
        self
    }
    pub fn send(mut self, w: &mut impl Write) -> Result<()> {
        let n = self.0.len() as u32;
        self.0[..4].copy_from_slice(&n.to_be_bytes());
        w.write_all(&self.0)?;
        w.flush()?;
        Ok(())
    }
    pub fn receive(r: &mut impl Read) -> Result<Packet> {
        let mut h = [0u8; 20];
        r.read_exact(&mut h)?;
        let n = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as usize;
        if !(20..=64 << 20).contains(&n) { return Err(Error::Protocol(format!("invalid message length {n}"))); }
        let mut v = h.to_vec();
        v.resize(n, 0);
        r.read_exact(&mut v[20..])?;
        Ok(Packet(v))
    }
    pub fn id(&self) -> u16 { self.u16(18).unwrap_or(0) }
    fn bytes<const N: usize>(&self, at: usize) -> Result<[u8; N]> {
        self.0.get(at..at + N).and_then(|s| s.try_into().ok()).ok_or_else(|| Error::Protocol("message too short".into()))
    }
    pub fn u16(&self, at: usize) -> Result<u16> { self.bytes(at).map(u16::from_be_bytes) }
    pub fn u32(&self, at: usize) -> Result<u32> { self.bytes(at).map(u32::from_be_bytes) }
    pub fn u64(&self, at: usize) -> Result<u64> { self.bytes(at).map(u64::from_be_bytes) }
    /// Sections beginning at `at` as (code point, data).
    pub fn sections_at(&self, mut at: usize) -> Vec<(u16, &[u8])> {
        let mut out = vec![];
        while let (Ok(len), Ok(cp)) = (self.u32(at), self.u16(at + 4)) {
            let end = at.saturating_add(len as usize);
            let Some(d) = self.0.get(at + 6..end) else { break };
            out.push((cp, d));
            at = end;
        }
        out
    }
    pub fn sections(&self) -> Vec<(u16, &[u8])> { self.sections_at(20 + self.u16(16).unwrap_or(0) as usize) }
}

pub fn utf16(s: &str) -> Vec<u8> { s.encode_utf16().flat_map(u16::to_be_bytes).collect() }
pub fn from_utf16(b: &[u8]) -> String {
    String::from_utf16_lossy(&b.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>())
}
