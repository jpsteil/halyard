//! 5250 work station data stream: applies host commands to a [`Screen`] and
//! builds the replies.
use super::screen::{Color, Field, Screen};
use crate::ebcdic;

const ESC: u8 = 0x04;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aid { Enter, F(u8), PageUp, PageDown, Help, Clear, Print, RecordBackspace, Pa(u8) }

impl Aid {
    pub fn code(self) -> u8 {
        match self {
            Aid::Enter => 0xF1,
            Aid::F(n @ 1..=12) => 0x30 + n,
            Aid::F(n) => 0xB0 + n.clamp(13, 24) - 12,
            Aid::PageUp => 0xF4, Aid::PageDown => 0xF5, Aid::Help => 0xF3, Aid::Clear => 0xBD,
            Aid::Print => 0xF6, Aid::RecordBackspace => 0xF8,
            Aid::Pa(1) => 0x6C, Aid::Pa(2) => 0x6E, Aid::Pa(_) => 0x6B,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Read { Input, Mdt, MdtAlt }

#[derive(Debug, Default)]
pub struct Display {
    pub screen: Screen,
    read: Option<Read>,
    /// Row contents hidden behind a host error message.
    under_error: Option<(usize, Vec<u8>)>,
    pub allow_wide: bool,
}

/// Build a record: general data stream header plus payload.
pub fn record(flags: u8, opcode: u8, data: &[u8]) -> Vec<u8> {
    let len = (10 + data.len()) as u16;
    let mut v = len.to_be_bytes().to_vec();
    v.extend([0x12, 0xA0, 0, 0, 4, flags, 0, opcode]);
    v.extend_from_slice(data);
    v
}

struct Cursor<'a> { d: &'a [u8], i: usize }
type Parsed<T> = Result<T, [u8; 4]>;
const BAD_COMMAND: [u8; 4] = [0x10, 0x03, 0x01, 0x01];
const BAD_ADDRESS: [u8; 4] = [0x10, 0x05, 0x01, 0x22];
const SHORT: [u8; 4] = [0x10, 0x05, 0x01, 0x21];

impl<'a> Cursor<'a> {
    fn peek(&self) -> Option<u8> { self.d.get(self.i).copied() }
    fn next(&mut self) -> Parsed<u8> { let b = self.peek().ok_or(SHORT)?; self.i += 1; Ok(b) }
    fn word(&mut self) -> Parsed<u16> { Ok(u16::from_be_bytes([self.next()?, self.next()?])) }
    fn take(&mut self, n: usize) -> Parsed<&'a [u8]> {
        let s = self.d.get(self.i..self.i + n).ok_or(SHORT)?;
        self.i += n;
        Ok(s)
    }
}

/// Replies to one record. Real programs ask for one or two.
const MOST_REPLIES: usize = 32;

impl Display {
    pub fn new(allow_wide: bool) -> Self { Display { allow_wide, ..Default::default() } }

    /// Process one host record and return the records to send back.
    pub fn receive(&mut self, rec: &[u8]) -> Vec<Vec<u8>> {
        if rec.len() < 10 || rec[2..4] != [0x12, 0xA0] { return vec![]; }
        let opcode = rec[9];
        let body = &rec[(6 + rec[6] as usize).min(rec.len())..];
        match opcode {
            0x0A => { self.read = None; self.screen.locked = true; return vec![record(0, 0x0A, &[])]; }
            0x0B => self.screen.message_waiting = true,
            0x0C => self.screen.message_waiting = false,
            _ => {}
        }
        let mut out = vec![];
        if let Err(sense) = self.commands(&mut Cursor { d: body, i: 0 }, &mut out) {
            out.push(record(0x80, 0, &sense));
        }
        out
    }

