//! Telnet option negotiation and record framing for TN5250E.
use crate::{ebcdic, host::auth};

const IAC: u8 = 255; const DONT: u8 = 254; const DO: u8 = 253; const WONT: u8 = 252; const WILL: u8 = 251;
const SB: u8 = 250; const SE: u8 = 240; const EOR: u8 = 239;
const BINARY: u8 = 0; const TTYPE: u8 = 24; const END_RECORD: u8 = 25; const NEW_ENVIRON: u8 = 39;

#[derive(Debug, PartialEq, Eq)]
pub enum Event { Record(Vec<u8>), Send(Vec<u8>), Started { system: String, device: String }, Refused { code: String, reason: &'static str },
    /// The host went on sending without ever ending its message.
    Endless }

/// Far more than any screen: a full 27 × 132 one takes under 100 KB.
const MOST: usize = 1 << 20;

#[derive(Default)]
enum State { #[default] Data, Iac, Verb(u8), Sub, SubIac }

#[derive(Default)]
pub struct Telnet {
    state: State,
    rec: Vec<u8>,
    sub: Vec<u8>,
    pub wide: bool,
    pub device: String,
    pub keyboard: String,
    attempts: u32,
    started: bool,
    /// Sign on this way, if the system offers a seed.
    pub sign_on: Option<auth::Terminal>,
}

/// Escape and terminate an outbound record.
pub fn frame(rec: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(rec.len() + 2);
    for &b in rec { v.push(b); if b == IAC { v.push(IAC); } }
    v.extend([IAC, EOR]);
    v
}

impl Telnet {
    pub fn new(wide: bool, device: &str) -> Self { Telnet { wide, device: device.to_uppercase(), ..Default::default() } }

    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Event> {
        let mut out = vec![];
        for &b in bytes {
            if self.rec.len().max(self.sub.len()) >= MOST { (self.rec, self.sub, self.state) = Default::default(); out.push(Event::Endless); return out; }
            self.state = match std::mem::take(&mut self.state) {
                State::Data if b == IAC => State::Iac,
                State::Data => { self.rec.push(b); State::Data }
                State::Iac => match b {
                    IAC => { self.rec.push(IAC); State::Data }
                    EOR => { let r = std::mem::take(&mut self.rec); self.finish(r, &mut out); State::Data }
                    SB => { self.sub.clear(); State::Sub }
                    WILL | WONT | DO | DONT => State::Verb(b),
                    _ => State::Data,
                },
                State::Verb(v) => { self.option(v, b, &mut out); State::Data }
                State::Sub if b == IAC => State::SubIac,
                State::Sub => { self.sub.push(b); State::Sub }
                State::SubIac if b == SE => { self.subnegotiate(&mut out); State::Data }
                State::SubIac => { self.sub.push(b); State::Sub }
            };
        }
        out
    }

    fn option(&mut self, verb: u8, opt: u8, out: &mut Vec<Event>) {
        let known = matches!(opt, BINARY | END_RECORD) || verb == DO && matches!(opt, TTYPE | NEW_ENVIRON);
        let answer = match verb {
            DO => if known { WILL } else { WONT },
            WILL => if known { DO } else { DONT },
            _ => return,
        };
        out.push(Event::Send(vec![IAC, answer, opt]));
    }

    fn subnegotiate(&mut self, out: &mut Vec<Event>) {
        match self.sub.as_slice() {
            [TTYPE, 1, ..] => {
                let mut v = vec![IAC, SB, TTYPE, 0];
                v.extend(if self.wide { &b"IBM-3477-FC"[..] } else { &b"IBM-3179-2"[..] });
                v.extend([IAC, SE]);
                out.push(Event::Send(v));
            }
            [NEW_ENVIRON, 1, ..] => {
                let mut v = vec![IAC, SB, NEW_ENVIRON, 0];
                // Nothing goes out if the system doesn't offer a seed: then it shows its sign-on screen.
                if let Some((s, (seed, proof))) = self.sign_on.as_ref().and_then(|s| Some((s, s.prove(server_seed(&self.sub)?).ok()?))) {
                    let mut var = |kind: u8, name: &str, value: &[u8]| { v.push(kind); v.extend(name.bytes()); v.push(1); escape(value, &mut v); };
                    var(0, "USER", s.user.to_uppercase().as_bytes());
                    var(3, "IBMRSEED", &seed);
                    var(3, "IBMSUBSPW", &proof);
                }
                let mut var = |name: &str, value: &str| { v.push(3); v.extend(name.bytes()); v.push(1); v.extend(value.bytes()); };
                if !self.device.is_empty() { var("DEVNAME", &self.device_name()); }
                let (page, _, keyboard) = ebcdic::terminal(&self.keyboard);
                var("KBDTYPE", keyboard); var("CODEPAGE", &page.to_string()); var("CHARSET", "697"); var("IBMSENDCONFREC", "YES");
                v.extend([IAC, SE]);
                self.attempts += 1;
                out.push(Event::Send(v));
            }
            _ => {}
        }
    }

    /// The host asks again when a device name is taken, so vary the suffix.
    fn device_name(&self) -> String {
        if self.attempts == 0 { return self.device.clone(); }
        let suffix = self.attempts.to_string();
        let keep = 10usize.saturating_sub(suffix.len());
        self.device.chars().take(keep).collect::<String>() + &suffix
    }

