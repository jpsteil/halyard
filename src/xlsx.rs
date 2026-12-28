//! A one-sheet Excel workbook, written without compression.
use crate::host::database::{Rows, Value};
use std::fmt::Write;

const ROWS: usize = 1_048_575;
const CELL: usize = 32_767;

fn crc(b: &[u8]) -> u32 {
    static T: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let t = T.get_or_init(|| std::array::from_fn(|i| (0..8).fold(i as u32, |c, _| if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 })));
    !b.iter().fold(!0u32, |c, &x| t[((c ^ x as u32) & 255) as usize] ^ (c >> 8))
}
fn zip(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let (mut out, mut dir) = (vec![], vec![]);
    for (name, data) in files {
        let at = out.len() as u32;
        // Version, flags, method, time, date (1980-01-01).
        let mut head: Vec<u8> = [20u16, 0, 0, 0, 0x21].iter().flat_map(|v| v.to_le_bytes()).collect();
        for v in [crc(data), data.len() as u32, data.len() as u32] { head.extend(v.to_le_bytes()); }
        head.extend((name.len() as u16).to_le_bytes());
        head.extend([0, 0]);
        out.extend(*b"PK\x03\x04");
        out.extend(&head);
        out.extend(name.as_bytes());
        out.extend(data);
        dir.extend(*b"PK\x01\x02\x14\x00");
        dir.extend(&head);
        dir.extend([0; 10]);
        dir.extend(at.to_le_bytes());
        dir.extend(name.as_bytes());
    }
    let (at, n) = (out.len() as u32, files.len() as u16);
    out.extend(&dir);
    out.extend(*b"PK\x05\x06\0\0\0\0");
    out.extend([n.to_le_bytes(), n.to_le_bytes()].concat());
    out.extend((dir.len() as u32).to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0, 0]);
    out
}
fn letters(mut n: usize) -> String {
    let mut s = String::new();
    loop { s.insert(0, (b'A' + (n % 26) as u8) as char); if n < 26 { return s; } n = n / 26 - 1; }
}
fn escape(s: &str) -> String {
    s.chars().take(CELL).fold(String::with_capacity(s.len()), |mut o, c| { match c {
        '&' => o.push_str("&amp;"), '<' => o.push_str("&lt;"), '>' => o.push_str("&gt;"), '"' => o.push_str("&quot;"),
        // XML can't carry most control characters at all.
        '\t' | '\n' => o.push(c), '\r' => o.push_str("&#13;"), c if c.is_control() || matches!(c, '\u{FFFE}' | '\u{FFFF}') => o.push(' '), c => o.push(c),
    } o })
}
/// Excel keeps 15 digits, so longer numbers are stored as text instead.
fn fits(n: &str) -> bool { n.split('E').next().unwrap_or("").chars().filter(char::is_ascii_digit).skip_while(|c| *c == '0').count() <= 15 }

/// Fails when the data can't fit the format.
pub fn write(data: &Rows, order: &[usize]) -> Result<Vec<u8>, String> {
    if order.len() > ROWS || data.columns.len() > 16_384 { return Err("This result is too big for one Excel sheet".into()); }
    let mut s = String::from(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews><cols>"#);
    for (i, c) in data.columns.iter().enumerate() {
        let w = order.iter().take(1000).map(|&r| data.rows[r][i].show().chars().count()).chain([c.name.chars().count()]).max().unwrap_or(8).clamp(6, 48) + 2;
        let _ = write!(s, r#"<col min="{0}" max="{0}" width="{w}" customWidth="1"/>"#, i + 1);
    }
    s.push_str("</cols><sheetData><row r=\"1\">");
    let text = |s: &mut String, col: usize, row: usize, style: u8, v: &str| { let _ = write!(s, r#"<c r="{}{row}" s="{style}" t="inlineStr"><is><t xml:space="preserve">{}</t></is></c>"#, letters(col), escape(v)); };
    for (i, c) in data.columns.iter().enumerate() { text(&mut s, i, 1, 1, &c.name); }
    s.push_str("</row>");
    for (n, &r) in order.iter().enumerate() {
        let _ = write!(s, "<row r=\"{}\">", n + 2);
        for (i, v) in data.rows[r].iter().enumerate() {
            match v {
                Value::Null => {}
                Value::Number(x) if fits(x) => { let _ = write!(s, r#"<c r="{}{}"><v>{x}</v></c>"#, letters(i), n + 2); }
                v => text(&mut s, i, n + 2, 0, &v.show()),
            }
        }
        s.push_str("</row>");
        if s.len() > 2 << 30 { return Err("This result is too big for one Excel file".into()); }
    }
    s.push_str("</sheetData></worksheet>");
    let x = |s: &str| format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>{s}").into_bytes();
    const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const PKG: &str = "http://schemas.openxmlformats.org/package/2006";
    const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    const TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml";
    Ok(zip(&[
        ("[Content_Types].xml", x(&format!(r#"<Types xmlns="{PKG}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="{TYPE}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="{TYPE}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="{TYPE}.styles+xml"/></Types>"#))),
        ("_rels/.rels", x(&format!(r#"<Relationships xmlns="{PKG}/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#))),
        ("xl/workbook.xml", x(&format!(r#"<workbook xmlns="{MAIN}" xmlns:r="{REL}"><sheets><sheet name="Results" sheetId="1" r:id="rId1"/></sheets></workbook>"#))),
        ("xl/_rels/workbook.xml.rels", x(&format!(r#"<Relationships xmlns="{PKG}/relationships"><Relationship Id="rId1" Type="{REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="{REL}/styles" Target="styles.xml"/></Relationships>"#))),
        ("xl/styles.xml", x(&format!(r#"<styleSheet xmlns="{MAIN}"><fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#))),
        ("xl/worksheets/sheet1.xml", s.into_bytes()),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parts() {
        assert_eq!(crc(b"123456789"), 0xCBF4_3926);
        assert_eq!((letters(0), letters(25), letters(26), letters(701), letters(702)), ("A".into(), "Z".into(), "AA".into(), "ZZ".into(), "AAA".into()));
        assert!(fits("-123456789012.345") && !fits("1234567890123456") && fits("0.000000000000001"));
        assert_eq!(escape("a<b>&\u{1}"), "a&lt;b&gt;&amp; ");
    }
}
