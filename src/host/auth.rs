//! Password substitutes and server sign-on. Clear passwords are never sent.
use super::{packet::*, secret::Secret, Login};
use crate::ebcdic;
use crate::net::{self, Error, Result, Stream};
use des::cipher::{BlockCipherEncrypt, KeyInit};
use hmac::Mac;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};
use zeroize::Zeroizing;

type Seed = [u8; 8];
const SEQUENCE: Seed = [0, 0, 0, 0, 0, 0, 0, 1];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemInfo { pub version: String, pub password_level: u8, pub job: String }

fn des(key: Seed, block: Seed) -> Seed {
    let mut b = block.into();
    des::Des::new(&key.into()).encrypt_block(&mut b);
    b.into()
}
fn xor(a: Seed, b: Seed) -> Seed { std::array::from_fn(|i| a[i] ^ b[i]) }

/// Names and passwords starting with a digit are stored with a leading Q.
fn fix(s: &str) -> String { let s = Zeroizing::new(s.to_uppercase()); if s.starts_with(|c: char| c.is_ascii_digit()) { format!("Q{}", *s) } else { s.to_string() } }

/// Password levels 0 and 1 (RFC 4777 section 5.1).
fn des_token(user: &str, password: &str) -> Seed {
    let id = ebcdic::encode_padded(&fix(user), 10);
    let pw = Zeroizing::new(ebcdic::encode(&Zeroizing::new(fix(password))));
    let mut folded: Seed = id[..8].try_into().unwrap();
    // Only 9 and 10 character names are folded into eight bytes.
    if fix(user).chars().count() > 8 {
        for (i, b) in folded.iter_mut().enumerate() { *b ^= (id[8 + i / 4] << (2 * (i % 4))) & 0xC0; }
    }
    let token = |part: &[u8]| {
        let mut p = [0x40u8; 8];
        p[..part.len()].copy_from_slice(part);
        let k = u64::from_be_bytes(p) ^ 0x5555_5555_5555_5555;
        des((k << 1).to_be_bytes(), folded)
    };
    let mut key = token(&pw[..pw.len().min(8)]);
    if pw.len() > 8 { key = xor(key, token(&pw[8..pw.len().min(10)])); }
    key
}
fn des_substitute(key: Seed, user: &str, server: Seed, client: Seed) -> Vec<u8> {
    let seq = u64::from_be_bytes(server).wrapping_add(1).to_be_bytes();
    let wide = ebcdic::encode_padded(&fix(user), 16);
    let halves: [Seed; 2] = [wide[..8].try_into().unwrap(), wide[8..16].try_into().unwrap()];
    [seq, client, xor(halves[0], seq), xor(halves[1], seq), SEQUENCE].iter()
        .fold([0; 8], |iv, &b| des(key, xor(iv, b))).to_vec()
}

fn unicode_user(user: &str) -> Vec<u8> { utf16(&format!("{:<10}", user.to_uppercase())) }

/// Password levels 2 and 3 (RFC 4777 section 5.2).
fn sha1_token(user: &str, password: &str) -> Vec<u8> { Sha1::new().chain_update(unicode_user(user)).chain_update(Zeroizing::new(utf16(password)).as_slice()).finalize().to_vec() }
fn sha1_substitute(token: &[u8], user: &str, server: Seed, client: Seed) -> Vec<u8> {
    let id = unicode_user(user);
    Sha1::new().chain_update(token).chain_update(server).chain_update(client).chain_update(&id).chain_update(SEQUENCE).finalize().to_vec()
}

