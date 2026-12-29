//! Query results as text, CSV, JSON, Excel and PDF. `order` lists row numbers
//! in the order they appear on screen.
use crate::host::database::{Rows, Value};
use crate::{pdf, xlsx};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format { Excel, Csv, Json, Pdf }
impl Format {
    pub const ALL: [Format; 4] = [Format::Excel, Format::Csv, Format::Json, Format::Pdf];
    pub fn label(self) -> &'static str { match self { Format::Excel => "Excel (.xlsx)", Format::Csv => "CSV", Format::Json => "JSON", Format::Pdf => "PDF" } }
    pub fn extension(self) -> &'static str { match self { Format::Excel => "xlsx", Format::Csv => "csv", Format::Json => "json", Format::Pdf => "pdf" } }
    pub fn write(self, d: &Rows, order: &[usize]) -> Result<Vec<u8>, String> {
        match self { Format::Excel => xlsx::write(d, order), Format::Csv => Ok(csv(d, order).into_bytes()), Format::Json => Ok(json(d, order).into_bytes()), Format::Pdf => Ok(pdf::render("Query results", &report(d, order), pdf::Paper::default())) }
    }
}

/// Text a spreadsheet would run as a formula gets an apostrophe in front, so
/// that a value in the database can't act on whoever opens the results.
fn inert(s: &str) -> std::borrow::Cow<'_, str> {
    // Leading space and quotes can be dropped on the way in.
    let t = s.trim_start_matches(|c: char| c.is_whitespace() || c.is_control() || c == '"');
    let number = |t: &str| t.trim_end().parse::<f64>().is_ok_and(f64::is_finite);
    let live = match t.chars().next() {
        Some('=' | '@' | '＝' | '＠') => true,
        Some('+' | '-' | '＋' | '－') => !number(t) && t.contains(char::is_alphanumeric),
        _ => false,
    };
    if live { format!("'{s}").into() } else { s.into() }
}
/// Only text can be a formula; numbers are left alone.
fn sheet(v: &Value) -> std::borrow::Cow<'_, str> { if let Value::Text(s) = v { inert(s) } else { v.show() } }