    fn commands(&mut self, c: &mut Cursor, out: &mut Vec<Vec<u8>>) -> Parsed<()> {
        while c.peek().is_some() {
            // One request can ask for the screen thousands of times over.
            if out.len() >= MOST_REPLIES { return Err(BAD_COMMAND); }
            if c.next()? != ESC { return Err(BAD_COMMAND); }
            match c.next()? {
                0x40 => { self.reset_unit(24, 80); }
                0x20 => { if c.next()? == 0x80 || !self.allow_wide { self.reset_unit(24, 80) } else { self.reset_unit(27, 132) } }
                0x50 => { self.screen.clear_format(); self.read = None; self.screen.locked = true; }
                0x11 => self.write_to_display(c)?,
                0x21 => self.write_error(c, None)?,
                0x22 => { let (a, b) = (c.next()?, c.next()?); self.write_error(c, Some((a as usize, b as usize)))? }
                k @ (0x42 | 0x52 | 0x82) => {
                    let (cc1, cc2) = (c.next()?, c.next()?);
                    self.control1(cc1);
                    self.control2(cc2);
                    self.read = Some(match k { 0x42 => Read::Input, 0x52 => Read::Mdt, _ => Read::MdtAlt });
                    self.screen.locked = self.screen.error.is_some();
                }
                0x72 => out.push(record(0, 0, &self.reply(0, Read::Input, true))),
                0x83 => out.push(record(0, 0, &self.reply(0, Read::MdtAlt, true))),
                0x62 | 0x64 => {
                    let mut d = self.reply(0, Read::Mdt, false);
                    d.extend_from_slice(&self.screen.cells);
                    out.push(record(0, 0, &d));
                }
                0x02 => out.push(record(0, 4, &self.save(0x12))),
                0x03 => { c.take(5)?; out.push(record(0, 4, &self.save(0x13))) }
                // Saved screens are themselves a data stream; it follows directly.
                0x12 | 0x13 => { self.under_error = None; self.screen.error = None; }
                0x23 => {
                    let (n, top, bottom) = (c.next()?, c.next()? as usize, c.next()? as usize);
                    self.roll(n & 0x80 != 0, (n & 0x1F) as usize, top, bottom)?;
                }
                0xF3 => {
                    let len = c.word()? as usize;
                    let body = c.take(len.saturating_sub(2))?;
                    if body.starts_with(&[0xD9, 0x70]) { out.push(record(0, 0, &query_reply(self.allow_wide))); }
                }
                _ => return Err(BAD_COMMAND),
            }
        }
        Ok(())
    }

    fn reset_unit(&mut self, rows: usize, cols: usize) {
        self.screen.clear(rows, cols);
        self.read = None;
        self.under_error = None;
    }

    fn control1(&mut self, cc1: u8) {
        let op = cc1 >> 5;
        if op == 0 { return; }
        self.screen.locked = true;
        for f in &mut self.screen.fields {
            let input = !f.bypass();
            if input && ((op == 4 || op == 5) && f.mdt() || op >= 6) { self.screen.cells[f.start..f.start + f.len].fill(0); }
            if matches!(op, 3 | 7) || input && matches!(op, 2 | 5 | 6) { f.set_mdt(false); }
        }
    }
    fn control2(&mut self, cc2: u8) {
        if cc2 & 0x04 != 0 { self.screen.alarm = true; }
        if cc2 & 0x01 != 0 { self.screen.message_waiting = true; }
        else if cc2 & 0x02 != 0 { self.screen.message_waiting = false; }
        if cc2 & 0x08 != 0 && self.screen.error.is_none() { self.screen.locked = false; }
    }

    fn address(&self, c: &mut Cursor, col_zero_ok: bool) -> Parsed<isize> {
        let (r, col) = (c.next()? as usize, c.next()? as usize);
        let s = &self.screen;
        let ok = (1..=s.rows).contains(&r) && col <= s.cols && (col > 0 || (col_zero_ok && r == 1));
        if ok { Ok(((r - 1) * s.cols + col) as isize - 1) } else { Err(BAD_ADDRESS) }
    }

    fn write_to_display(&mut self, c: &mut Cursor) -> Parsed<()> {
        let (cc1, cc2) = (c.next()?, c.next()?);
        let was_locked = self.screen.locked;
        self.control1(cc1);
        let mut at: isize = 0;
        let mut moved = None;
        let size = self.screen.size() as isize;
        while let Some(b) = c.peek() {
            if b == ESC { break; }
            c.i += 1;
            match b {
                0x01 => {
                    let n = c.next()? as usize;
                    let h = c.take(n)?.to_vec();
                    self.screen.clear_format();
                    if let Some(&r) = h.get(3) {
                        if (1..=self.screen.rows).contains(&(r as usize)) { self.screen.error_row = r as usize - 1; }
                    }
                    self.screen.header = h;
                }
                0x02 | 0x03 => {
                    let to = self.address(c, false)?;
                    let fill = if b == 0x02 { c.next()? } else {
                        let n = (c.next()? as usize).saturating_sub(1);
                        c.take(n)?;
                        0
                    };
                    if to < at || at < 0 { return Err(BAD_ADDRESS); }
                    self.screen.cells[at as usize..=to as usize].fill(fill);
                    at = to + 1;
                }
                0x10 => {
                    let n = c.word()? as usize;
                    let d = c.take(n)?;
                    let a = usize::try_from(at).map_err(|_| BAD_ADDRESS)?;
                    self.screen.cells.get_mut(a..a + n).ok_or(BAD_ADDRESS)?.copy_from_slice(d);
                    at += n as isize;
                }
                0x11 => at = self.address(c, true)?,
                0x12 => { c.take(2)?; }
                0x13 => { let p = self.address(c, false)? as usize; self.screen.home = Some(p); moved = Some(p); }
                0x14 => moved = Some(self.address(c, false)? as usize),
                0x15 | 0x16 => { let n = c.word()? as usize; c.take(n.saturating_sub(2))?; }
                0x1D => at = self.start_field(c, at)?,
                _ => {
                    if at < 0 || at >= size { return Err(BAD_ADDRESS); }
                    self.screen.cells[at as usize] = b;
                    at += 1;
                }
            }
        }
        self.control2(cc2);
        if let Some(p) = moved { self.screen.cursor = p; }
        else if cc2 & 0x40 == 0 && was_locked && !self.screen.locked { self.screen.cursor = self.screen.home_position(); }
        Ok(())
    }