/// Password level 4: PBKDF2 token, SHA-512 substitute.
fn sha512_token(user: &str, password: &str) -> Vec<u8> {
    let tail = &password[password.char_indices().rev().nth(3).map_or(0, |c| c.0)..];
    let tail = Zeroizing::new(format!("{tail:<4}"));
    let salt = Sha256::new().chain_update(unicode_user(user)).chain_update(Zeroizing::new(utf16(&tail)).as_slice()).finalize();
    pbkdf2_sha512(password.as_bytes(), &salt, 10022).to_vec()
}
fn sha512_substitute(token: &[u8], user: &str, server: Seed, client: Seed) -> Vec<u8> {
    let id = unicode_user(user);
    Sha512::new().chain_update(token).chain_update(server).chain_update(client).chain_update(&id).chain_update(SEQUENCE).finalize().to_vec()
}
/// One 64-byte PBKDF2-HMAC-SHA512 block.
fn pbkdf2_sha512(password: &[u8], salt: &[u8], rounds: u32) -> [u8; 64] {
    let prf = <hmac::Hmac<Sha512> as hmac::KeyInit>::new_from_slice(password).expect("HMAC accepts any key length");
    let mut u: [u8; 64] = prf.clone().chain_update(salt).chain_update(1u32.to_be_bytes()).finalize().into_bytes().into();
    let mut out = u;
    for _ in 1..rounds {
        u = prf.clone().chain_update(u).finalize().into_bytes().into();
        out.iter_mut().zip(u).for_each(|(o, x)| *o ^= x);
    }
    out
}

/// The way passwords are protected at a password level; higher is stronger.
fn scheme(level: u8) -> u8 { match level { 0 | 1 => 0, 2 | 3 => 1, _ => 2 } }
/// The scrambled password a scheme needs, whatever the connection.
pub(super) fn token(scheme: u8, user: &str, password: &str) -> Zeroizing<Vec<u8>> {
    Zeroizing::new(match scheme { 0 => des_token(user, password).to_vec(), 1 => sha1_token(user, password), _ => sha512_token(user, password) })
}
/// Proof of the password for one connection.
fn substitute(level: u8, secret: &Secret, user: &str, server: Seed, client: Seed) -> Result<(u8, Vec<u8>)> {
    let k = scheme(level);
    secret.with(k, user, |t| match k {
        0 => (1, des_substitute(t.try_into().expect("a DES token is 8 bytes"), user, server, client)),
        1 => (3, sha1_substitute(t, user, server, client)),
        _ => (7, sha512_substitute(t, user, server, client)),
    })
}

/// Signs a terminal on without its sign-on screen (RFC 4777 section 5).
#[derive(Clone)]
pub struct Terminal { pub user: String, pub secret: std::sync::Arc<Secret>, pub level: u8 }
impl std::fmt::Debug for Terminal { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, "Terminal({})", self.user) } }
impl Terminal {
    /// Answer the system's seed with one of our own and proof of the password.
    pub fn prove(&self, server: Seed) -> Result<(Seed, Vec<u8>)> { let client = seed()?; Ok((client, substitute(self.level, &self.secret, &self.user, server, client)?.1)) }
}

fn seed() -> Result<Seed> {
    let mut s = [0; 8];
    getrandom::fill(&mut s).map_err(|e| Error::Protocol(e.to_string()))?;
    Ok(s)
}
fn seed_from(b: &[u8]) -> Result<Seed> { b.get(..8).and_then(|s| s.try_into().ok()).ok_or_else(|| Error::Protocol("no server seed".into())) }

fn check(rc: u32) -> Result<()> {
    if rc == 0 { return Ok(()); }
    Err(Error::Refused(match (rc >> 16, rc & 0xFFFF) {
        (2, 1) => "User ID not found".into(),
        (2, 2) => "This user profile is disabled".into(),
        (3, 0xB) => "Incorrect password".into(),
        (3, 0xC) => "Incorrect password. One more failure will disable the profile".into(),
        (3, 0xD) => "The password has expired. Change it in a terminal session first".into(),
        (3, 0x10) => "This profile has no password (*NONE), so it can't sign on".into(),
        _ => format!("Sign-on failed (code {rc:08X})"),
    }))
}

fn job(p: &Packet) -> String {
    p.sections().iter().find(|s| s.0 == 0x111F).and_then(|s| s.1.get(4..)).map(|b| ebcdic::decode(b).trim().to_string()).unwrap_or_default()
}

fn open(l: &Login, port: u16) -> Result<Stream> {
    let s = net::connect(&l.host, port, l.tls.then_some(l.pin.as_str()))?;
    s.set_read_timeout(Some(std::time::Duration::from_secs(60)))?;
    Ok(s)
}

