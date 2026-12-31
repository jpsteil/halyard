//! EBCDIC code page 037 conversion.
use std::sync::OnceLock;

/// Unicode (Latin-1) value of every CP037 byte.
const TO_LATIN1: [u8; 256] = [
    0x00,0x01,0x02,0x03,0x9C,0x09,0x86,0x7F,0x97,0x8D,0x8E,0x0B,0x0C,0x0D,0x0E,0x0F,
    0x10,0x11,0x12,0x13,0x9D,0x85,0x08,0x87,0x18,0x19,0x92,0x8F,0x1C,0x1D,0x1E,0x1F,
    0x80,0x81,0x82,0x83,0x84,0x0A,0x17,0x1B,0x88,0x89,0x8A,0x8B,0x8C,0x05,0x06,0x07,
    0x90,0x91,0x16,0x93,0x94,0x95,0x96,0x04,0x98,0x99,0x9A,0x9B,0x14,0x15,0x9E,0x1A,
    0x20,0xA0,0xE2,0xE4,0xE0,0xE1,0xE3,0xE5,0xE7,0xF1,0xA2,0x2E,0x3C,0x28,0x2B,0x7C,
    0x26,0xE9,0xEA,0xEB,0xE8,0xED,0xEE,0xEF,0xEC,0xDF,0x21,0x24,0x2A,0x29,0x3B,0xAC,
    0x2D,0x2F,0xC2,0xC4,0xC0,0xC1,0xC3,0xC5,0xC7,0xD1,0xA6,0x2C,0x25,0x5F,0x3E,0x3F,
    0xF8,0xC9,0xCA,0xCB,0xC8,0xCD,0xCE,0xCF,0xCC,0x60,0x3A,0x23,0x40,0x27,0x3D,0x22,
    0xD8,0x61,0x62,0x63,0x64,0x65,0x66,0x67,0x68,0x69,0xAB,0xBB,0xF0,0xFD,0xFE,0xB1,
    0xB0,0x6A,0x6B,0x6C,0x6D,0x6E,0x6F,0x70,0x71,0x72,0xAA,0xBA,0xE6,0xB8,0xC6,0xA4,
    0xB5,0x7E,0x73,0x74,0x75,0x76,0x77,0x78,0x79,0x7A,0xA1,0xBF,0xD0,0xDD,0xDE,0xAE,
    0x5E,0xA3,0xA5,0xB7,0xA9,0xA7,0xB6,0xBC,0xBD,0xBE,0x5B,0x5D,0xAF,0xA8,0xB4,0xD7,
    0x7B,0x41,0x42,0x43,0x44,0x45,0x46,0x47,0x48,0x49,0xAD,0xF4,0xF6,0xF2,0xF3,0xF5,
    0x7D,0x4A,0x4B,0x4C,0x4D,0x4E,0x4F,0x50,0x51,0x52,0xB9,0xFB,0xFC,0xF9,0xFA,0xFF,
    0x5C,0xF7,0x53,0x54,0x55,0x56,0x57,0x58,0x59,0x5A,0xB2,0xD4,0xD6,0xD2,0xD3,0xD5,
    0x30,0x31,0x32,0x33,0x34,0x35,0x36,0x37,0x38,0x39,0xB3,0xDB,0xDC,0xD9,0xDA,0x9F,
];

pub fn to_char(b: u8) -> char {
    TO_LATIN1[b as usize] as char
}

pub fn from_char(c: char) -> Option<u8> {
    static REV: OnceLock<[u8; 256]> = OnceLock::new();
    let rev = REV.get_or_init(|| {
        let mut r = [0u8; 256];
        for (e, &u) in TO_LATIN1.iter().enumerate() {
            r[u as usize] = e as u8;
        }
        r
    });
    u8::try_from(c as u32).ok().map(|u| rev[u as usize])
}

pub fn decode(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| if b == 0 { ' ' } else { to_char(b) }).collect()
}

/// Encode, substituting `?` for characters outside the code page.
pub fn encode(s: &str) -> Vec<u8> {
    s.chars().map(|c| from_char(c).unwrap_or(0x6F)).collect()
}

/// Encode into a blank-padded fixed-width field.
pub fn encode_padded(s: &str, width: usize) -> Vec<u8> {
    let mut v = encode(s);
    v.resize(width, 0x40);
    v
}