    fn start_field(&mut self, c: &mut Cursor, at: isize) -> Parsed<isize> {
        let is_attr = |b: u8| b & 0xE0 == 0x20;
        let mut ffw = None;
        let mut fcw = vec![];
        if !is_attr(c.peek().ok_or(SHORT)?) {
            ffw = Some(c.word()?);
            while !is_attr(c.peek().ok_or(SHORT)?) { fcw.push(c.word()?); }
        }
        let attr = c.next()?;
        let len = c.word()? as usize;
        let size = self.screen.size();
        if at >= 0 { *self.screen.cells.get_mut(at as usize).ok_or(BAD_ADDRESS)? = attr; }
        let start = (at + 1) as usize;
        if let Some(ffw) = ffw {
            if start + len > size { return Err(BAD_ADDRESS); }
            self.screen.add_field(Field { start, len, ffw, fcw, attr });
            if start + len < size { self.screen.cells[start + len] = 0x20; }
        }
        Ok(start as isize)
    }

    fn write_error(&mut self, c: &mut Cursor, window: Option<(usize, usize)>) -> Parsed<()> {
        self.clear_error();
        let cols = self.screen.cols;
        let row = self.screen.error_row;
        let base = row * cols;
        self.under_error = Some((row, self.screen.cells[base..base + cols].to_vec()));
        let (from, to) = window.map_or((0, cols), |(a, b)| (a.saturating_sub(1).min(cols), b.min(cols)));
        self.screen.cells[base + from..base + to.max(from)].fill(0);
        let mut at = base + from;
        let mut text = String::new();
        while let Some(b) = c.peek() {
            if b == ESC { break; }
            c.i += 1;
            match b {
                0x13 | 0x14 => self.screen.cursor = self.address(c, false)? as usize,
                0x11 => at = self.address(c, false)? as usize,
                _ => {
                    if at < self.screen.size() { self.screen.cells[at] = b; at += 1; }
                    text.push(if b < 0x40 { ' ' } else { ebcdic::char_in(b, self.screen.page) });
                }
            }
        }
        self.screen.error = Some(text.trim().to_string());
        self.screen.locked = true;
        Ok(())
    }
    fn clear_error(&mut self) {
        if let Some((row, old)) = self.under_error.take() {
            let b = row * self.screen.cols;
            if let Some(dst) = self.screen.cells.get_mut(b..b + old.len()) { dst.copy_from_slice(&old); }
        }
        self.screen.error = None;
    }
    /// Operator Reset: dismiss an error and unlock if the host is waiting for input.
    pub fn reset(&mut self) {
        self.screen.insert = false;
        if self.screen.error.is_some() { self.clear_error(); self.screen.locked = self.read.is_none(); }
    }

    fn roll(&mut self, down: bool, n: usize, top: usize, bottom: usize) -> Parsed<()> {
        let s = &mut self.screen;
        if top == 0 || top > bottom || bottom > s.rows { return Err(BAD_ADDRESS); }
        let (a, b, n) = ((top - 1) * s.cols, bottom * s.cols, n * s.cols);
        if n < b - a {
            if down { s.cells.copy_within(a..b - n, a + n) } else { s.cells.copy_within(a + n..b, a) }
        }
        Ok(())
    }

