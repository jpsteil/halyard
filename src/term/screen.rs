//! Display buffer, format table and operator keying rules for a 5250 display.
use crate::ebcdic;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color { Green, White, Red, Turquoise, Yellow, Pink, Blue }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    pub color: Color,
    pub reverse: bool,
    pub underline: bool,
    pub blink: bool,
    pub hidden: bool,
}

impl Style {
    /// Decode a screen attribute byte (0x20..=0x3F).
    pub fn from_attr(attr: u8) -> Style {
        let a = attr & 0x1F;
        let low = a & 0x07;
        let (color, underline, blink) = match a >> 3 {
            0 => (if low & 2 != 0 { Color::White } else { Color::Green }, low & 4 != 0, false),
            1 => (Color::Red, low & 4 != 0, low & 2 != 0),
            2 => (if low & 2 != 0 { Color::Yellow } else { Color::Turquoise }, low & 4 != 0, false),
            _ => (if low & 2 != 0 { Color::Blue } else { Color::Pink }, low & 4 != 0, false),
        };
        Style { color, reverse: low & 1 != 0, underline, blink, hidden: low == 7 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shift { Alpha, AlphaOnly, NumericShift, NumericOnly, Katakana, Digits, Io, SignedNumeric }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    /// Buffer index of the first data position (after the attribute).
    pub start: usize,
    pub len: usize,
    pub ffw: u16,
    pub fcw: Vec<u16>,
    pub attr: u8,
}

impl Field {
    pub fn bypass(&self) -> bool { self.ffw & 0x2000 != 0 }
    pub fn dup_enabled(&self) -> bool { self.ffw & 0x1000 != 0 }
    pub fn mdt(&self) -> bool { self.ffw & 0x0800 != 0 }
    pub fn set_mdt(&mut self, on: bool) { if on { self.ffw |= 0x0800 } else { self.ffw &= !0x0800 } }
    pub fn auto_enter(&self) -> bool { self.ffw & 0x0080 != 0 }
    pub fn exit_required(&self) -> bool { self.ffw & 0x0040 != 0 }
    pub fn monocase(&self) -> bool { self.ffw & 0x0020 != 0 }
    pub fn adjust(&self) -> u8 { (self.ffw & 7) as u8 }
    pub fn transparent(&self) -> bool { self.fcw.iter().any(|w| w >> 8 == 0x84) }
    pub fn shift(&self) -> Shift {
        match (self.ffw >> 8) & 7 {
            0 => Shift::Alpha, 1 => Shift::AlphaOnly, 2 => Shift::NumericShift, 3 => Shift::NumericOnly,
            4 => Shift::Katakana, 5 => Shift::Digits, 6 => Shift::Io, _ => Shift::SignedNumeric,
        }
    }
    pub fn signed(&self) -> bool { self.shift() == Shift::SignedNumeric }
    pub fn end(&self) -> usize { self.start + self.len }
    pub fn contains(&self, p: usize) -> bool { p >= self.start && p < self.end() }
    /// Positions the operator can type into (the sign position is reserved).
    fn typable(&self) -> usize { if self.signed() { self.len.saturating_sub(1) } else { self.len } }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyError { Protected, NumericOnly, AlphaOnly, DigitsOnly, FieldFull, SignNotAllowed, DupNotAllowed, NotInCodePage }

impl KeyError {
    pub fn message(self) -> &'static str {
        match self {
            KeyError::Protected => "This part of the screen is protected",
            KeyError::NumericOnly => "This field takes numbers only",
            KeyError::AlphaOnly => "This field takes letters only",
            KeyError::DigitsOnly => "This field takes digits 0-9 only",
            KeyError::FieldFull => "No room to insert in this field",
            KeyError::SignNotAllowed => "Field Minus works only in signed numeric fields",
            KeyError::DupNotAllowed => "Dup isn't allowed in this field",
            KeyError::NotInCodePage => "That character isn't in the session's code page",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Screen {
    pub rows: usize,
    pub cols: usize,
    /// Raw buffer: EBCDIC, with attribute bytes in place.
    pub cells: Vec<u8>,
    /// The code page of its characters; 0 is 037.
    pub page: u16,
    pub fields: Vec<Field>,
    pub cursor: usize,
    pub home: Option<usize>,
    pub locked: bool,
    pub insert: bool,
    pub message_waiting: bool,
    pub alarm: bool,
    pub error_row: usize,
    pub error: Option<String>,
    /// Start-of-header bytes, kept for command key switches and save/restore.
    pub header: Vec<u8>,
}

impl Default for Screen { fn default() -> Self { Self::new(24, 80) } }

impl Screen {
    pub fn new(rows: usize, cols: usize) -> Self {
        Screen { rows, cols, cells: vec![0; rows * cols], page: 0, fields: vec![], cursor: 0, home: None, locked: true,
            insert: false, message_waiting: false, alarm: false, error_row: rows - 1, error: None, header: vec![] }
    }
    pub fn size(&self) -> usize { self.rows * self.cols }
    pub fn row_col(&self, p: usize) -> (usize, usize) { (p / self.cols, p % self.cols) }

    pub fn clear(&mut self, rows: usize, cols: usize) {
        let (light, page) = (self.message_waiting, self.page);
        *self = Screen::new(rows, cols);
        (self.message_waiting, self.page) = (light, page);
    }
    pub fn clear_format(&mut self) {
        self.fields.clear();
        self.header.clear();
        self.home = None;
        self.error_row = self.rows - 1;
    }
    pub fn field_at(&self, p: usize) -> Option<usize> { self.fields.iter().position(|f| f.contains(p)) }
    fn input_at(&self, p: usize) -> Result<usize, KeyError> {
        self.field_at(p).filter(|&i| !self.fields[i].bypass()).ok_or(KeyError::Protected)
    }
    pub fn add_field(&mut self, f: Field) {
        match self.fields.iter().position(|x| x.start >= f.start) {
            Some(i) if self.fields[i].start == f.start => self.fields[i] = f,
            Some(i) => self.fields.insert(i, f),
            None => self.fields.push(f),
        }
    }
    pub fn home_position(&self) -> usize {
        self.home.or_else(|| self.fields.iter().find(|f| !f.bypass()).map(|f| f.start)).unwrap_or(0)
    }

    /// Style for every cell; attributes carry forward across rows.
    pub fn styles(&self) -> Vec<Style> {
        let mut cur = Style::from_attr(0x20);
        self.cells.iter().map(|&b| {
            if b & 0xE0 == 0x20 { cur = Style::from_attr(b); Style::from_attr(0x20) } else { cur }
        }).collect()
    }
    /// Displayable character; attributes, nulls and controls show as blanks.
    pub fn glyph(&self, p: usize) -> char { if self.cells[p] < 0x40 { ' ' } else { ebcdic::char_in(self.cells[p], self.page) } }
    /// Row text as the operator sees it: hidden cells are blank.
    pub fn row_text(&self, row: usize) -> String {
        let st = self.styles();
        (row * self.cols..(row + 1) * self.cols).map(|p| if st[p].hidden { ' ' } else { self.glyph(p) }).collect()
    }

    // ---- operator actions -------------------------------------------------

    pub fn move_cursor(&mut self, dr: isize, dc: isize) {
        let (r, c) = self.row_col(self.cursor);
        let r = (r as isize + dr).rem_euclid(self.rows as isize) as usize;
        let n = (r * self.cols + c) as isize + dc;
        self.cursor = n.rem_euclid(self.size() as isize) as usize;
    }

    /// Type one character. Returns true when the field requests auto-enter.
    pub fn type_char(&mut self, c: char) -> Result<bool, KeyError> {
        let i = self.input_at(self.cursor)?;
        let f = self.fields[i].clone();
        let c = if f.monocase() { { let mut u = c.to_uppercase(); if u.len() == 1 { u.next().unwrap_or(c) } else { c } } } else { c };
        match f.shift() {
            Shift::AlphaOnly if !(c.is_alphabetic() || matches!(c, ' ' | ',' | '.' | '-')) => return Err(KeyError::AlphaOnly),
            Shift::NumericOnly if !(c.is_ascii_digit() || matches!(c, ' ' | ',' | '.' | '-' | '+')) => return Err(KeyError::NumericOnly),
            Shift::Digits if !c.is_ascii_digit() => return Err(KeyError::DigitsOnly),
            Shift::SignedNumeric if !c.is_ascii_digit() && c != ' ' => return Err(KeyError::NumericOnly),
            _ => {}
        }
        let b = ebcdic::byte_in(c, self.page).filter(|&b| b >= 0x40).ok_or(KeyError::NotInCodePage)?;
        let last = f.start + f.typable();
        if self.cursor >= last { return Err(KeyError::Protected); }
        if self.insert {
            if !matches!(self.cells[last - 1], 0 | 0x40) { return Err(KeyError::FieldFull); }
            self.cells.copy_within(self.cursor..last - 1, self.cursor + 1);
        }
        self.cells[self.cursor] = b;
        self.fields[i].set_mdt(true);
        if self.cursor + 1 < last { self.cursor += 1; }
        else if f.auto_enter() { return Ok(true); }
        else if !f.exit_required() { self.next_field(); }
        Ok(false)
    }
    pub fn delete(&mut self) -> Result<(), KeyError> {
        let i = self.input_at(self.cursor)?;
        let last = self.fields[i].start + self.fields[i].typable();
        if self.cursor >= last { return Err(KeyError::Protected); }
        self.cells.copy_within(self.cursor + 1..last, self.cursor);
        self.cells[last - 1] = 0;
        self.fields[i].set_mdt(true);
        Ok(())
    }
    pub fn backspace(&mut self) -> Result<(), KeyError> {
        let i = self.input_at(self.cursor)?;
        if self.cursor == self.fields[i].start { self.prev_field(); return Ok(()); }
        self.cursor -= 1;
        self.delete()
    }
    pub fn erase_eof(&mut self) -> Result<(), KeyError> {
        let i = self.input_at(self.cursor)?;
        let end = self.fields[i].end();
        self.cells[self.cursor..end].fill(0);
        self.fields[i].set_mdt(true);
        Ok(())
    }
    pub fn erase_input(&mut self) {
        for f in self.fields.iter_mut().filter(|f| !f.bypass()) {
            self.cells[f.start..f.end()].fill(0);
            f.set_mdt(true);
        }
        self.cursor = self.home_position();
    }
    /// Field Exit: clear to the end, right-adjust if asked, go to the next field.
    pub fn field_exit(&mut self) -> Result<bool, KeyError> { self.leave_field(false) }
    pub fn field_minus(&mut self) -> Result<bool, KeyError> {
        let i = self.input_at(self.cursor)?;
        if !matches!(self.fields[i].shift(), Shift::SignedNumeric | Shift::NumericOnly) { return Err(KeyError::SignNotAllowed); }
        self.leave_field(true)
    }
    fn leave_field(&mut self, minus: bool) -> Result<bool, KeyError> {
        let i = self.input_at(self.cursor)?;
        let f = self.fields[i].clone();
        let last = f.start + f.typable();
        // A full exit-required field leaves the cursor on its final character.
        let keep = self.cursor + 1 == last && f.exit_required() && self.cells[self.cursor] != 0;
        let from = if keep { last } else { self.cursor.min(last) };
        self.cells[from..last].fill(0);
        let fill = match f.adjust() { 5 => Some(0xF0), 6 => Some(0x40), _ if f.signed() => Some(0x40), _ => None };
        if let Some(fill) = fill {
            let typed = self.cells[f.start..from].to_vec();
            let pad = last - f.start - typed.len();
            self.cells[f.start..f.start + pad].fill(fill);
            self.cells[f.start + pad..last].copy_from_slice(&typed);
        }
        if f.signed() { self.cells[last] = if minus { 0x60 } else { 0x40 }; }
        else if minus { let c = &mut self.cells[last - 1]; if *c >= 0xF0 { *c = 0xD0 | (*c & 0x0F); } }
        self.fields[i].set_mdt(true);
        if f.auto_enter() { return Ok(true); }
        self.next_field();
        Ok(false)
    }
    pub fn dup(&mut self) -> Result<bool, KeyError> {
        let i = self.input_at(self.cursor)?;
        if !self.fields[i].dup_enabled() { return Err(KeyError::DupNotAllowed); }
        let end = self.fields[i].end();
        self.cells[self.cursor..end].fill(0x1C);
        self.fields[i].set_mdt(true);
        if self.fields[i].auto_enter() { return Ok(true); }
        self.next_field();
        Ok(false)
    }
    pub fn next_field(&mut self) {
        let mut it = self.fields.iter().filter(|f| !f.bypass() && f.len > 0);
        let first = it.clone().next().map(|f| f.start);
        if let Some(p) = it.find(|f| f.start > self.cursor).map(|f| f.start).or(first) { self.cursor = p; }
    }
    pub fn prev_field(&mut self) {
        let it = self.fields.iter().filter(|f| !f.bypass() && f.len > 0);
        let last = it.clone().next_back().map(|f| f.start);
        if let Some(p) = it.rev().find(|f| f.start < self.cursor).map(|f| f.start).or(last) { self.cursor = p; }
    }
    /// Move to just after the last character typed in the current field.
    pub fn end_of_field(&mut self) {
        if let Some(f) = self.field_at(self.cursor).map(|i| &self.fields[i]) {
            let used = self.cells[f.start..f.end()].iter().rposition(|&b| !matches!(b, 0 | 0x40)).map_or(0, |n| n + 1);
            self.cursor = f.start + used.min(f.len.saturating_sub(1));
        }
    }
    /// Paste text; each line starts at the original column on the next row.
    /// Protected cells are skipped. Returns the number of characters placed.
    pub fn paste(&mut self, text: &str) -> usize {
        let (r0, c0) = self.row_col(self.cursor);
        let insert = std::mem::replace(&mut self.insert, false);
        let mut placed = 0;
        let mut end = self.cursor;
        for (n, line) in text.lines().enumerate() {
            for (k, c) in line.replace('\t', "    ").chars().enumerate() {
                let (r, col) = (r0 + n, c0 + k);
                if r >= self.rows || col >= self.cols { break; }
                self.cursor = r * self.cols + col;
                if self.type_char(c).is_ok() { placed += 1; end = r * self.cols + col + 1; }
            }
        }
        self.cursor = end.min(self.size() - 1);
        self.insert = insert;
        placed
    }
    pub fn text_in(&self, a: (usize, usize), b: (usize, usize)) -> String {
        let (r0, r1) = (a.0.min(b.0), a.0.max(b.0));
        let (c0, c1) = (a.1.min(b.1), a.1.max(b.1));
        (r0..=r1).map(|r| self.row_text(r).chars().skip(c0).take(c1 - c0 + 1).collect::<String>().trim_end().to_string())
            .collect::<Vec<_>>().join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn with_field(ffw: u16, len: usize) -> Screen {
        let mut s = Screen::new(24, 80);
        s.add_field(Field { start: 81, len, ffw, fcw: vec![], attr: 0x24 });
        s.add_field(Field { start: 200, len: 5, ffw: 0x4000, fcw: vec![], attr: 0x24 });
        s.cursor = 81;
        s
    }
    #[test]
    fn typing_sets_mdt_and_advances_to_next_field() {
        let mut s = with_field(0x4020, 3);
        for c in "abc".chars() { s.type_char(c).unwrap(); }
        assert_eq!(&s.row_text(1)[1..4], "ABC");
        assert!(s.fields[0].mdt());
        assert_eq!(s.cursor, 200);
    }
    #[test]
    fn protected_and_numeric_rules() {
        let mut s = with_field(0x4300, 3);
        assert_eq!(s.type_char('x'), Err(KeyError::NumericOnly));
        s.cursor = 0;
        assert_eq!(s.type_char('1'), Err(KeyError::Protected));
    }
    #[test]
    fn right_adjust_zero_fill() {
        let mut s = with_field(0x4305, 5);
        for c in "42".chars() { s.type_char(c).unwrap(); }
        s.field_exit().unwrap();
        assert_eq!(&s.row_text(1)[1..6], "00042");
    }
    #[test]
    fn signed_field_minus() {
        let mut s = with_field(0x4700, 5);
        for c in "42".chars() { s.type_char(c).unwrap(); }
        s.field_minus().unwrap();
        assert_eq!(&s.row_text(1)[1..6], "  42-");
    }
    #[test]
    fn insert_refuses_when_full() {
        let mut s = with_field(0x4000, 2);
        s.type_char('a').unwrap(); s.type_char('b').unwrap();
        s.cursor = 81; s.insert = true;
        assert_eq!(s.type_char('c'), Err(KeyError::FieldFull));
    }
    #[test]
    fn hidden_text_never_leaks_to_row_text() {
        let mut s = with_field(0x4000, 6);
        s.cells[80] = 0x27;
        for c in "secret".chars() { s.type_char(c).unwrap(); }
        assert!(!s.row_text(1).contains("secret"));
    }
}
