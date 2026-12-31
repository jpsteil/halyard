//! SQL text handling: tokens, statement splitting, formatting, paging and risk.
use crate::host::database::Kind;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token { Space, Comment, Text, Quoted, Number, Word, Symbol }

const KEYWORDS: &str = " ADD ALL ALTER AND ANY AS ASC BEGIN BETWEEN BY CALL CASE CAST CHECK COLUMN COMMENT COMMIT CONSTRAINT CREATE CROSS CURRENT CURSOR DATE DAY DAYS DECLARE DEFAULT DELETE DESC DESCRIBE DISTINCT DO DROP ELSE ELSEIF END ESCAPE EXCEPT EXCEPTION EXEC EXECUTE EXISTS EXIT FETCH FINAL FIRST FOR FOREIGN FROM FULL FUNCTION GLOBAL GRANT GROUP HANDLER HAVING IF IN INDEX INNER INSERT INTERSECT INTO IS ISOLATION JOIN KEY LABEL LANGUAGE LAST LATERAL LEFT LIKE LIMIT LOOP MATCHED MERGE MONTH MONTHS NEXT NOT NULL NULLS OF OFFSET ON ONLY OPTIMIZE OR ORDER OUTER OVER PARTITION PRIMARY PROCEDURE QUALIFY REFERENCES RENAME REPLACE RETURN RETURNS REVOKE RIGHT ROLLBACK ROW ROWS SAVEPOINT SCHEMA SELECT SET SPECIFIC SQL TABLE TEMPORARY THEN TIME TIMESTAMP TO TRIGGER TRUNCATE UNION UNIQUE UPDATE USING VALUES VIEW WHEN WHERE WHILE WITH YEAR YEARS ";
pub fn keyword(w: &str) -> bool { !w.contains(' ') && KEYWORDS.contains(&format!(" {} ", w.to_ascii_uppercase())) }

fn word_char(c: char) -> bool { c.is_alphanumeric() || matches!(c, '_' | '#' | '@' | '$') }

/// Every byte of `s`, cut into tokens.
pub fn tokens(s: &str) -> Vec<(Token, Range<usize>)> {
    let mut out = vec![];
    let mut at = 0;
    while let Some(c) = s[at..].chars().next() {
        let rest = &s[at..];
        let run = |ok: &dyn Fn(char) -> bool| rest.find(|c| !ok(c)).unwrap_or(rest.len());
        let (kind, len) = if c.is_whitespace() { (Token::Space, run(&char::is_whitespace)) }
            else if rest.starts_with("--") { (Token::Comment, rest.find('\n').unwrap_or(rest.len())) }
            else if rest.starts_with("/*") { (Token::Comment, block_comment(rest)) }
            else if c == '\'' || c == '"' {
                // A doubled quote reads as two adjacent strings, which is harmless here.
                (if c == '"' { Token::Quoted } else { Token::Text }, rest[1..].find(c).map_or(rest.len(), |n| n + 2))
            }
            else if c.is_ascii_digit() { (Token::Number, run(&|c| c.is_alphanumeric() || c == '.')) }
            else if word_char(c) { (Token::Word, run(&word_char)) }
            else { (Token::Symbol, c.len_utf8()) };
        out.push((kind, at..at + len));
        at += len;
    }
    out
}
/// Comments nest in Db2.
fn block_comment(s: &str) -> usize {
    let (mut depth, mut at) = (0, 0);
    while at < s.len() {
        if s[at..].starts_with("/*") { depth += 1; at += 2; }
        else if s[at..].starts_with("*/") { depth -= 1; at += 2; if depth == 0 { return at; } }
        else { at += s[at..].chars().next().map_or(1, char::len_utf8); }
    }
    s.len()
}
fn solid(s: &str) -> Vec<(Token, Range<usize>)> { tokens(s).into_iter().filter(|t| !matches!(t.0, Token::Space | Token::Comment)).collect() }