/// Tab-separated, for pasting into a spreadsheet.
pub fn tabbed(d: &Rows, order: &[usize], headings: bool) -> String {
    let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
    let head = headings.then(|| d.columns.iter().map(|c| clean(&inert(&c.name))).collect::<Vec<_>>().join("\t"));
    head.into_iter().chain(order.iter().map(|&r| d.rows[r].iter().map(|v| clean(&sheet(v))).collect::<Vec<_>>().join("\t"))).collect::<Vec<_>>().join("\n")
}
pub fn csv(d: &Rows, order: &[usize]) -> String {
    let cell = |s: &str| if s.contains(['"', ',', '\n', '\r']) || s != s.trim() { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() };
    let mut out = d.columns.iter().map(|c| cell(&inert(&c.name))).collect::<Vec<_>>().join(",") + "\r\n";
    for &r in order { out.push_str(&d.rows[r].iter().map(|v| cell(&sheet(v))).collect::<Vec<_>>().join(",")); out.push_str("\r\n"); }
    out
}
pub fn json(d: &Rows, order: &[usize]) -> String {
    let text = |s: &str| serde_json::to_string(s).unwrap_or_default();
    // Joins can repeat a column name, but an object can't repeat a key.
    let mut names: Vec<String> = vec![];
    for c in &d.columns {
        let mut n = c.name.clone();
        let mut i = 2;
        while names.contains(&n) { n = format!("{}_{i}", c.name); i += 1; }
        names.push(n);
    }
    let row = |r: usize| format!("  {{\n{}\n  }}", names.iter().zip(&d.rows[r]).map(|(n, v)| format!("    {}: {}", text(n), match v { Value::Null | Value::Bad => "null".into(), Value::Number(n) => n.clone(), v => text(&v.show()) })).collect::<Vec<_>>().join(",\n"));
    if order.is_empty() { return "[]\n".into(); }
    format!("[\n{}\n]\n", order.iter().map(|&r| row(r)).collect::<Vec<_>>().join(",\n"))
}
/// Plain-text pages. Columns that don't fit side by side continue on later pages.
pub fn report(d: &Rows, order: &[usize]) -> Vec<String> {
    const WIDE: usize = 160;
    const LINES: usize = 55;
    let show = |v: &Value| v.show().replace(['\t', '\n', '\r'], " ");
    let widths: Vec<usize> = d.columns.iter().enumerate().map(|(i, c)| order.iter().map(|&r| show(&d.rows[r][i]).chars().count()).chain([c.name.chars().count()]).max().unwrap_or(1).clamp(1, 60)).collect();
    let mut sets: Vec<Vec<usize>> = vec![vec![]];
    let mut used = 0;
    for (i, w) in widths.iter().enumerate() {
        if used + w > WIDE && !sets[sets.len() - 1].is_empty() { sets.push(vec![]); used = 0; }
        sets.last_mut().unwrap().push(i);
        used += w + 2;
    }
    let cell = |s: &str, i: usize| {
        let w = widths[i];
        let s = if s.chars().count() > w { s.chars().take(w - 1).chain(['>']).collect() } else { s.to_string() };
        if d.columns[i].numeric() { format!("{s:>w$}") } else { format!("{s:<w$}") }
    };
    let mut pages = vec![];
    for block in if order.is_empty() { vec![order] } else { order.chunks(LINES).collect() } {
        for set in &sets {
            let line = |f: &dyn Fn(usize) -> String| set.iter().map(|&i| f(i)).collect::<Vec<_>>().join("  ").trim_end().to_string();
            let mut p = vec![line(&|i| cell(&d.columns[i].name, i)), line(&|i| "-".repeat(widths[i]))];
            p.extend(block.iter().map(|&r| line(&|i| cell(&show(&d.rows[r][i]), i))));
            pages.push(p.join("\n"));
        }
    }
    pages
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::database::Column;
    fn sample() -> Rows {
        Rows { columns: vec![Column::test("ID", 497), Column::test("NAME", 449), Column::test("ID", 485)], complete: true,
            rows: vec![vec![Value::Number("1".into()), Value::Text("a,\"b\"\tc".into()), Value::Null], vec![Value::Number("2".into()), Value::Text("é".into()), Value::Number("0.10".into())]] }
    }
    #[test]
    fn text_formats() {
        let d = sample();
        assert_eq!(tabbed(&d, &[1, 0], true), "ID\tNAME\tID\n2\té\t0.10\n1\ta,\"b\" c\t");
        assert_eq!(csv(&d, &[0, 1]), "ID,NAME,ID\r\n1,\"a,\"\"b\"\"\tc\",\r\n2,é,0.10\r\n");
        let j: serde_json::Value = serde_json::from_str(&json(&d, &[0, 1])).unwrap();
        assert_eq!((j[0]["ID"].as_i64(), j[0]["ID_2"].is_null(), j[1]["ID_2"].as_f64(), j[0]["NAME"].as_str()), (Some(1), true, Some(0.1), Some("a,\"b\"\tc")));
        assert_eq!(json(&d, &[]), "[]\n");
    }
    #[test]
    fn text_cannot_become_a_formula() {
        for s in ["=1+1", "@SUM(1)", "+1+1", "-2+3", "=cmd|' /C calc'!A0", " =1", "\t=1", "\n@a", "\"=1+1\"", "＝1", "-A1", "-inf"] { assert_eq!(inert(s), format!("'{s}")); }
        for s in ["", "a=b", "-5", "+15551234", "-1.5E3 ", "-", "---", "a@b.example", "'=1", "é", "2026-12-28"] { assert_eq!(inert(s), s); }
        let mut d = sample();
        d.columns[0] = Column::test("=ID", 497);
        d.rows = vec![vec![Value::Number("-1".into()), Value::Text("=HYPERLINK(\"x\",\"y\")".into()), Value::Bad]];
        assert_eq!(csv(&d, &[0]), "'=ID,NAME,ID\r\n-1,\"'=HYPERLINK(\"\"x\"\",\"\"y\"\")\",++++\r\n");
        assert_eq!(tabbed(&d, &[0], true), "'=ID\tNAME\tID\n-1\t'=HYPERLINK(\"x\",\"y\")\t++++");
        // JSON isn't opened as a sheet, so it stays exact.
        assert!(json(&d, &[0]).contains(r#""NAME": "=HYPERLINK"#));
    }
    #[test]
    fn reports_split_wide_results() {
        let mut d = sample();
        d.rows[0][1] = Value::Text("x".repeat(200));
        let p = report(&d, &[0, 1]);
        assert_eq!(p.len(), 1);
        assert!(p[0].lines().nth(2).unwrap().contains(&format!("{}>", "x".repeat(59))));
        d.columns = (0..60).map(|i| Column::test(&format!("COLUMN_{i:03}"), 497)).collect();
        d.rows = vec![vec![Value::Null; 60]; 56];
        let p = report(&d, &(0..56).collect::<Vec<_>>());
        assert_eq!(p.len(), 10);
        assert!(p.iter().all(|p| p.lines().next().unwrap().len() <= 160));
    }
}
