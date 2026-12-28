//! Turns text pages into a PDF, using the Courier font every PDF reader has.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paper { Letter, A4 }
impl Paper {
    /// The paper people use where this computer's region settings say it is.
    pub fn local() -> Paper { if crate::system::letter_paper() { Paper::Letter } else { Paper::A4 } }
    pub fn name(self) -> &'static str { match self { Paper::Letter => "Letter", Paper::A4 => "A4" } }
    fn size(self) -> (f32, f32) { match self { Paper::Letter => (612.0, 792.0), Paper::A4 => (595.0, 842.0) } }
}

pub(crate) const MARGIN: f32 = 36.0;
/// Courier's width and our line spacing, relative to the font size.
pub(crate) const ADVANCE: f32 = 0.6;
pub(crate) const LEADING: f32 = 1.2;

pub(crate) struct Fit { pub width: f32, pub height: f32, pub font: f32 }
/// One layout for the whole report, so every page prints at the same size.
pub(crate) fn fit(pages: &[String], paper: Paper) -> Fit {
    let cols = pages.iter().flat_map(|p| p.lines()).map(|l| l.trim_end().chars().count()).max().unwrap_or(0).max(1) as f32;
    let rows = pages.iter().map(|p| p.trim_end().lines().count()).max().unwrap_or(0).max(1) as f32;
    let font = |w: f32, h: f32| ((w - 2.0 * MARGIN) / (cols * ADVANCE)).min((h - 2.0 * MARGIN) / (rows * LEADING)).min(10.0);
    let (w, h) = paper.size();
    let (tall, wide) = (font(w, h), font(h, w));
    if wide > tall * 1.02 { Fit { width: h, height: w, font: wide } } else { Fit { width: w, height: h, font: tall } }
}

/// A PDF string in WinAnsi encoding.
fn string(s: &str, out: &mut Vec<u8>) {
    out.push(b'(');
    for c in s.chars() {
        match c {
            '(' | ')' | '\\' => out.extend([b'\\', c as u8]),
            ' '..='~' => out.push(c as u8),
            '\u{a0}'..='\u{ff}' => out.extend(format!("\\{:03o}", c as u32).bytes()),
            '€' => out.extend(b"\\200"),
            _ => out.push(b'?'),
        }
    }
    out.push(b')');
}

pub fn render(title: &str, pages: &[String], paper: Paper) -> Vec<u8> {
    let f = fit(pages, paper);
    let mut out = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut at = vec![];
    let mut object = |body: &[u8]| {
        at.push(out.len());
        out.extend(format!("{} 0 obj\n", at.len()).bytes());
        out.extend(body);
        out.extend(b"\nendobj\n");
    };
    // Objects 1 to 4 are fixed; each page then takes two: itself and its text.
    object(b"<< /Type /Catalog /Pages 2 0 R >>");
    let kids: String = (0..pages.len()).map(|i| format!("{} 0 R ", 5 + 2 * i)).collect();
    object(format!("<< /Type /Pages /Count {} /Kids [{kids}] >>", pages.len()).as_bytes());
    object(b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>");
    let mut info = b"<< /Producer (Halyard) /Title ".to_vec();
    string(title, &mut info);
    info.extend(b" >>");
    object(&info);
    for (i, p) in pages.iter().enumerate() {
        object(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources << /Font << /F 3 0 R >> >> /Contents {} 0 R >>", f.width, f.height, 6 + 2 * i).as_bytes());
        let mut text = format!("BT /F {:.3} Tf {:.3} TL {MARGIN} {:.3} Td\n", f.font, f.font * LEADING, f.height - MARGIN - f.font).into_bytes();
        for l in p.trim_end().lines() {
            string(l.trim_end(), &mut text);
            text.extend(b" Tj T*\n");
        }
        text.extend(b"ET");
        let mut body = format!("<< /Length {} >>\nstream\n", text.len()).into_bytes();
        body.extend(text);
        body.extend(b"\nendstream");
        object(&body);
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", at.len() + 1).bytes());
    for a in &at { out.extend(format!("{a:010} 00000 n \n").bytes()); }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R /Info 4 0 R >>\nstartxref\n{xref}\n%%EOF\n", at.len() + 1).bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wide_reports_turn_sideways_and_fit() {
        let page = |c: usize, r: usize| vec![vec!["X".repeat(c); r].join("\n")];
        for (c, r, sideways) in [(80, 60, false), (132, 60, true), (198, 66, true), (20, 5, false)] {
            let f = fit(&page(c, r), Paper::Letter);
            assert_eq!(f.width > f.height, sideways, "{c}x{r}");
            assert!(c as f32 * ADVANCE * f.font <= f.width - 2.0 * MARGIN + 0.1 && r as f32 * LEADING * f.font <= f.height - 2.0 * MARGIN + 0.1);
            assert!(f.font <= 10.0);
        }
    }
    #[test]
    fn offsets_and_escapes_are_right() {
        let d = render("A (b)", &["a\\(é)\u{1}€".into(), String::new()], Paper::A4);
        let s = String::from_utf8_lossy(&d);
        assert!(s.contains("(a\\\\\\(\\351\\)?\\200) Tj") && s.contains("/Title (A \\(b\\))") && s.contains("/Count 2"));
        let find = |t: &[u8]| d.windows(t.len()).rposition(|w| w == t).unwrap();
        let xref: usize = std::str::from_utf8(&d[find(b"startxref\n") + 10..]).unwrap().lines().next().unwrap().parse().unwrap();
        let table = std::str::from_utf8(&d[xref..]).unwrap();
        for (n, l) in table.lines().skip(3).take(8).enumerate() {
            let at: usize = l[..10].parse().unwrap();
            assert!(d[at..].starts_with(format!("{} 0 obj", n + 1).as_bytes()));
        }
    }
}