/// Verify credentials with the sign-on server and learn the system's level.
/// A server asking for a weaker scheme than `l.level` gets nothing.
pub fn sign_on(l: &Login) -> Result<SystemInfo> {
    if l.user.is_empty() || l.user.chars().count() > 10 { return Err(Error::Host("User names are 1 to 10 characters".into())); }
    if !l.secret.plausible() { return Err(Error::Host("Enter your password".into())); }
    let mut s = open(l, l.ports.signon)?;
    let client = seed()?;
    Packet::new(SIGNON, 0x7003, &[]).section(0x1101, &1u32.to_be_bytes()).section(0x1102, &10u16.to_be_bytes())
        .section(0x1103, &client).send(&mut s)?;
    let r = Packet::receive(&mut s)?;
    check(r.u32(20)?)?;
    let find = |cp| r.sections().iter().find(|s| s.0 == cp).map(|s| s.1);
    let v = find(0x1101).and_then(|b| <[u8; 4]>::try_from(b).ok()).map(u32::from_be_bytes).unwrap_or(0);
    let level = find(0x1119).and_then(|b| b.first().copied()).unwrap_or(0);
    if let Some(was) = l.level.filter(|was| scheme(level) < scheme(*was)) { return Err(Error::Weaker { was, now: level }); }
    let server = seed_from(find(0x1103).unwrap_or_default())?;
    let (kind, sub) = substitute(level, &l.secret, &l.user, server, client)?;
    Packet::new(SIGNON, 0x7004, &[kind]).section(0x1113, &1200u32.to_be_bytes()).section(0x1105, &sub)
        .section(0x1104, &ebcdic::encode_padded(&l.user.to_uppercase(), 10)).section(0x1128, &[1]).send(&mut s)?;
    let a = Packet::receive(&mut s)?;
    check(a.u32(20)?)?;
    Ok(SystemInfo { version: format!("V{}R{}M{}", v >> 16, (v >> 8) & 0xFF, v & 0xFF), password_level: level, job: job(&r) })
}

/// Connect and authenticate to a single host server.
pub fn start(l: &Login, server_id: u16, port: u16, level: u8) -> Result<Stream> {
    let mut s = open(l, port)?;
    let client = seed()?;
    Packet::new(server_id, 0x7001, &client).attributes(3).send(&mut s)?;
    let r = Packet::receive(&mut s)?;
    check(r.u32(20)?)?;
    let (kind, sub) = substitute(level, &l.secret, &l.user, seed_from(r.0.get(24..).unwrap_or_default())?, client)?;
    Packet::new(server_id, 0x7002, &[kind, 1]).attributes(2).section(0x1105, &sub)
        .section(0x1104, &ebcdic::encode_padded(&l.user.to_uppercase(), 10)).send(&mut s)?;
    check(Packet::receive(&mut s)?.u32(20)?)?;
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hex(s: &str) -> Vec<u8> { (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect() }
    fn s8(s: &str) -> Seed { hex(s).try_into().unwrap() }
    #[test]
    fn rfc4777_des_example() {
        assert_eq!(des_substitute(des_token("USER123", "ABCDEFG"), "USER123", s8("7D4C2319F28004B2"), s8("08BEF662D851F4B1")), hex("5A58BD50E4DD9B5F"));
    }
    #[test]
    fn rfc4777_sha_example() {
        assert_eq!(sha1_substitute(&sha1_token("USER123", "AbCdEfGh123?+"), "USER123", s8("3E3A71C78795E5F5"), s8("B1C806D5D377D994")),
            hex("E7FAB5F034BEDA42E91F439DD07532A24140E3DD"));
    }
    #[test]
    fn pbkdf2_known_answer() {
        assert_eq!(pbkdf2_sha512(b"password", b"salt", 1)[..16], hex("867f70cf1ade02cff3752599a3a53dc4")[..]);
        assert_eq!(pbkdf2_sha512(b"password", b"salt", 4096)[..16], hex("d197b1b33db0143e018b12f3d1d1479e")[..]);
    }
}
