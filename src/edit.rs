//! Building SQL from values people type: filling in placeholders, and
//! changing one cell of a result.
use crate::host::database::{Column, Value};
use crate::sql::{self, Token};
use std::ops::Range;

/// A string literal.
pub fn quoted(s: &str) -> String { format!("'{}'", s.replace('\'', "''")) }
/// A name as SQL needs it: in quotes unless it's an ordinary one.
pub fn ident(s: &str) -> String {
    let plain = s.starts_with(|c: char| c.is_ascii_uppercase()) && s.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') && !sql::keyword(s);
    if plain { s.into() } else { format!("\"{}\"", s.replace('"', "\"\"")) }
}
/// Digits with an optional sign, point and exponent, and nothing else.
fn number(s: &str) -> Option<String> {
    let t = s.trim();
    let (sign, body) = match t.strip_prefix('-') { Some(b) => ("-", b), None => ("", t.strip_prefix('+').unwrap_or(t)) };
    let (m, e) = body.split_once(['e', 'E']).map_or((body, None), |(m, e)| (m, Some(e)));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let (a, b) = m.split_once('.').unwrap_or((m, ""));
    let ok = digits(a) && digits(b) && !(a.is_empty() && b.is_empty()) && e.is_none_or(|e| { let e = e.strip_prefix(['+', '-']).unwrap_or(e); !e.is_empty() && digits(e) });
    ok.then(|| format!("{sign}{body}"))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind { #[default] Text, Number, Null }
pub fn literal(kind: Kind, s: &str) -> Result<String, String> {
    match kind {
        Kind::Text => Ok(quoted(s)), Kind::Null => Ok("NULL".into()),
        // Parentheses keep a minus sign from joining another into a comment.
        Kind::Number => number(s).map(|n| if n.starts_with('-') { format!("({n})") } else { n }).ok_or_else(|| if s.trim().is_empty() { "Type a number".into() } else { format!("\"{}\" isn't a number", s.trim()) }),
    }
}

/// Placeholders, `:name` or `?`, with the name to ask for. Text, comments and
/// the bodies of routines are left alone.
pub fn blanks(s: &str) -> Vec<(String, Range<usize>)> {
    let t = sql::tokens(s);
    if matches!(sql::verb(s).as_str(), "CREATE" | "BEGIN" | "DECLARE" | "ALTER") || t.iter().any(|x| x.0 == Token::Word && s[x.1.clone()].eq_ignore_ascii_case("BEGIN")) { return vec![]; }
    let mut out = vec![];
    let mut marks = 0;
    for (i, (k, r)) in t.iter().enumerate() {
        if *k != Token::Symbol { continue; }
        match (&s[r.clone()], t.get(i + 1)) {
            ("?", _) => { marks += 1; out.push((format!("Value {marks}"), r.clone())); }
            (":", Some((Token::Word, n))) => out.push((s[n.clone()].to_string(), r.start..n.end)),
            _ => {}
        }
    }
    out
}
/// Put literals in place of placeholders. `value` gives the literal for a name.
pub fn fill(s: &str, value: impl Fn(&str) -> String) -> String {
    let mut out = String::new();
    let mut last = 0;
    let apart = |c: Option<char>| c.is_some_and(|c| !c.is_whitespace() && !"(),=<>".contains(c));
    for (name, r) in blanks(s) {
        out.push_str(&s[last..r.start]);
        // A space keeps the value from running into what's beside it.
        if apart(s[..r.start].chars().next_back()) { out.push(' '); }
        out.push_str(&value(&name));
        if apart(s[r.end..].chars().next()) { out.push(' '); }
        last = r.end;
    }
    out + &s[last..]
}

/// The table, as written, when a query simply lists columns of one table.
/// Anything cleverer might show values that aren't the table's own.
pub fn table(s: &str) -> Option<String> {
    let t: Vec<(Token, &str)> = sql::tokens(s).into_iter().filter(|t| !matches!(t.0, Token::Space | Token::Comment)).map(|(k, r)| (k, &s[r])).collect();
    let up = |i: usize| t.get(i).map(|t| t.1.to_ascii_uppercase()).unwrap_or_default();
    let name = |i: usize| t.get(i).is_some_and(|t| t.0 == Token::Quoted || t.0 == Token::Word && !sql::keyword(t.1));
    if up(0) != "SELECT" { return None; }
    let mut i = 1;
    loop {
        // One column: * or name, perhaps qualified.
        while name(i) && matches!(up(i + 1).as_str(), "." | "/") { i += 2; }
        if !(name(i) || up(i) == "*") { return None; }
        i += 1;
        match up(i).as_str() { "," => i += 1, "FROM" => break, _ => return None }
    }
    i += 1;
    if !name(i) { return None; }
    let mut table = t[i].1.to_string();
    i += 1;
    if matches!(up(i).as_str(), "." | "/") { if !name(i + 1) { return None; } table = format!("{table}{}{}", t[i].1, t[i + 1].1); i += 2; }
    if up(i) == "AS" { i += 1; }
    if name(i) { i += 1; }
    let rest = i == t.len() || matches!(up(i).as_str(), "WHERE" | "ORDER" | "FETCH" | "LIMIT" | "OFFSET" | "FOR" | "WITH" | "OPTIMIZE");
    let joined = t[i..].iter().any(|t| t.0 == Token::Word && matches!(t.1.to_ascii_uppercase().as_str(), "UNION" | "EXCEPT" | "INTERSECT" | "GROUP" | "HAVING"));
    (rest && !joined).then_some(table)
}

/// Whether values of this type can be typed in.
pub fn can_edit(c: &Column) -> bool { matches!(c.type_name(), "DATE" | "TIME" | "TIMESTAMP" | "VARCHAR" | "CHAR" | "VARGRAPHIC" | "GRAPHIC" | "BOOLEAN") || c.numeric() }

/// Check what was typed for a column and make it a value.
pub fn typed(c: &Column, s: &str) -> Result<Value, String> {
    if !c.numeric() { return Ok(if c.type_name() == "BOOLEAN" { match s.trim().to_ascii_lowercase().as_str() { "true" => Value::Text("true".into()), "false" => Value::Text("false".into()), _ => return Err("Type true or false".into()) } } else { Value::Text(s.into()) }); }
    let mut n = number(s).ok_or_else(|| if s.trim().is_empty() { "Type a number".to_string() } else { format!("\"{}\" isn't a number", s.trim()) })?;
    if matches!(c.type_name(), "DECIMAL" | "NUMERIC") && !n.contains(['e', 'E']) {
        let (scale, have) = (c.scale as usize, n.split_once('.').map_or(0, |p| p.1.len()));
        if have > scale { return Err(if scale == 0 { "This column holds whole numbers".into() } else { format!("This column holds {scale} decimal places") }); }
        if scale > 0 { if !n.contains('.') { n.push('.'); } n.push_str(&"0".repeat(scale - have)); }
    }
    Ok(Value::Number(n))
}

/// The statements that change one cell: a count that must come to 1, then the
/// update. The row is found by the values it had when it was read, so a row
/// someone else has changed since is left alone.
pub fn change(table: &str, columns: &[Column], row: &[Value], at: usize, new: &Value) -> Result<(String, String), String> {
    let value = |v: &Value| match v { Value::Null => Some("NULL".to_string()), Value::Number(n) => literal(Kind::Number, n).ok(), Value::Text(s) => Some(quoted(s)), _ => None };
    let set = value(new).ok_or("This kind of value can't be changed here")?;
    let tests: Vec<String> = columns.iter().zip(row).filter(|(c, _)| can_edit(c) && !matches!(c.type_name(), "REAL" | "DOUBLE")).filter_map(|(c, v)| {
        let n = ident(&c.name);
        if *v == Value::Null { Some(format!("{n} IS NULL")) } else { value(v).map(|v| format!("{n} = {v}")) }
    }).collect();
    if tests.is_empty() { return Err("Nothing in this row can tell it from the others".into()); }
    let found = tests.join("\n  AND ");
    let col = columns.get(at).ok_or("That column isn't in the result")?;
    Ok((format!("SELECT COUNT(*) FROM {table}\nWHERE {found}"), format!("UPDATE {table}\nSET {} = {set}\nWHERE {found}", ident(&col.name))))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn placeholders() {
        let names = |s: &str| blanks(s).into_iter().map(|b| b.0).collect::<Vec<_>>().join(",");
        assert_eq!(names("select * from a where b = :cust and c > ? and d = ':no' -- :no ?\n and e = :cust"), "cust,Value 1,cust");
        assert_eq!(names("create procedure p() begin set a = :b; end"), "");
        let put = |s: &str, v: &str| fill(s, |_| v.to_string());
        assert_eq!(put("a = :b and c in (?,?)", "1"), "a = 1 and c in (1,1)");
        assert_eq!((put("a like:b", "'x'"), put("'a':b'c'", "'x'"), put("a-:b", "(-1)")), ("a like 'x'".into(), "'a' 'x' 'c'".into(), "a- (-1)".into()));
        // Nothing typed can become SQL.
        assert_eq!(literal(Kind::Text, "x' OR '1'='1").unwrap(), "'x'' OR ''1''=''1'");
        for bad in ["1 or 1=1", "", "-", ".", "1e", "0x1", "1;", "NaN", "--1"] { assert!(literal(Kind::Number, bad).is_err(), "{bad}"); }
        for (a, b) in [(" 12 ", "12"), ("-1.50", "(-1.50)"), ("+.5", ".5"), ("2E-3", "2E-3")] { assert_eq!(literal(Kind::Number, a).unwrap(), b); }
    }
    #[test]
    fn only_plain_queries_can_be_edited() {
        for (s, t) in [("select * from lib.orders where a = 1 order by b", "lib.orders"), ("select o.a, \"b c\" from \"Lib\"/orders as o fetch first 5 rows only", "\"Lib\"/orders"), ("select o.* from orders o -- x", "orders")] { assert_eq!(table(s).as_deref(), Some(t), "{s}"); }
        for s in ["select a, b+1 from t", "select a as b from t", "select a b from t", "select count(*) from t", "select distinct a from t", "select * from a, b", "select * from a join b on 1=1", "select * from a left join b on 1=1", "select a from t group by a", "select a from t where b=1 union select a from u", "with x as (select 1 from t) select * from x", "select * from (select * from t) x", "select * from table(f()) x", "values 1", "select * from"] { assert_eq!(table(s), None, "{s}"); }
    }
    #[test]
    fn one_cell_changes() {
        let mut amount = Column::test("AMOUNT", 485);
        (amount.precision, amount.scale) = (9, 2);
        let cols = [Column::test("ID", 496), Column::test("Mixed", 449), amount.clone(), Column::test("RATE", 481), Column::test("DOC", 965)];
        let row = [Value::Number("7".into()), Value::Null, Value::Number("-1.50".into()), Value::Number("0.1".into()), Value::Text("long".into())];
        let (n, u) = change("a.t", &cols, &row, 1, &Value::Text("it's".into())).unwrap();
        assert_eq!(u, "UPDATE a.t\nSET \"Mixed\" = 'it''s'\nWHERE ID = 7\n  AND \"Mixed\" IS NULL\n  AND AMOUNT = (-1.50)");
        assert_eq!(n, "SELECT COUNT(*) FROM a.t\nWHERE ID = 7\n  AND \"Mixed\" IS NULL\n  AND AMOUNT = (-1.50)");
        assert_eq!((typed(&amount, "5").unwrap(), typed(&amount, "5.1").unwrap()), (Value::Number("5.00".into()), Value::Number("5.10".into())));
        assert!(typed(&amount, "5.123").is_err() && typed(&amount, "x").is_err() && !can_edit(&cols[4]));
        assert!(change("t", &cols[4..], &row[4..], 0, &Value::Null).is_err());
        assert_eq!((ident("A_1"), ident("a"), ident("ORDER"), ident("A\"B")), ("A_1".into(), "\"a\"".into(), "\"ORDER\"".into(), "\"A\"\"B\"".into()));
    }
}