/// Ranges of the statements in a script, without their semicolons. Semicolons
/// inside strings, comments and BEGIN ... END bodies don't split.
pub fn statements(s: &str) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = vec![];
    let toks = solid(s);
    let word = |i: usize| toks.get(i).filter(|t| t.0 == Token::Word).map(|t| s[t.1.clone()].to_ascii_uppercase()).unwrap_or_default();
    let (mut depth, mut start, mut end) = (0usize, None, 0);
    for (i, (_, r)) in toks.iter().enumerate() {
        match word(i).as_str() {
            "BEGIN" | "CASE" if i == 0 || word(i - 1) != "END" => depth += 1,
            "END" if !matches!(word(i + 1).as_str(), "IF" | "FOR" | "WHILE" | "REPEAT" | "LOOP") => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 && &s[r.clone()] == ";" { if let Some(a) = start.take() { out.push(a..end); } continue; }
        start.get_or_insert(r.start);
        end = r.end;
    }
    if let Some(a) = start { out.push(a..end); }
    out
}
/// The statement under a byte position, or the one just before it.
pub fn at_cursor(s: &str, at: usize) -> Option<Range<usize>> {
    // The text may have been replaced since the cursor was placed.
    let at = s.floor_char_boundary(at);
    let v = statements(s);
    let inside = v.iter().find(|r| r.start <= at && at <= r.end);
    // On the line where a statement ended, just past its semicolon, that one is meant.
    let before = v.iter().rev().find(|r| r.end <= at && !s[r.end..at].contains('\n'));
    let same_line = |r: &&Range<usize>| { let line = s[..at].rfind('\n').map_or(0, |n| n + 1); r.start >= line && !s[at.min(r.start)..r.start].contains('\n') };
    inside.or(before).or_else(|| v.iter().find(same_line)).or_else(|| v.iter().rev().find(|r| r.end <= at)).or(v.first()).cloned()
}

/// First keyword, ignoring comments and opening parentheses.
pub fn verb(s: &str) -> String {
    solid(s).iter().find(|t| &s[t.1.clone()] != "(").filter(|t| t.0 == Token::Word).map(|t| s[t.1.clone()].to_ascii_uppercase()).unwrap_or_default()
}
pub fn kind(s: &str) -> Kind { match verb(s).as_str() { "SELECT" | "WITH" | "VALUES" => Kind::Query, "CALL" => Kind::Call, _ => Kind::Other } }

