//! Lays out an SCS printer data stream as plain-text pages.
use crate::ebcdic;

#[derive(Default)]
struct Page { lines: Vec<Vec<char>>, row: usize, col: usize }

impl Page {
    fn put(&mut self, c: char) {
        if self.row < 400 && self.col < 400 {
            if self.lines.len() <= self.row { self.lines.resize(self.row + 1, vec![]); }
            let l = &mut self.lines[self.row];
            if l.len() <= self.col { l.resize(self.col + 1, ' '); }
            // Overstrikes (bold, underline) keep the visible character.
            if c != ' ' && !(c == '_' && l[self.col] != ' ') { l[self.col] = c; }
        }
        self.col += 1;
    }
    fn text(&self) -> String {
        self.lines.iter().map(|l| l.iter().collect::<String>().trim_end().to_string()).collect::<Vec<_>>().join("\n")
    }
}

pub fn to_pages(d: &[u8]) -> Vec<String> {
    let mut pages = vec![];
    let mut p = Page::default();
    let mut i = 0;
    while i < d.len() {
        let b = d[i];
        i += 1;
        let arg = |k: usize| d.get(i + k).copied().unwrap_or(0) as usize;
        match b {
            0x0C => { pages.push(p.text()); p = Page::default(); }
            0x15 | 0x1E => { p.row += 1; p.col = 0; }
            0x25 => p.row += 1,
            0x0D => p.col = 0,
            0x16 => p.col = p.col.saturating_sub(1),
            0x05 => p.col = (p.col / 8 + 1) * 8,
            0x34 => {
                let n = arg(1);
                match arg(0) {
                    0xC0 => p.col = n.saturating_sub(1),
                    0xC8 => p.col += n,
                    0xC4 => {
                        let row = n.saturating_sub(1);
                        if row < p.row { pages.push(p.text()); p = Page { col: p.col, ..Default::default() }; }
                        p.row = row;
                    }
                    0x4C => p.row += n,
                    _ => {}
                }
                i += 2;
            }
            0x2B => i += 1 + arg(1).max(1),
            0x35 => i += 1 + arg(0),
            0x04 => i += 1,
            0x28 => i += 2,
            0x40..=0xFF => p.put(ebcdic::to_char(b)),
            _ => {}
        }
    }
    if !p.lines.is_empty() { pages.push(p.text()); }
    if pages.is_empty() { pages.push(String::new()); }
    pages
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn positions_and_page_breaks() {
        let mut d = vec![0x2B, 0xD2, 0x04, 0x29, 0, 0, 0x34, 0xC4, 2, 0x34, 0xC0, 5];
        d.extend(ebcdic::encode("Total"));
        d.extend([0x15]);
        d.extend(ebcdic::encode("9"));
        d.push(0x0C);
        d.extend(ebcdic::encode("p2"));
        assert_eq!(to_pages(&d), ["\n    Total\n9", "p2"]);
    }
}