    fn finish(&mut self, rec: Vec<u8>, out: &mut Vec<Event>) {
        // A startup response is flagged in the header and carries a four-character code.
        if !self.started && rec.len() >= 20 && rec[4] & 0x80 != 0 {
            let text = |a: usize, b: usize| rec.get(a..b.min(rec.len())).map(|s| ebcdic::decode(s).trim().to_string()).unwrap_or_default();
            let code = text(16, 20);
            out.push(match startup_error(&code) {
                None => { self.started = true; Event::Started { system: text(20, 28), device: text(28, 38) } }
                Some(reason) => Event::Refused { code, reason },
            });
            return;
        }
        out.push(Event::Record(rec));
    }
}

/// The seed in a request for variables, which follows the name it asks for.
fn server_seed(sub: &[u8]) -> Option<[u8; 8]> {
    let at = sub.windows(9).position(|w| w == b"\x03IBMRSEED")? + 9;
    // 2 marks the next byte as data, though it looks like a separator.
    let (mut out, mut data) = (vec![], false);
    for &b in &sub[at..] {
        if out.len() == 8 || !data && matches!(b, 0 | 1 | 3) { break; }
        data = !data && b == 2;
        if !data { out.push(b); }
    }
    out.try_into().ok()
}
fn escape(value: &[u8], out: &mut Vec<u8>) { for &b in value { if b <= 3 { out.push(2); } if b == IAC { out.push(IAC); } out.push(b); } }

fn startup_error(code: &str) -> Option<&'static str> {
    Some(match code {
        "I901" | "I902" | "I906" => return None,
        "2702" => "Device description not found", "2703" => "Controller description not found", "2777" => "Damaged device description",
        "8901" => "Device not varied on", "8902" => "Device not available", "8903" => "Device not valid for session",
        "8906" => "Session initiation failed", "8907" => "Session failure", "8910" => "Controller not valid for session",
        "8916" => "No matching device found", "8917" => "Not authorized to object", "8918" => "Job canceled",
        "8925" => "Creation of device failed", "8928" => "Change of device failed", "8930" => "Message queue does not exist",
        "8934" => "Start up for S/36 WSF received", "8935" => "Session rejected", "8936" => "Security failure on session attempt",
        "8937" => "Automatic sign-on rejected", "8940" => "Automatic configuration failed or not allowed",
        _ => "The system refused the session",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn negotiates_and_frames() {
        let mut t = Telnet::new(false, "desk");
        assert_eq!(t.feed(&[IAC, DO, NEW_ENVIRON]), [Event::Send(vec![IAC, WILL, NEW_ENVIRON])]);
        assert_eq!(t.feed(&[IAC, DO, 1]), [Event::Send(vec![IAC, WONT, 1])]);
        let Event::Send(e) = t.feed(&[IAC, SB, NEW_ENVIRON, 1, IAC, SE]).remove(0) else { panic!() };
        assert!(e.windows(12).any(|w| w == b"DEVNAME\x01DESK"));
        assert!(e.windows(37).any(|w| w == b"\x03KBDTYPE\x01USB\x03CODEPAGE\x0137\x03CHARSET\x01697\x03"));
        t.keyboard = "AGB".into();
        let Event::Send(e) = t.feed(&[IAC, SB, NEW_ENVIRON, 1, IAC, SE]).remove(0) else { panic!() };
        assert!(e.windows(13).any(|w| w == b"DEVNAME\x01DESK1"));
        assert!(e.windows(38).any(|w| w == b"\x03KBDTYPE\x01AGB\x03CODEPAGE\x01273\x03CHARSET\x01697\x03"));
        assert_eq!(t.feed(&frame(&[1, IAC, 2])), [Event::Record(vec![1, IAC, 2])]);
    }
    #[test]
    fn signs_on_when_offered_a_seed() {
        assert_eq!(server_seed(b"\x27\x01\x03IBMRSEEDab\x02\x01cd\x02\x02\xffg\x03IBMSUBSPW\x00\x03"), Some(*b"ab\x01cd\x02\xffg"));
        assert_eq!((server_seed(b"\x27\x01\x03IBMRSEEDshort\x03"), server_seed(b"\x27\x01")), (None, None));
        let mut v = vec![];
        escape(&[0, 9, IAC, 3], &mut v);
        assert_eq!(v, [2, 0, 9, IAC, IAC, 2, 3]);
        let mut t = Telnet::new(false, "");
        t.sign_on = Some(auth::Terminal { user: "jim".into(), secret: std::sync::Arc::new(crate::host::secret::Secret::typed("Purple7Fox".to_string())), level: 3 });
        let mut ask = |seed: &[u8]| { let mut m = vec![IAC, SB, NEW_ENVIRON, 1]; m.extend(seed); m.extend([IAC, SE]); let Event::Send(e) = t.feed(&m).remove(0) else { panic!() }; e };
        let has = |e: &[u8], s: &[u8]| e.windows(s.len()).any(|w| w == s);
        let e = ask(b"\x03IBMRSEED12345678\x00\x03");
        assert!(has(&e, b"\x00USER\x01JIM\x03IBMRSEED\x01") && has(&e, b"\x03IBMSUBSPW\x01") && !has(&e, b"Purple"));
        assert!(!has(&ask(b""), b"USER"));
    }
    #[test]
    fn messages_must_end() {
        for start in [&[][..], &[IAC, SB]] {
            let mut t = Telnet::new(false, "");
            t.feed(start);
            let ev: Vec<_> = (0..1025).flat_map(|_| t.feed(&[0x40; 1024])).collect();
            assert_eq!(ev, [Event::Endless]);
            assert!(t.rec.capacity().max(t.sub.capacity()) <= MOST);
        }
        let big = vec![7; MOST - 1];
        assert_eq!(Telnet::new(false, "").feed(&frame(&big)), [Event::Record(big)]);
    }
    #[test]
    fn split_reads_are_reassembled() {
        let mut t = Telnet::new(false, "");
        let f = frame(&[9, IAC, 8]);
        let ev: Vec<_> = f.iter().flat_map(|b| t.feed(&[*b])).collect();
        assert_eq!(ev, [Event::Record(vec![9, IAC, 8])]);
    }
}