    /// Answer the outstanding read with an attention key. `None` if not invited.
    pub fn press(&mut self, aid: Aid) -> Option<Vec<u8>> {
        if self.screen.locked { return None; }
        let read = self.read.take()?;
        let suppressed = matches!(aid, Aid::F(n) if self.key_without_data(n))
            || matches!(aid, Aid::Clear | Aid::Help | Aid::Print | Aid::RecordBackspace | Aid::Pa(_));
        let data = self.reply(aid.code(), read, !suppressed);
        self.screen.locked = true;
        self.screen.insert = false;
        Some(record(0, 0, &data))
    }
    fn key_without_data(&self, n: u8) -> bool {
        let h = &self.screen.header;
        h.len() >= 7 && (u32::from_be_bytes([0, h[4], h[5], h[6]]) >> (n - 1)) & 1 == 1
    }

    fn reply(&self, aid: u8, read: Read, with_fields: bool) -> Vec<u8> {
        let s = &self.screen;
        let (r, c) = s.row_col(s.cursor);
        let mut d = vec![r as u8 + 1, c as u8 + 1, aid];
        if !with_fields || !s.fields.iter().any(|f| f.mdt()) { return d; }
        for f in &s.fields {
            if read == Read::Input {
                d.extend(self.field_data(f, read));
            } else if f.mdt() {
                let (r, c) = s.row_col(f.start);
                d.extend([0x11, r as u8 + 1, c as u8 + 1]);
                d.extend(self.field_data(f, read));
            }
        }
        d
    }
    fn field_data(&self, f: &Field, read: Read) -> Vec<u8> {
        let mut v = self.screen.cells[f.start..f.end()].to_vec();
        if f.transparent() { return v; }
        if f.signed() {
            // The sign position travels as the zone of the last digit.
            if v.pop() == Some(0x60) { if let Some(l) = v.last_mut() { *l = 0xD0 | (*l & 0x0F); } }
        }
        if read != Read::Input { while v.last() == Some(&0) { v.pop(); } }
        if read != Read::MdtAlt { for b in &mut v { if *b == 0 { *b = 0x40; } } }
        v
    }