/// How other single-byte code pages differ from 037: base CCSID, its euro
/// version, the byte values, and what they stand for in the euro version.
const VARIANTS: [(u16, u16, &[u8], &str); 10] = [
    (37, 1140, b"\x9f", "€"),
    (273, 1141, b"\x43\x4a\x4f\x59\x5a\x5f\x63\x6a\x7c\x9f\xa1\xb0\xb5\xba\xbb\xc0\xcc\xd0\xdc\xe0\xec\xfc", "{Ä!~Ü^[ö§€ß¢@¬|ä¦ü}Ö\\]"),
    (277, 1142, b"\x47\x4a\x4f\x5a\x5b\x5f\x67\x6a\x70\x7b\x7c\x80\x9c\x9e\x9f\xa1\xb0\xba\xbb\xc0\xd0\xdc", "}#!€Å^$ø¦ÆØ@{[]ü¢¬|æå~"),
    (278, 1143, b"\x43\x47\x4a\x4f\x51\x5a\x5b\x5f\x63\x67\x6a\x71\x79\x7b\x7c\x9f\xa1\xb0\xb5\xba\xbb\xc0\xcc\xd0\xdc\xe0\xec", "{}§!`€Å^#$ö\\éÄÖ]ü¢[¬|ä¦å~É@"),
    (280, 1144, b"\x44\x48\x4a\x4f\x51\x54\x58\x5a\x5f\x6a\x79\x7b\x7c\x90\x9f\xa1\xb0\xb1\xb5\xba\xbb\xc0\xcd\xd0\xdd\xe0", "{\\°!]}~é^òù£§[€ì¢#@¬|à¦è`ç"),
    (284, 1145, b"\x49\x4a\x5a\x69\x6a\x7b\x9f\xa1\xb0\xba\xbb\xbd", "¦[]#ñÑ€¨¢^!~"),
    (285, 1146, b"\x4a\x5b\x9f\xa1\xb0\xb1\xba\xbc", "$£€¯¢[^~"),
    (297, 1147, b"\x44\x48\x4a\x4f\x51\x54\x5a\x5f\x6a\x79\x7b\x7c\x90\x9f\xa0\xa1\xb0\xb1\xb5\xba\xbb\xbd\xc0\xd0\xdd\xe0", "@\\°!{}§^ùµ£à[€`¨¢#]¬|~éè¦ç"),
    (500, 1148, b"\x4a\x4f\x5a\x5f\x9f\xb0\xba\xbb", "[!]^€¢¬|"),
    (871, 1149, b"\x4a\x4f\x5a\x5f\x79\x7c\x8c\x8e\x9c\x9e\x9f\xa1\xac\xae\xb0\xba\xbb\xbe\xc0\xcc\xd0\xe0\xec", "Þ!ÆÖðÐ`{}]€ö@[¢¬|\\þ~æ´^"),
];
fn variant(ccsid: u16) -> Option<&'static (u16, u16, &'static [u8], &'static str)> { VARIANTS.iter().find(|v| ccsid != 0 && (v.0 == ccsid || v.1 == ccsid)) }
/// Whether `decode_ccsid` has this code page, rather than falling back to 037.
pub fn known(ccsid: u16) -> bool { variant(ccsid).is_some() }
pub fn decode_ccsid(bytes: &[u8], ccsid: u16) -> String {
    let Some(v) = variant(ccsid).filter(|v| v.0 != 37 || ccsid == 1140) else { return decode(bytes) };
    let chars: Vec<char> = v.3.chars().map(|c| if c == '€' && ccsid == v.0 { '¤' } else { c }).collect();
    bytes.iter().map(|b| v.2.iter().position(|x| x == b).map_or_else(|| if *b == 0 { ' ' } else { to_char(*b) }, |i| chars[i])).collect()
}

/// What terminals can be set to: the code page, what it's called, and the keyboard
/// type that goes with it, from IBM's table in "IBM i globalization". All use character set 697.
pub const TERMINALS: [(u16, &str, &str); 11] = [(37, "US English (037)", "USB"), (273, "German (273)", "AGB"), (277, "Danish (277)", "DMB"), (277, "Norwegian (277)", "NWB"), (278, "Finnish and Swedish (278)", "FNB"),
    (280, "Italian (280)", "ITB"), (284, "Spanish (284)", "SPB"), (285, "UK English (285)", "UKB"), (297, "French (297)", "FAB"), (500, "International (500)", "INB"), (871, "Icelandic (871)", "ICB")];
/// The one a keyboard type means. An empty one, or one that isn't known, is US English.
pub fn terminal(keyboard: &str) -> (u16, &'static str, &'static str) { *TERMINALS.iter().find(|t| t.2 == keyboard).unwrap_or(&TERMINALS[0]) }
/// One character of a terminal's code page.
pub fn char_in(b: u8, ccsid: u16) -> char { variant(ccsid).filter(|v| v.0 != 37).and_then(|v| v.3.chars().nth(v.2.iter().position(|x| *x == b)?)).map_or_else(|| to_char(b), |c| if c == '€' && ccsid < 1000 { '¤' } else { c }) }
pub fn byte_in(c: char, ccsid: u16) -> Option<u8> { if matches!(ccsid, 0 | 37) { from_char(c) } else { (0x40..=0xFE).find(|&b| char_in(b, ccsid) == c) } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn national_code_pages() {
        for v in VARIANTS { assert_eq!(v.2.len(), v.3.chars().count(), "{}", v.0); }
        assert_eq!((decode_ccsid(&[0x4A, 0xC1, 0x9F], 500), decode_ccsid(&[0x9F], 1140), decode_ccsid(&[0x9F], 37)), ("[A¤".into(), "€".into(), "¤".into()));
        assert_eq!(decode_ccsid(&[0xC0, 0xFC, 0x7C], 273), "ä]§");
    }
    #[test]
    fn terminals_read_and_type_their_own_characters() {
        for (n, name, k) in TERMINALS {
            assert_eq!((terminal(k).1, known(n)), (name, true));
            for b in 0x40..=0xFEu8 { let c = char_in(b, n); assert_eq!((byte_in(c, n), c.to_string()), (Some(b), decode_ccsid(&[b], n)), "{n} {b:02x}"); }
        }
        assert_eq!((char_in(0xB5, 273), byte_in('@', 273), byte_in('ß', 273), byte_in('@', 37), byte_in('€', 273)), ('@', Some(0xB5), Some(0xA1), Some(0x7C), None));
        assert_eq!((terminal("").2, terminal("XYZ").2), ("USB", "USB"));
    }
    #[test]
    fn table_is_a_bijection() {
        for b in 0..=255u8 {
            assert_eq!(from_char(to_char(b)), Some(b));
        }
    }
    #[test]
    fn known_text() {
        assert_eq!(encode("QSECOFR 09"), [0xD8,0xE2,0xC5,0xC3,0xD6,0xC6,0xD9,0x40,0xF0,0xF9]);
        assert_eq!(decode(&[0xC1, 0x81, 0x5B, 0x7C]), "Aa$@");
    }
}
