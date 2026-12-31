//! Text files opened for editing. Anything not edited is written back exactly
//! as it was, whatever its encoding and line endings.
use crate::ebcdic;

const UTF8: u16 = 1208;
const WINDOWS: u16 = 1252;
/// What the encodings a file can be read as are called.
pub const ENCODINGS: [(u16, &str); 12] = [(UTF8, "UTF-8"), (WINDOWS, "Windows-1252"), (37, "EBCDIC 37 US"), (273, "EBCDIC 273 German"), (277, "EBCDIC 277 Danish"), (278, "EBCDIC 278 Swedish"), (280, "EBCDIC 280 Italian"), (284, "EBCDIC 284 Spanish"), (285, "EBCDIC 285 UK"), (297, "EBCDIC 297 French"), (500, "EBCDIC 500 International"), (871, "EBCDIC 871 Icelandic")];
pub fn encoding_name(ccsid: u16) -> &'static str { ENCODINGS.iter().find(|e| e.0 == ccsid).map_or("this member's encoding", |e| e.1) }
/// Windows-1252 from 0x80 to 0x9F. Elsewhere it matches Unicode.
const C1: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";

/// Bytes as Windows-1252, which can read anything.
pub fn windows(b: &[u8]) -> String { let high: Vec<char> = C1.chars().collect(); b.iter().map(|&b| if (0x80..0xA0).contains(&b) { high[b as usize - 0x80] } else { b as char }).collect() }
fn decode(b: &[u8], ccsid: u16) -> Option<String> {
    Some(match ccsid {
        UTF8 => String::from_utf8(b.to_vec()).ok()?,
        WINDOWS => windows(b),
        n => ebcdic::decode_ccsid(b, n),
    })
}
/// Encode text, or say which character has no place in this encoding.
pub fn encode(s: &str, ccsid: u16) -> Result<Vec<u8>, char> {
    match ccsid {
        UTF8 => Ok(s.as_bytes().to_vec()),
        WINDOWS => s.chars().map(|c| match C1.chars().position(|x| x == c) { Some(i) => Ok(0x80 + i as u8), None => u8::try_from(c as u32).ok().filter(|b| !(0x80..0xA0).contains(b)).ok_or(c) }).collect(),
        819 => s.chars().map(|c| u8::try_from(c as u32).map_err(|_| c)).collect(),
        n => {
            // Zero reads as a blank, so leave it out.
            let table: std::collections::HashMap<char, u8> = (1..=255u8).filter_map(|b| Some((ebcdic::decode_ccsid(&[b], n).chars().next()?, b))).collect();
            s.chars().map(|c| table.get(&c).copied().ok_or(c)).collect()
        }
    }
}
/// Why a character can't be stored, and where it is.
pub fn misfit(text: &str, c: char, ccsid: u16) -> String {
    let line = text.split('\n').position(|l| l.contains(c)).unwrap_or(0) + 1;
    format!("\"{c}\" on line {line} can't be stored in {}", encoding_name(ccsid))
}

/// A file as it was read, and how to turn edited text back into one.
#[derive(Clone, Debug, PartialEq)]
pub struct FileText { pub bytes: Vec<u8>, pub encoding: u16, mark: bool, ending: &'static str }
impl FileText {
    /// Read a file, guessing its encoding unless told. Returns its text too.
    pub fn open(bytes: Vec<u8>, encoding: Option<u16>) -> Result<(FileText, String), String> {
        if bytes.contains(&0) { return Err("This isn't a plain text file, so it can't be edited here".into()); }
        let encoding = encoding.unwrap_or_else(|| if std::str::from_utf8(&bytes).is_ok() { UTF8 } else if bytes.iter().filter(|b| **b == 0x40).count() * 20 > bytes.len() { 37 } else { WINDOWS });
        let mut s = decode(&bytes, encoding).ok_or_else(|| format!("This file isn't {}", encoding_name(encoding)))?;
        let mark = s.starts_with('\u{FEFF}');
        if mark { s.remove(0); }
        // Files that mix line endings keep theirs as they are.
        let (pairs, feeds, returns) = (s.matches("\r\n").count(), s.matches('\n').count(), s.matches('\r').count());
        let ending = if pairs > 0 && pairs == feeds && pairs == returns { "\r\n" } else if feeds + returns == 0 && s.contains('\u{85}') { "\u{85}" } else { "\n" };
        let text = if ending == "\n" { s } else { s.replace(ending, "\n") };
        let f = FileText { bytes, encoding, mark, ending };
        if f.encode(&text).is_ok_and(|b| b == f.bytes) { Ok((f, text)) } else { Err(format!("This file can't be edited safely as {}", encoding_name(encoding))) }
    }
    /// The same file with new contents.
    pub fn now(self, bytes: Vec<u8>) -> FileText { FileText { bytes, ..self } }
    pub fn encode(&self, text: &str) -> Result<Vec<u8>, String> {
        let s = if self.ending == "\n" { text.to_string() } else { text.replace('\n', self.ending) };
        encode(&if self.mark { format!("\u{FEFF}{s}") } else { s }, self.encoding).map_err(|c| misfit(text, c, self.encoding))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn untouched_files_stay_the_same() {
        let e = |s: &str, n| encode(s, n).unwrap();
        for (b, encoding, text) in [(b"a\r\nb\r\n".to_vec(), 1208, "a\nb\n"), (b"a\r\nb\nc".to_vec(), 1208, "a\r\nb\nc"), ("\u{FEFF}é\n".into(), 1208, "é\n"), (b"caf\xe9 \x80\n".to_vec(), 1252, "café €\n"),
            (e("a b c\u{85}d e", 37), 37, "a b c\nd e"), (vec![], 1208, "")] {
            let (f, t) = FileText::open(b.clone(), None).unwrap();
            assert_eq!((f.encoding, t.as_str(), f.encode(&t).unwrap()), (encoding, text, b));
        }
        for (n, _) in ENCODINGS.iter().skip(1) { let all: Vec<u8> = (1..=255).collect(); let (f, t) = FileText::open(all.clone(), Some(*n)).unwrap(); assert_eq!(f.encode(&t).unwrap(), all, "{n}"); }
        assert!(FileText::open(vec![1, 0], None).is_err() && FileText::open(vec![0xFF], Some(1208)).is_err());
    }
    #[test]
    fn says_what_does_not_fit() {
        let (f, t) = FileText::open(b"caf\xe9".to_vec(), None).unwrap();
        assert_eq!(f.encode(&format!("{t}\n→")).unwrap_err(), "\"→\" on line 2 can't be stored in Windows-1252");
        assert_eq!(encode("[", 273), Ok(vec![0x63]));
    }
}