    /// Encode the whole screen as a data stream that recreates it.
    fn save(&self, restore: u8) -> Vec<u8> {
        let s = &self.screen;
        let mut d = vec![ESC, restore];
        if s.cols == 132 { d.extend([ESC, 0x20, 0]) } else { d.extend([ESC, 0x40]) }
        d.extend([ESC, 0x11, 0, 0x40]);
        if !s.header.is_empty() { d.push(1); d.push(s.header.len() as u8); d.extend_from_slice(&s.header); }
        let addr = |p: usize| { let (r, c) = s.row_col(p); [r as u8 + 1, c as u8 + 1] };
        for f in &s.fields {
            d.push(0x11);
            d.extend(if f.start == 0 { [1, 0] } else { addr(f.start - 1) });
            d.push(0x1D);
            d.extend(f.ffw.to_be_bytes());
            for w in &f.fcw { d.extend(w.to_be_bytes()); }
            d.push(f.attr);
            d.extend((f.len as u16).to_be_bytes());
        }
        d.extend([0x11, 1, 1, 0x10]);
        d.extend((s.size() as u16).to_be_bytes());
        d.extend_from_slice(&s.cells);
        if let Some(h) = s.home { d.push(0x13); d.extend(addr(h)); }
        d.push(0x14);
        d.extend(addr(s.cursor));
        d
    }
}

fn query_reply(wide: bool) -> Vec<u8> {
    let mut d = vec![0, 0, 0x88, 0x00, 0x3A, 0xD9, 0x70, 0x80, 0x06, 0x00, 1, 0, 0];
    d.resize(29, 0);
    d.push(1);
    d.extend(ebcdic::encode(if wide { "3477" } else { "3179" }));
    d.extend(if wide { [0x00, 0xC6, 0xC3] } else { [0xF0, 0xF0, 0xF2] });
    d.extend([0x02, 0, 0, 0, 0, 0, 1, 0x01, 0x00, 0, 0, 0]);
    // Row 1/column 1 fields, alternate reads, PA keys, move cursor; colour; sizes.
    d.extend([0b0111_1011, if wide { 0x31 } else { 0x11 }, 0, 0, 0]);
    d.resize(61, 0);
    d
}

/// Colour name used by the UI legend and tests.
pub fn color_name(c: Color) -> &'static str {
    match c { Color::Green => "green", Color::White => "white", Color::Red => "red", Color::Turquoise => "turquoise",
        Color::Yellow => "yellow", Color::Pink => "pink", Color::Blue => "blue" }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn form() -> Vec<u8> {
        let mut d = vec![ESC, 0x40, ESC, 0x11, 0, 0x08, 0x01, 7, 0, 0, 0, 24, 0, 0, 0x04, 0x11, 1, 2];
        d.extend(ebcdic::encode("User"));
        d.extend([0x11, 2, 1, 0x1D, 0x40, 0x20, 0x24, 0, 10, 0x13, 2, 2, ESC, 0x52, 0, 0]);
        record(0, 3, &d)
    }
    #[test]
    fn form_round_trip() {
        let mut d = Display::new(false);
        assert!(d.receive(&form()).is_empty());
        assert!(!d.screen.locked);
        assert_eq!(d.screen.cursor, 81);
        for c in "jim".chars() { d.screen.type_char(c).unwrap(); }
        let r = d.press(Aid::Enter).unwrap();
        assert_eq!(&r[10..], [&[2, 5, 0xF1, 0x11, 2, 2][..], &ebcdic::encode("JIM")].concat());
        assert!(d.press(Aid::Enter).is_none(), "keyboard locks until the host answers");
    }
    #[test]
    fn command_key_switch_suppresses_data() {
        let mut d = Display::new(false);
        d.receive(&form());
        d.screen.type_char('x').unwrap();
        assert_eq!(d.press(Aid::F(3)).unwrap().len(), 13);
    }
    #[test]
    fn replies_to_one_record_are_limited() {
        let mut d = Display::new(true);
        let out = d.receive(&record(0, 4, &[ESC, 2].repeat(8000)));
        assert_eq!(out.len(), MOST_REPLIES + 1); // and the error
        assert_eq!(d.receive(&record(0, 4, &[ESC, 2])).len(), 1);
    }
    #[test]
    fn another_code_page_reads_and_types_right() {
        let mut d = Display::new(true);
        d.screen.page = 273;
        // Clearing the screen keeps the page.
        d.receive(&record(0, 3, &[ESC, 0x40, ESC, 0x11, 0, 0, 0x11, 1, 2, 0x7C, 0xB5, 0xC0, 0x11, 2, 1, 0x1D, 0x40, 0x20, 0x24, 0, 10, ESC, 0x52, 0, 0]));
        assert_eq!(d.screen.row_text(0).trim(), "§@ä");
        d.screen.cursor = d.screen.home_position();
        for c in "a@ßü".chars() { d.screen.type_char(c).unwrap(); }
        let at = d.screen.fields[0].start;
        assert_eq!(d.screen.cells[at..at + 4], [0xC1, 0xB5, 0xA1, 0x5A]);
    }
    #[test]
    fn save_then_restore_is_lossless() {
        let mut d = Display::new(true);
        d.receive(&form());
        d.screen.type_char('q').unwrap();
        let before = d.screen.clone();
        let saved = d.receive(&record(0, 4, &[ESC, 2])).remove(0);
        d.receive(&record(0, 3, &[ESC, 0x20, 0]));
        assert_eq!(d.screen.cols, 132);
        let mut back = saved[10..].to_vec();
        back.extend([ESC, 0x52, 0, 0]);
        assert!(d.receive(&record(0, 5, &back)).is_empty());
        assert_eq!((d.screen.cells, d.screen.fields, d.screen.cursor), (before.cells, before.fields, before.cursor));
    }
    #[test]
    fn error_line_is_restored_on_reset() {
        let mut d = Display::new(false);
        d.receive(&form());
        let mut e = vec![ESC, 0x21, 0x22];
        e.extend(ebcdic::encode("Not found"));
        d.receive(&record(0, 3, &e));
        assert_eq!(d.screen.error.as_deref(), Some("Not found"));
        assert!(d.screen.locked);
        d.reset();
        assert!(!d.screen.locked);
        assert_eq!(d.screen.row_text(23).trim(), "");
    }
    #[test]
    fn query_reply_matches_rfc1205_length() {
        let mut d = Display::new(true);
        let q = [0x00,0x11,0x12,0xA0,0,0,4,0,0,3,4,0xF3,0,5,0xD9,0x70,0];
        assert_eq!(d.receive(&q)[0].len(), 0x47);
    }
    #[test]
    fn malformed_input_never_panics() {
        let mut seed = 0x1234_5678u32;
        for _ in 0..40_000 {
            let mut d = Display::new(true);
            d.receive(&form());
            let body: Vec<u8> = (0..40).map(|i| {
                seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5;
                if i == 0 { ESC } else if i == 1 { [0x11, 0x21, 0x23, 0xF3, 0x12, 0x22][seed as usize % 6] }
                else if seed & 3 == 0 { (seed >> 8) as u8 } else { (seed >> 8) as u8 % 32 }
            }).collect();
            d.receive(&record(0, 3, &body));
        }
    }
}