/// Whether a statement may leave something behind in its connection that others rely on, such as
/// an option or a table in QTEMP. What isn't known to leave nothing counts.
pub fn stays(s: &str) -> bool {
    !matches!(verb(s).as_str(), "" | "SELECT" | "WITH" | "VALUES" | "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "TRUNCATE" | "CREATE" | "ALTER" | "DROP" | "COMMENT" | "LABEL" | "GRANT" | "REVOKE" | "COMMIT" | "ROLLBACK")
        || solid(s).iter().any(|t| s[t.1.clone()].trim_matches('"').eq_ignore_ascii_case("QTEMP"))
}

/// `Some(true)` for COMMIT and `Some(false)` for ROLLBACK, but not for
/// ROLLBACK TO SAVEPOINT, which leaves the transaction open.
pub fn ending(s: &str) -> Option<bool> {
    let t = solid(s);
    let mut w = t.iter().map(|t| s[t.1.clone()].to_ascii_uppercase()).skip_while(|w| w == "(");
    let commit = match w.next()?.as_str() { "COMMIT" => true, "ROLLBACK" => false, _ => return None };
    w.all(|w| matches!(w.as_str(), "WORK" | "HOLD" | ";")).then_some(commit)
}
/// Whether a statement can leave changes waiting for a COMMIT. System commands
/// run outside the transaction, so they don't count.
pub fn may_change(s: &str) -> bool {
    let t = solid(s);
    let text = |i: usize| t.get(i).map_or("", |t| &s[t.1.clone()]);
    let is = |i: usize, w: &str| text(i).eq_ignore_ascii_case(w);
    match verb(s).as_str() {
        "" | "SET" | "DECLARE" | "SAVEPOINT" | "RELEASE" | "COMMIT" | "ROLLBACK" | "CONNECT" | "DISCONNECT" => false,
        "SELECT" | "WITH" | "VALUES" => (0..t.len()).any(|i| ["FINAL", "NEW", "OLD"].iter().any(|w| is(i, w)) && is(i + 1, "TABLE") && text(i + 2) == "("),
        "CALL" => !(0..t.len()).any(|i| text(i).trim_matches('"').eq_ignore_ascii_case("QCMDEXC")),
        _ => true,
    }
}
/// Whether this is one query that can't change anything, as far as can be told
/// from its words. A function Halyard doesn't know might do anything.
pub fn only_reads(s: &str) -> bool {
    const KNOWN: &str = " IN AS AND OR NOT ON OVER WHERE WHEN THEN ELSE FROM SELECT VALUES UNION ALL EXCEPT INTERSECT EXISTS ANY SOME BY TABLE LATERAL JOIN HAVING BETWEEN LIKE USING CASE DISTINCT WITH GROUP SETS ROLLUP CUBE \
CHAR VARCHAR GRAPHIC VARGRAPHIC DECIMAL DEC NUMERIC INTEGER INT BIGINT SMALLINT DOUBLE FLOAT REAL DATE TIME TIMESTAMP BINARY VARBINARY CLOB CAST DIGITS HEX COUNT SUM AVG MIN MAX STDDEV VARIANCE LISTAGG ROW_NUMBER RANK DENSE_RANK LAG LEAD FIRST_VALUE LAST_VALUE NTILE \
COALESCE IFNULL NULLIF VALUE TRIM LTRIM RTRIM STRIP SUBSTR SUBSTRING LEFT RIGHT LENGTH UPPER LOWER UCASE LCASE REPLACE TRANSLATE LOCATE POSITION POSSTR CONCAT REPEAT SPACE LPAD RPAD REGEXP_LIKE REGEXP_SUBSTR REGEXP_REPLACE REGEXP_COUNT REGEXP_INSTR \
ABS MOD ROUND TRUNCATE TRUNC CEIL CEILING FLOOR POWER SQRT SIGN DAY DAYS MONTH YEAR HOUR MINUTE SECOND DAYOFWEEK DAYOFYEAR WEEK QUARTER ADD_MONTHS LAST_DAY MONTHS_BETWEEN TIMESTAMPDIFF VARCHAR_FORMAT TO_CHAR TO_DATE TIMESTAMP_FORMAT EXTRACT RRN RID DECODE GREATEST LEAST ";
    const SYSTEM: [&str; 9] = ["OBJECT_STATISTICS", "SPOOLED_FILE_INFO", "SPOOLED_FILE_DATA", "JOBLOG_INFO", "ACTIVE_JOB_INFO", "JOB_INFO", "IFS_OBJECT_STATISTICS", "SPLIT", "PROGRAM_EXPORT_IMPORT_INFO"];
    let t = solid(s);
    let text = |i: usize| s[t[i].1.clone()].to_ascii_uppercase();
    if statements(s).len() != 1 || kind(s) != Kind::Query || may_change(s) { return false; }
    (0..t.len()).all(|i| {
        // The next number of a sequence is used up by asking for it.
        if matches!(text(i).as_str(), "NEXT" | "NEXTVAL") { return false; }
        if i == 0 || text(i) != "(" { return true; }
        match t[i - 1].0 {
            Token::Symbol | Token::Number => true,
            Token::Word if i > 2 && matches!(text(i - 2).as_str(), "." | "/") => matches!(text(i - 3).as_str(), "QSYS2" | "SYSTOOLS") && SYSTEM.contains(&text(i - 1).as_str()),
            Token::Word => KNOWN.contains(&format!(" {} ", text(i - 1))),
            _ => false,
        }
    })
}
/// Whether a failure can leave part of the work done.
pub fn many_steps(s: &str) -> bool { may_change(s) && (verb(s) == "CALL" || solid(s).iter().any(|t| s[t.1.clone()].eq_ignore_ascii_case("BEGIN")) && !matches!(verb(s).as_str(), "CREATE" | "ALTER")) }

/// Uppercase words outside parentheses, with their positions.
fn top(s: &str) -> Vec<(String, usize)> {
    let mut depth = 0i32;
    let mut out = vec![];
    for (k, r) in solid(s) {
        match &s[r.clone()] { "(" => depth += 1, ")" => depth -= 1, w if depth == 0 && k == Token::Word => out.push((w.to_ascii_uppercase(), r.start)), _ => {} }
    }
    out
}
/// Whether paging can be added at the end of this query.
fn open_ended(s: &str) -> bool {
    let w = top(s);
    matches!(verb(s).as_str(), "SELECT" | "WITH") && !w.iter().enumerate().any(|(i, (x, _))| match x.as_str() {
        "FETCH" | "LIMIT" | "OFFSET" | "FOR" | "OPTIMIZE" => true,
        "WITH" => i > 0,
        _ => false,
    })
}
/// The query limited to one page, or `None` if it must run as written.
pub fn page(s: &str, skip: usize, rows: usize) -> Option<String> {
    open_ended(s).then(|| if skip == 0 { format!("{s}\nFETCH FIRST {rows} ROWS ONLY") } else { format!("{s}\nOFFSET {skip} ROWS FETCH FIRST {rows} ROWS ONLY") })
}
/// A query for the number of rows this one returns.
pub fn count(s: &str) -> Option<String> {
    // Common table expressions have to stay outside the nested query.
    let at = if verb(s) == "WITH" { top(s).iter().find(|w| w.0 == "SELECT")?.1 } else { 0 };
    (kind(s) == Kind::Query).then(|| format!("{}SELECT COUNT(*) FROM (\n{}\n) AS T", &s[..at], &s[at..]))
}

/// A table named in FROM or JOIN: schema, if given, and name.
pub type Table = (Option<String>, String);
pub fn tables(s: &str) -> Vec<Table> {
    let t = solid(s);
    let text = |i: usize| t.get(i).map_or("", |t| &s[t.1.clone()]);
    let named = |i: usize| t.get(i).is_some_and(|t| matches!(t.0, Token::Word | Token::Quoted)) && !matches!(text(i).to_ascii_uppercase().as_str(), "TABLE" | "LATERAL" | "SELECT" | "FINAL");
    let clean = |w: &str| if w.starts_with('"') { w.trim_matches('"').to_string() } else { w.to_uppercase() };
    let mut out: Vec<Table> = vec![];
    let mut i = 0;
    let mut listing = false;
    let mut depth = 0i32;
    let mut from = 0i32;
    while i < t.len() {
        let w = text(i).to_ascii_uppercase();
        match w.as_str() {
            "(" => depth += 1, ")" => { depth -= 1; if depth < from { listing = false; } }
            "WHERE" | "GROUP" | "ORDER" | "HAVING" | "ON" | "SET" | "UNION" | "FETCH" | "SELECT" => listing = false,
            _ => {}
        }
        let starts = matches!(w.as_str(), "FROM" | "JOIN" | "UPDATE" | "INTO") || (w == "," && listing && depth == from);
        if w == "FROM" { (listing, from) = (true, depth); }
        if starts && named(i + 1) {
            let v = if matches!(text(i + 2), "." | "/") && named(i + 3) { i += 2; (Some(clean(text(i - 1))), clean(text(i + 1))) } else { (None, clean(text(i + 1))) };
            if !out.contains(&v) { out.push(v); }
            i += 1;
        }
        i += 1;
    }
    out
}

/// Why a statement deserves a second look before it runs.
pub fn risk(s: &str, production: bool) -> Option<&'static str> { risk_in(s, production, 0) }

const OBJECTS: [&str; 21] = ["ALIAS", "COLLECTION", "DISTINCT", "FUNCTION", "INDEX", "MASK", "PACKAGE", "PERMISSION", "PROCEDURE", "PROGRAM", "ROUTINE", "SCHEMA", "SEQUENCE", "SPECIFIC", "SYNONYM", "TABLE", "TRIGGER", "TYPE", "VARIABLE", "VIEW", "XSROBJECT"];
const UNSEEN_SQL: &str = "builds SQL as it runs, so Halyard can't check it";
const UNSEEN_COMMAND: &str = "runs a system command that Halyard can't check";

/// Looks through the whole statement, since blocks, subqueries and system
/// commands can hold a change that its first word doesn't show.
fn risk_in(s: &str, production: bool, deep: u8) -> Option<&'static str> {
    let t = solid(s);
    let text = |i: usize| t.get(i).map_or("", |t| &s[t.1.clone()]);
    let word = |i: usize| t.get(i).filter(|t| t.0 == Token::Word).map(|t| s[t.1.clone()].to_ascii_uppercase()).unwrap_or_default();
    let first = (0..t.len()).find(|&i| text(i) != "(")?;
    // Creating or altering a routine doesn't run what's inside it.
    let object = first + if word(first + 1) == "OR" { 3 } else { 1 };
    if matches!(word(first).as_str(), "CREATE" | "ALTER") && matches!(word(object).as_str(), "PROCEDURE" | "FUNCTION" | "TRIGGER" | "SPECIFIC") {
        return (production && word(first) == "ALTER").then_some("changes the structure of an object");
    }
    // Whether a word follows in the same statement, outside any parentheses.
    let has = |from: usize, w: &str| {
        let mut depth = 0i32;
        for i in from..t.len() {
            match text(i) { "(" => depth += 1, ")" if depth == 0 => return false, ")" => depth -= 1, ";" if depth == 0 => return false, _ if depth == 0 && word(i) == w => return true, _ => {} }
        }
        false
    };
    let mut milder = None;
    for i in first..t.len() {
        let before = if i > first { text(i - 1).to_ascii_uppercase() } else { String::new() };
        // A column or alias that happens to have such a name.
        if matches!(before.as_str(), "." | "/" | "AS") && !text(i).trim_matches('"').eq_ignore_ascii_case("QCMDEXC") { continue; }
        let next = word(i + 1);
        let object = OBJECTS.contains(&next.as_str());
        let (always, sometimes) = match word(i).as_str() {
            "DELETE" if i == first || (next == "FROM" && !matches!(before.as_str(), "SELECT" | ",")) => ((!has(i + 1, "WHERE")).then_some("deletes every row in the table"), Some("deletes rows")),
            "UPDATE" if i == first || (!matches!(before.as_str(), "FOR" | "ON" | "KEEP") && !matches!(next.as_str(), "SET" | "OF" | "ON" | "FROM") && has(i + 1, "SET")) => ((!has(i + 1, "WHERE")).then_some("updates every row in the table"), Some("changes rows")),
            "TRUNCATE" if i == first || (text(i + 1) != "(" && (next == "TABLE" || matches!(before.as_str(), ";" | "THEN" | "ELSE" | "DO" | "BEGIN" | "ATOMIC" | "LOOP" | "REPEAT"))) => (Some("empties the table"), None),
            "REPLACE" if before == "ON" && next == "DELETE" && word(i + 2) == "ROWS" => (Some("empties the table if it exists"), None),
            "DROP" if i == first || object => (Some("removes the object for good"), None),
            "MERGE" if i == first || next == "INTO" => (None, Some("changes rows")),
            "ALTER" if i == first || object => (None, Some("changes the structure of an object")),
            "EXECUTE" if next == "IMMEDIATE" => match literal(s, &t, i + 2) { Some((q, true)) if deep < 4 => (risk_in(&q, production, deep + 1), None), _ => (Some(UNSEEN_SQL), None) },
            "PREPARE" if word(i + 2) == "FROM" => match literal(s, &t, i + 3) { Some((q, true)) if deep < 4 => (risk_in(&q, production, deep + 1), None), _ => (Some(UNSEEN_SQL), None) },
            _ if text(i).trim_matches('"').eq_ignore_ascii_case("QCMDEXC") && text(i + 1) == "(" => {
                // The command may be given by name: COMMAND => '...'.
                let at = if text(i + 3) == "=" && text(i + 4) == ">" { i + 5 } else { i + 2 };
                match literal(s, &t, at) { Some((c, whole)) => (command_risk(&c, whole, production, deep), production.then_some("runs a system command").filter(|_| !harmless(&c))), None => (Some(UNSEEN_COMMAND), None) }
            }
            _ => (None, None),
        };
        if always.is_some() { return always; }
        if production { milder = milder.or(sometimes); }
    }
    milder
}
/// The string at a token, and whether it's the whole value rather than a piece of one.
fn literal(s: &str, t: &[(Token, Range<usize>)], mut i: usize) -> Option<(String, bool)> {
    let mut raw = String::new();
    let mut end = None;
    // A doubled quote was read as two strings side by side.
    while let Some((Token::Text, r)) = t.get(i) {
        if end.is_some_and(|e| e != r.start) { break; }
        raw.push_str(&s[r.clone()]);
        end = Some(r.end);
        i += 1;
    }
    end?;
    let q = raw.strip_prefix('\'')?;
    let whole = t.get(i).is_none_or(|t| matches!(&s[t.1.clone()], ")" | "," | ";"));
    Some((q.strip_suffix('\'').unwrap_or(q).replace("''", "'"), whole))
}
/// The name of a CL command, without its library.
fn command_name(c: &str) -> String {
    let w = c.trim_start_matches(|c: char| c.is_whitespace() || c == '?').split(|c: char| c.is_whitespace() || c == '(').next().unwrap_or_default();
    w.rsplit('/').next().unwrap_or_default().to_ascii_uppercase()
}
fn harmless(c: &str) -> bool {
    let n = command_name(c);
    ["DSP", "WRK", "PRT", "RTV", "CHK", "OVR"].iter().any(|p| n.starts_with(p)) || matches!(n.as_str(), "ADDLIBLE" | "RMVLIBLE" | "CHGLIBL" | "CHGCURLIB" | "DLTOVR" | "DLYJOB" | "PING")
}
fn command_risk(c: &str, whole: bool, production: bool, deep: u8) -> Option<&'static str> {
    let n = command_name(c);
    if !whole && !c.trim_start().contains(char::is_whitespace) { return Some(UNSEEN_COMMAND); }
    if harmless(c) { return None; }
    if ["DLT", "CLR", "RMV", "END", "INZ"].iter().any(|p| n.starts_with(p)) || matches!(n.as_str(), "DEL" | "ERASE" | "RD" | "RMDIR" | "PWRDWNSYS") { return Some("runs a system command that deletes or ends something"); }
    let upper = c.to_ascii_uppercase();
    match n.as_str() {
        "QSH" | "STRQSH" | "RUNSQLSTM" => Some(UNSEEN_COMMAND),
        "SBMJOB" | "RUNSQL" if !whole || deep >= 4 => Some(UNSEEN_COMMAND),
        "SBMJOB" => {
            let inner = upper.find("CMD(").map(|i| &c[i + 4..]).or_else(|| c.trim_start().split_once(char::is_whitespace).map(|x| x.1.trim_start().trim_start_matches('(')))?;
            command_risk(inner, true, production, deep + 1)
        }
        "RUNSQL" => {
            let (a, b) = (c.find('\'')?, c.rfind('\'')?);
            risk_in(&c.get(a + 1..b)?.replace("''", "'"), production, deep + 1)
        }
        _ => None,
    }
}

/// Reindent a script: keywords in capitals, one clause to a line.
pub fn format(s: &str) -> String {
    let v = statements(s);
    // Routine bodies keep their author's layout.
    let mut out = String::new();
    let mut last = 0;
    for r in &v {
        // Comments between statements are kept as they are.
        let gap = s[last..r.start].trim_start_matches(';').trim();
        if !out.is_empty() { out.push_str("\n\n"); }
        if !gap.is_empty() { out.push_str(gap); out.push('\n'); }
        let body = &s[r.clone()];
        if solid(body).iter().any(|t| body[t.1.clone()].eq_ignore_ascii_case("BEGIN")) { out.push_str(body); } else { out.push_str(&one(body)); }
        if s[r.end..].trim_start().starts_with(';') || v.len() > 1 { out.push(';'); }
        last = r.end;
    }
    let tail = s[last..].trim_start().trim_start_matches(';').trim();
    if !tail.is_empty() { if !out.is_empty() { out.push('\n'); } out.push_str(tail); }
    out
}
fn one(s: &str) -> String {
    let toks: Vec<(Token, &str)> = tokens(s).into_iter().filter(|t| t.0 != Token::Space).map(|t| (t.0, &s[t.1])).collect();
    let up = |i: usize| toks.get(i).filter(|t| t.0 == Token::Word).map(|t| t.1.to_ascii_uppercase()).unwrap_or_default();
    let spaced: Vec<bool> = { let all = tokens(s); all.iter().enumerate().filter(|(_, t)| t.0 != Token::Space).map(|(i, _)| i > 0 && all[i - 1].0 == Token::Space).collect() };
    let mut out = String::new();
    // For each open parenthesis: the indent to return to if it holds a subquery.
    let mut stack: Vec<Option<usize>> = vec![];
    let (mut indent, mut glue, mut fresh, mut between) = (0usize, true, true, false);
    let mut list = false;
    for (i, (k, t)) in toks.iter().enumerate() {
        let w = up(i);
        let prev = if i > 0 { up(i - 1) } else { String::new() };
        let query = stack.last().is_none_or(Option::is_some);
        let joiner = |w: &str| matches!(w, "LEFT" | "RIGHT" | "FULL" | "INNER" | "CROSS" | "OUTER" | "EXCEPTION");
        let clause = match w.as_str() {
            "SELECT" => i > 0 && (prev != "" || matches!(toks[i - 1].1, ")") || toks[i - 1].0 != Token::Symbol),
            "FROM" => prev != "DISTINCT" && prev != "DELETE", "WHERE" | "HAVING" | "UNION" | "EXCEPT" | "INTERSECT" | "VALUES" | "LIMIT" | "OFFSET" | "FETCH" => i > 0,
            "GROUP" | "ORDER" => up(i + 1) == "BY", "SET" => i > 0,
            "JOIN" => !joiner(&prev), "LEFT" | "RIGHT" | "FULL" | "INNER" | "CROSS" | "EXCEPTION" => up(i + 1) == "JOIN" || (up(i + 1) == "OUTER" && up(i + 2) == "JOIN"),
            _ => false,
        } && query;
        let step = query && matches!(w.as_str(), "AND" | "OR") && !(w == "AND" && between);
        if w == "BETWEEN" { between = true; } else if w == "AND" { between = false; }
        let line = |out: &mut String, n: usize| { while out.ends_with(' ') { out.pop(); } if !out.is_empty() && !out.ends_with('\n') { out.push('\n'); } out.push_str(&"  ".repeat(n)); };
        if *t == ")" {
            if let Some(Some(back)) = stack.pop() { indent = back; line(&mut out, indent); fresh = true; }
            if !fresh { while out.ends_with(' ') { out.pop(); } }
            out.push(')');
            (glue, fresh) = (false, false);
            continue;
        }
        if clause { line(&mut out, indent); fresh = true; } else if step { line(&mut out, indent + 1); fresh = true; }
        if clause || w == "SELECT" { list = matches!(w.as_str(), "SELECT" | "SET"); }
        let tight = glue || fresh || matches!(*t, "," | "." | ";") || (matches!(*t, "/" | "(") && !spaced[i]);
        if !tight { out.push(' '); }
        out.push_str(&if *k == Token::Word && keyword(t) { w.clone() } else { t.to_string() });
        fresh = false;
        glue = matches!(*t, "." | "(") || (*t == "/" && !spaced[i]);
        if *k == Token::Comment && t.starts_with("--") { out.push('\n'); out.push_str(&"  ".repeat(indent + 1)); fresh = true; }
        if *t == "(" {
            if matches!(up(i + 1).as_str(), "SELECT" | "WITH") { stack.push(Some(indent)); indent += 2; line(&mut out, indent); fresh = true; } else { stack.push(None); }
        }
        if *t == "," && query && list { line(&mut out, indent + 1); fresh = true; }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn split(s: &str) -> Vec<&str> { statements(s).into_iter().map(|r| &s[r]).collect() }

    #[test]
    fn plain_queries_only_read() {
        for q in ["SELECT * FROM A.B WHERE X IN (1, 2)", "with t as (select count(*) n from a.b) select n from t", "VALUES CURRENT DATE", "SELECT TRIM(NAME) FROM LIB.T -- DELETE(1)", "SELECT * FROM TABLE(QSYS2.OBJECT_STATISTICS('L', '*PGM')) X"] { assert!(only_reads(q), "{q}"); }
        for q in ["DELETE FROM A.B", "SELECT QSYS2.QCMDEXC('DLTLIB X') FROM SYSIBM.SYSDUMMY1", "SELECT QCMDEXC('DLTLIB X') FROM SYSIBM.SYSDUMMY1", "SELECT \"QCMDEXC\"('X') FROM A.B", "SELECT MYLIB.F(1) FROM A.B", "SELECT MYLIB.TRIM(1) FROM A.B", "SELECT F /* a */ (1) FROM A.B", "SELECT * FROM FINAL TABLE (INSERT INTO A.B VALUES(1))", "VALUES NEXT VALUE FOR A.S", "SELECT 1 FROM A.B; DELETE FROM A.B", "CALL X()", "SELECT QSYS2.HTTP_GET('http://x') FROM A.B", "SET X = 1", ""] { assert!(!only_reads(q), "{q}"); }
    }
    #[test]
    fn splitting() {
        assert_eq!(split("select ';' from a; -- x;y\n/* ;/*;*/ */ delete from b;;\n"), ["select ';' from a", "delete from b"]);
        assert_eq!(split("select 'it''s;' from a;x"), ["select 'it''s;' from a", "x"]);
        let body = "create procedure p() begin if a then set b = case when c then 1 end; end if; end";
        assert_eq!(split(&format!("{body}; select 1 from t")), [body, "select 1 from t"]);
        assert!(split(" -- nothing\n ; ").is_empty());
    }
    #[test]
    fn statement_at_cursor() {
        let s = "select 1;\nselect 2;\n\nselect 3";
        let at = |n: usize| at_cursor(s, n).map(|r| &s[r]);
        assert_eq!((at(0), at(9), at(10), at(19), at(20), at(s.len())), (Some("select 1"), Some("select 1"), Some("select 2"), Some("select 2"), Some("select 2"), Some("select 3")));
        assert_eq!(at_cursor("  ", 1), None);
        // The cursor may be left over from longer text, or fall inside a character.
        let old = "select    'é'    from    a";
        let new = format(old);
        for n in 0..=old.len() + 5 { assert_eq!(at_cursor(&new, n), Some(0..new.len())); }
        assert_eq!(at_cursor("\n\nselect 1", 0), Some(2..10));
    }
    #[test]
    fn paging_and_counting() {
        assert_eq!(page("select * from a", 0, 10).unwrap(), "select * from a\nFETCH FIRST 10 ROWS ONLY");
        assert_eq!(page("select * from (select * from b limit 3) x -- c", 20, 10).unwrap(), "select * from (select * from b limit 3) x -- c\nOFFSET 20 ROWS FETCH FIRST 10 ROWS ONLY");
        for s in ["select * from a fetch first 5 rows only", "select * from a limit 5", "select * from a with ur", "select * from a for read only", "values 1", "delete from a"] { assert_eq!(page(s, 0, 10), None, "{s}"); }
        // A column or string that merely contains the word doesn't count.
        assert!(page("select credit_limit from a where b = 'LIMIT 5'", 0, 1).is_some());
        assert_eq!(count("with a as (select 1 from t) select * from a").unwrap(), "with a as (select 1 from t) SELECT COUNT(*) FROM (\nselect * from a\n) AS T");
        assert_eq!((kind("/* x */ (select 1)"), kind("call p()"), kind("set schema x")), (Kind::Query, Kind::Call, Kind::Other));
    }
    #[test]
    fn table_names() {
        let t = |s: &str| tables(s).into_iter().map(|(a, b)| a.map_or(b.clone(), |a| format!("{a}.{b}"))).collect::<Vec<_>>().join(" ");
        assert_eq!(t("select * from lib/orders o, cust c join \"MixEd\".\"T x\" on 1=1 where a in (select b from z)"), "LIB.ORDERS CUST MixEd.T x Z");
        assert_eq!(t("select * from table(qsys2.f()) x"), "");
        assert_eq!(t("select a, b from t where substr(a from 1), c = 1"), "T");
    }
    #[test]
    fn risky_statements() {
        assert!(risk("delete from a", false).is_some() && risk("update a set b=1", false).is_some() && risk("drop table a", false).is_some());
        assert!(risk("delete from a where b=1", false).is_none() && risk("delete from a where b=1", true).is_some());
        assert!(risk("delete from a -- where b=1", false).is_some());
        assert!(risk("select 1 from a", true).is_none() && risk("insert into a values(1)", true).is_none());
    }
    #[test]
    fn transactions() {
        for (s, want) in [("commit", Some(true)), ("COMMIT WORK HOLD", Some(true)), ("/* x */ rollback -- y", Some(false)), ("rollback to savepoint a", None), ("select commit from a", None), ("", None)] { assert_eq!(ending(s), want, "{s}"); }
        for s in ["insert into a values(1)", "update a set b=1", "drop table a", "call p()", "begin delete from a; end", "select * from final table(insert into a values(1))", "truncate a", "l: begin end"] { assert!(may_change(s), "{s}"); }
        for s in ["select final from a", "with x as (select 1 from b) select * from x", "values 1", "set schema a", "declare global temporary table a (b int)", "call qsys2.qcmdexc('ADDLIBLE A')", "commit", " -- x"] { assert!(!may_change(s), "{s}"); }
        assert!(many_steps("call p()") && many_steps("begin delete from a; end") && !many_steps("update a set b=1") && !many_steps("create trigger t after insert on a begin end"));
    }
    #[test]
    fn risks_below_the_surface() {
        // Always asked about.
        for s in ["begin delete from a; end", "begin atomic if x = 1 then update a set b = (select c from d where e = 1); end if; end", "l1: begin truncate table a; end", "begin drop table a; end",
            "begin declare exit handler for sqlexception delete from a; end", "begin update a set b=1 where c=2; delete from b; end", "select * from final table(delete from a)", "select * from old table (update a set b=1) where b=1",
            "with x as (select 1 from a where b=1) delete from b", "create or replace table a (b int) on replace delete rows",
            "begin execute immediate 'delete from a'; end", "begin execute immediate 'delete from a where b=''x''' || v; end", "begin prepare s from v; end",
            "call qsys2.qcmdexc('DLTLIB PROD')", "CALL QSYS/QCMDEXC('clrpfm a/b', 0000000010.00000)", "values \"QSYS2\".\"QCMDEXC\"('QSYS/DLTF A')", "select qsys2.qcmdexc('DLTF ' || name) from t", "call qsys2.qcmdexc(command => 'ENDSBS QINTER')",
            "call qcmdexc(:c)", "call qcmdexc(x'C1')", "call qcmdexc('DL' || v)", "call qcmdexc('SBMJOB CMD(DLTF A) JOB(X)')", "call qcmdexc('SBMJOB (DLTF A)')", "call qcmdexc('RUNSQL SQL(''delete from a'') COMMIT(*NONE)')", "call qcmdexc('QSH CMD(''rm -r /x'')')"] {
            assert!(risk(s, false).is_some(), "{s}");
        }
        // Asked about only in production.
        for s in ["begin delete from a where b=1; end", "select * from final table(update a set b=1 where c=2)", "begin merge into a using b on 1=1 when matched then update set c=1; end", "begin alter table a drop column b; end", "alter trigger t disable",
            "call qcmdexc('CHGOBJOWN A *FILE B')", "begin execute immediate 'update a set b=1 where c=''d'''; end"] { assert!(risk(s, false).is_none() && risk(s, true).is_some(), "{s}"); }
        // Never.
        for s in ["create or replace procedure p() begin delete from a; end", "create trigger t after delete on a for each row begin drop table b; end", "create or replace table a (b int) on replace preserve rows", "create table a (b int references c on delete cascade)",
            "select \"DELETE\", a.update, truncate(b, 2) from a for update of c", "select delete from a", "select 'delete from a', x as update from a -- drop table b", "grant update, delete on a to b", "select replace(a, 'x', 'y') from b with rs use and keep update locks",
            "call qcmdexc('DSPFD FILE(DLTLOG) OUTPUT(*OUTFILE)')", "call qcmdexc('ADDLIBLE A')", "values qcmdexc", "call p('DLTF A')", "", "(("] { assert_eq!(risk(s, true), None, "{s}"); }
    }
    #[test]
    fn formatting() {
        assert_eq!(format("select a.x,count(*) n from lib/orders a left outer join c on a.id=c.id where x between 1 and 2 and y in (select z from q) group by a.x;"),
            "SELECT a.x,\n  COUNT(*) n\nFROM lib/orders a\nLEFT OUTER JOIN c ON a.id = c.id\nWHERE x BETWEEN 1 AND 2\n  AND y IN (\n    SELECT z\n    FROM q\n)\nGROUP BY a.x;".replace("COUNT", "count").replace("n\n", "n\n"));
        // Nothing but spacing and keyword case may change.
        for s in ["select 'a  b' , \"C d\" from t -- note\nwhere a<>1 and b>=2", "insert into t(a,b) values(1,-2),(3,4)", "delete from a where b = 'x''y'; -- end", "create function f() returns int begin return 1; end; values f()"] {
            let bare = |s: &str| solid(s).iter().map(|t| s[t.1.clone()].to_ascii_uppercase()).filter(|t| t != ";").collect::<Vec<_>>();
            assert_eq!(bare(&format(s)), bare(s), "{s}");
            assert_eq!(format(&format(s)), format(s), "{s}");
        }
    }
}
