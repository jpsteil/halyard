//! Source members, read and replaced through the database server. A new version
//! is built and checked in QTEMP first, then copied over the member in one step.
use super::{command::{self, name, quoted}, database::{known_ccsid, Column, Database, Failure, Kind, Outcome, Value}};
use crate::{net::{Error, Result}, text};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Member { pub library: String, pub file: String, pub member: String, /// Its source type, if known.
    pub kind: String }
impl Member { pub fn title(&self) -> String { format!("{}/{}({})", self.library, self.file, self.member) } }
/// A library, source file or member in a list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item { pub name: String, /// The source type of a member, such as RPGLE.
    pub kind: String, pub text: String, pub lines: u64, pub changed: String }

fn plain(e: Failure) -> Error { match e { Failure::Sql(e) => Error::Host(e.to_string()), Failure::Link(e) => e } }
fn valid(s: &str, what: &str) -> Result<String> { name(s, what).map_err(Error::Host) }
fn select(d: &mut Database, sql: &str, most: usize) -> Result<(Vec<Column>, Vec<Vec<Value>>, bool)> {
    match d.run(sql, Kind::Query, 0, most).map_err(plain)?.into_iter().next() { Some(Outcome::Rows(r)) => Ok((r.columns, r.rows, r.complete)), _ => Err(Error::Protocol("a query without rows".into())) }
}

/// Libraries by name, in that order. One that can't be found is listed too, and says so.
pub fn libraries(d: &mut Database, names: &[String]) -> Result<Vec<Item>> {
    if names.is_empty() { return Ok(vec![]); }
    let names = names.iter().map(|n| valid(n, "library")).collect::<Result<Vec<_>>>()?;
    let sql = format!("SELECT SYSTEM_SCHEMA_NAME, SCHEMA_TEXT FROM QSYS2.SYSSCHEMAS WHERE SYSTEM_SCHEMA_NAME IN ({})", names.iter().map(|n| quoted(n)).collect::<Vec<_>>().join(", "));
    let there: std::collections::HashMap<String, String> = select(d, &sql, 40_000)?.1.iter().filter_map(|r| Some((r.first()?.show().trim().to_string(), r.get(1)?))).map(|(n, t)| (n, if matches!(t, Value::Null) { String::new() } else { t.show().trim().to_string() })).collect();
    Ok(names.into_iter().map(|n| Item { text: there.get(&n).cloned().unwrap_or_else(|| "Not found, or you aren't authorized to it".into()), name: n, ..Default::default() }).collect())
}
/// What's in a place: the library list, a `LIBRARY`'s source files, or the
/// members of a `LIBRARY/FILE`. Also returns the place as the system spells it.
pub fn list(d: &mut Database, place: &str) -> Result<(String, Vec<Item>)> {
    let (sql, place) = match place.trim().trim_matches('/').split_once('/') {
        _ if place.trim().trim_matches('/').is_empty() => ("SELECT SYSTEM_SCHEMA_NAME, '', TEXT_DESCRIPTION, 0, '' FROM QSYS2.LIBRARY_LIST_INFO WHERE TYPE <> 'SYSTEM' ORDER BY ORDINAL_POSITION".to_string(), String::new()),
        None => {
            let l = valid(place.trim().trim_matches('/'), "library")?;
            (format!("SELECT SYSTEM_TABLE_NAME, '', TABLE_TEXT, 0, '' FROM QSYS2.SYSTABLES WHERE SYSTEM_TABLE_SCHEMA = {} AND FILE_TYPE = 'S' ORDER BY SYSTEM_TABLE_NAME", quoted(&l)), l)
        }
        Some((l, f)) => {
            let (l, f) = (valid(l, "library")?, valid(f, "source file")?);
            (format!("SELECT SYSTEM_TABLE_MEMBER, SOURCE_TYPE, PARTITION_TEXT, NUMBER_ROWS, LAST_SOURCE_UPDATE_TIMESTAMP FROM QSYS2.SYSPARTITIONSTAT WHERE SYSTEM_TABLE_SCHEMA = {} AND SYSTEM_TABLE_NAME = {} ORDER BY SYSTEM_TABLE_MEMBER", quoted(&l), quoted(&f)), format!("{l}/{f}"))
        }
    };
    let rows = select(d, &sql, 40_000)?.1;
    Ok((place, rows.into_iter().map(|r| {
        let s = |i: usize| r.get(i).map(|v| v.show().trim().to_string()).unwrap_or_default();
        Item { name: s(0), kind: s(1), text: s(2), lines: s(3).parse().unwrap_or(0), changed: s(4).chars().take(16).collect() }
    }).collect()))
}

/// Whether a library is there, for this user.
pub fn there(d: &mut Database, library: &str) -> Result<bool> { Ok(!select(d, &format!("SELECT SYSTEM_SCHEMA_NAME FROM QSYS2.SYSSCHEMAS WHERE SYSTEM_SCHEMA_NAME = {}", quoted(library)), 1)?.1.is_empty()) }
/// How long the lines of a library's source files can be, or of just one.
pub fn widths(d: &mut Database, library: &str, file: Option<&str>) -> Result<Vec<(String, usize)>> {
    let one = file.map(|f| format!(" AND SYSTEM_TABLE_NAME = {}", quoted(f))).unwrap_or_default();
    let sql = format!("SELECT SYSTEM_TABLE_NAME, LENGTH FROM QSYS2.SYSCOLUMNS WHERE SYSTEM_TABLE_SCHEMA = {} AND SYSTEM_COLUMN_NAME = 'SRCDTA'{one}", quoted(library));
    Ok(select(d, &sql, 40_000)?.1.iter().filter_map(|r| Some((r.first()?.show().trim().to_string(), r.get(1)?.show().trim().parse().ok()?))).collect())
}
/// Why this can't be the name of something new.
pub fn bad_name(s: &str, what: &str) -> Option<String> { name(s, what).err() }
/// Text about something, as a command takes it.
fn described(about: &str) -> std::result::Result<String, String> {
    let about = about.trim();
    if about.chars().count() > 50 || about.chars().any(char::is_control) { return Err("The text can have up to 50 characters, on one line".into()); }
    Ok(if about.is_empty() { "*BLANK".into() } else { quoted(about) })
}
fn typed(kind: &str) -> std::result::Result<String, String> { if kind.trim().is_empty() { Ok("*NONE".into()) } else { name(kind, "source type") } }
/// The command that makes a source file whose lines hold `width` characters.
fn new_file(library: &str, file: &str, width: u16, about: &str) -> std::result::Result<String, String> {
    // Each record also has a sequence number and a date, 12 characters in all.
    Ok(format!("CRTSRCPF FILE({}/{}) RCDLEN({}) TEXT({})", name(library, "library")?, name(file, "source file name")?, width + 12, described(about)?))
}
/// The command that adds an empty member. The type and text may be empty.
fn new_member(m: &Member, kind: &str, about: &str) -> std::result::Result<String, String> {
    Ok(format!("ADDPFM FILE({}/{}) MBR({}) TEXT({}) SRCTYPE({})", name(&m.library, "library")?, name(&m.file, "source file")?, name(&m.member, "member name")?, described(about)?, typed(kind)?))
}
/// The command that changes the text, and type if given, of a member of
/// `LIBRARY/FILE`, or the text of a source file of `LIBRARY`.
fn new_text(place: &str, what: &str, kind: Option<&str>, about: &str) -> std::result::Result<String, String> {
    Ok(match place.split_once('/') {
        Some((l, f)) => format!("CHGPFM FILE({}/{}) MBR({}) TEXT({}){}", name(l, "library")?, name(f, "source file")?, name(what, "member")?, described(about)?, match kind { Some(k) => format!(" SRCTYPE({})", typed(k)?), None => String::new() }),
        None => format!("CHGSRCPF FILE({}/{}) TEXT({})", name(place, "library")?, name(what, "source file")?, described(about)?),
    })
}
pub fn describe(d: &mut Database, place: &str, what: &str, kind: Option<&str>, about: &str) -> Result<()> { command::run(d, &new_text(place, what, kind, about).map_err(Error::Host)?).map_err(plain) }
/// Both fail if there's already something with that name.
pub fn create_file(d: &mut Database, library: &str, file: &str, width: u16, about: &str) -> Result<()> { command::run(d, &new_file(library, file, width, about).map_err(Error::Host)?).map_err(plain) }
pub fn create_member(d: &mut Database, m: &Member, kind: &str, about: &str) -> Result<()> { command::run(d, &new_member(m, kind, about).map_err(Error::Host)?).map_err(plain) }

/// The command that renames a member of `LIBRARY/FILE`, or a source file of `LIBRARY`.
fn new_name(place: &str, from: &str, to: &str) -> std::result::Result<String, String> {
    Ok(match place.split_once('/') {
        Some((l, f)) => format!("RNMM FILE({}/{}) MBR({}) NEWMBR({})", name(l, "library")?, name(f, "source file")?, name(from, "member")?, name(to, "member name")?),
        None => format!("RNMOBJ OBJ({}/{}) OBJTYPE(*FILE) NEWOBJ({})", name(place, "library")?, name(from, "source file")?, name(to, "source file name")?),
    })
}
pub fn rename(d: &mut Database, place: &str, from: &str, to: &str) -> Result<()> { command::run(d, &new_name(place, from, to).map_err(Error::Host)?).map_err(plain) }
/// Delete a member of `LIBRARY/FILE`, or a source file of `LIBRARY` that has no members.
pub fn remove(d: &mut Database, place: &str, what: &str) -> Result<()> {
    let cl = match place.split_once('/') {
        Some((l, f)) => format!("RMVM FILE({}/{}) MBR({})", valid(l, "library")?, valid(f, "source file")?, valid(what, "member")?),
        None => {
            // The command itself would take the members too.
            let n = list(d, &format!("{place}/{what}"))?.1.len();
            if n > 0 { return Err(Error::Host(format!("{what} wasn't deleted: it still has {}", if n == 1 { "1 member".into() } else { format!("{n} members") }))); }
            format!("DLTF FILE({}/{})", valid(place, "library")?, valid(what, "source file")?)
        }
    };
    command::run(d, &cl).map_err(plain)
}

#[derive(Clone, Debug, PartialEq)]
struct Line { /// Relative record number.
    at: i64, /// Sequence number, in hundredths.
    seq: i64, text: String }
/// A member as it was read.
#[derive(Clone, Debug, PartialEq)]
pub struct Source { pub member: Member, lines: Vec<Line>, /// The longest a line can be.
    pub width: usize, ccsid: u16 }

const MOST_LINES: usize = 60_000;
/// Hundredths from a number such as 12.50.
fn hundredths(s: &str) -> Option<i64> { let (a, b) = s.split_once('.').unwrap_or((s, "")); format!("{a}{:0<2}", b).parse().ok() }
fn sequence(n: i64) -> String { format!("{}.{:02}", n / 100, n % 100) }

impl Source {
    pub fn load(d: &mut Database, m: &Member) -> Result<Source> {
        let m = Member { library: valid(&m.library, "library")?, file: valid(&m.file, "source file")?, member: valid(&m.member, "member")?, kind: m.kind.clone() };
        d.run(&format!("CREATE OR REPLACE ALIAS QTEMP.HALYARDSRC FOR \"{}\".\"{}\"(\"{}\")", m.library, m.file, m.member), Kind::Other, 0, 0).map_err(plain)?;
        Source::read(d, m)
    }
    fn read(d: &mut Database, member: Member) -> Result<Source> {
        let (columns, rows, complete) = select(d, "SELECT S.*, RRN(S) FROM QTEMP.HALYARDSRC S ORDER BY RRN(S)", MOST_LINES)?;
        let no = |s: &str| Err(Error::Host(format!("{} can't be edited here: {s}", member.title())));
        if !complete { return no("it has more than 60,000 lines"); }
        let names: Vec<&str> = columns.iter().map(|c| c.name.as_str()).collect();
        if names.len() != 4 || names[..3] != ["SRCSEQ", "SRCDAT", "SRCDTA"] { return no("its records aren't laid out like ordinary source"); }
        let c = &columns[2];
        if !c.type_name().starts_with("CHAR") || !known_ccsid(c.ccsid) || matches!(c.ccsid, 1200 | 13488 | 61952) { return no("Halyard doesn't know its encoding"); }
        let mut lines = vec![];
        for r in &rows {
            let Value::Text(text) = &r[2] else { return no(&format!("line {} isn't text", lines.len() + 1)) };
            if text.contains(['\n', '\r']) { return no(&format!("line {} has a line break inside it", lines.len() + 1)); }
            let (Some(seq), Ok(at)) = (hundredths(&r[0].show()), r[3].show().parse()) else { return no(&format!("line {} has a bad sequence number", lines.len() + 1)) };
            lines.push(Line { at, seq, text: text.trim_end().into() });
        }
        Ok(Source { member, lines, width: c.display_size(), ccsid: c.ccsid })
    }
    pub fn text(&self) -> String { self.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n") }
    fn encoding(&self) -> u16 { if matches!(self.ccsid, 0 | 65535) { 37 } else { self.ccsid } }

    /// The statements that build a new version in QTEMP, with the lines each adds.
    /// Lines that didn't change are copied, so they keep their dates and exact bytes.
    fn build(&self, new: &[&str]) -> std::result::Result<Vec<(String, usize)>, String> {
        let old: Vec<&str> = self.lines.iter().map(|l| l.text.as_str()).collect();
        let steps = steps(&old, new);
        let numbers = self.numbers(&steps, new.len());
        let literal = |i: usize| {
            let b = text::encode(new[i], self.encoding()).map_err(|c| format!("\"{c}\" on line {} can't be stored in this member", i + 1))?;
            if b.len() > self.width { return Err(format!("Line {} is {} characters long. This member holds {}.", i + 1, b.len(), self.width)); }
            // Data without a code page must arrive as the bytes themselves.
            Ok(if matches!(self.ccsid, 0 | 65535) { format!("X'{}'", b.iter().chain(std::iter::repeat(&0x40)).take(self.width).map(|b| format!("{b:02X}")).collect::<String>()) } else { quoted(new[i]) })
        };
        let into = "INSERT INTO QTEMP.HALYARDNEW (SRCSEQ, SRCDAT, SRCDTA)";
        let (mut out, mut at) = (vec![], 0);
        for s in &steps {
            match *s {
                Step::Keep(from, n) => {
                    let seq = match &numbers { Numbers::Fitted(_) => "SRCSEQ".to_string(), Numbers::Even(step) => format!("CAST(({at} + ROW_NUMBER() OVER(ORDER BY RRN(S))) * {} AS NUMERIC(6, 2))", sequence(*step)) };
                    out.push((format!("{into} SELECT {seq}, SRCDAT, SRCDTA FROM QTEMP.HALYARDSRC S WHERE RRN(S) BETWEEN {} AND {} ORDER BY RRN(S)", self.lines[from].at, self.lines[from + n - 1].at), n));
                    at += n;
                }
                Step::Add(n) => {
                    for start in (at..at + n).step_by(100) {
                        let end = (start + 100).min(at + n);
                        let rows = (start..end).map(|i| Ok(format!("({}, CAST(VARCHAR_FORMAT(CURRENT TIMESTAMP, 'YYMMDD') AS NUMERIC(6, 0)), {})", sequence(match &numbers { Numbers::Fitted(v) => v[i], Numbers::Even(step) => (i as i64 + 1) * step }), literal(i)?))).collect::<std::result::Result<Vec<_>, String>>()?;
                        out.push((format!("{into} VALUES {}", rows.join(", ")), end - start));
                    }
                    at += n;
                }
            }
        }
        Ok(out)
    }
    /// Fit new lines between the numbers around them, or number everything again.
    fn numbers(&self, steps: &[Step], total: usize) -> Numbers {
        let even = Numbers::Even(if total <= 9999 { 100 } else { 999_999 / total as i64 });
        if self.lines.windows(2).any(|w| w[0].seq >= w[1].seq) || self.lines.first().is_some_and(|l| l.seq <= 0) { return even; }
        let mut v: Vec<i64> = vec![];
        for (i, s) in steps.iter().enumerate() {
            match *s {
                Step::Keep(from, n) => v.extend(self.lines[from..from + n].iter().map(|l| l.seq)),
                Step::Add(n) => {
                    let (before, count) = (v.last().copied().unwrap_or(0), n as i64);
                    let step = match steps.get(i + 1) { Some(Step::Keep(next, _)) => (self.lines[*next].seq - before - 1) / count, _ => (999_999 - before) / count }.min(100);
                    if step < 1 { return even; }
                    // Between two lines, spread them out rather than bunch them up.
                    let step = match steps.get(i + 1) { Some(Step::Keep(next, _)) => ((self.lines[*next].seq - before) / (count + 1)).clamp(1, 100), _ => step };
                    v.extend((1..=count).map(|k| before + k * step));
                }
            }
        }
        Numbers::Fitted(v)
    }

    /// Replace the member. `None` means someone else has changed it since it
    /// was read, and nothing was done. `force` replaces it even then.
    /// Use a connection that has done nothing else.
    pub fn save(&self, d: &mut Database, text: &str, force: bool) -> Result<Option<Source>> {
        let new: Vec<&str> = text.split('\n').map(str::trim_end).collect();
        let now = Source::load(d, &self.member)?;
        if now != *self && !force { return Ok(None); }
        let m = &now.member;
        let build = now.build(&new).map_err(Error::Host)?;
        let untouched = |e: Error| Error::Host(format!("Nothing was saved, and the member is as it was. {e}"));
        let ccsid = if matches!(now.ccsid, 0 | 65535) { "*HEX".into() } else { now.ccsid.to_string() };
        command::run(d, &format!("CRTSRCPF FILE(QTEMP/HALYARDNEW) RCDLEN({}) MBR(*FILE) CCSID({ccsid})", now.width + 12)).map_err(|e| untouched(plain(e)))?;
        for (sql, lines) in build {
            match d.run(&sql, Kind::Other, 0, 0).map_err(|e| untouched(plain(e)))?.first() {
                Some(Outcome::Changed(n)) if *n == lines as u64 => {}
                r => return Err(untouched(Error::Host(format!("The system prepared a different number of lines than expected ({r:?}, not {lines})")))),
            }
        }
        // This needs the member to itself, so it fails before changing anything if someone has it open.
        let copied = command::run(d, &format!("CPYF FROMFILE(QTEMP/HALYARDNEW) TOFILE({}/{}) FROMMBR(HALYARDNEW) TOMBR({}) MBROPT(*REPLACE)", m.library, m.file, m.member)).map_err(plain);
        let after = Source::read(d, m.clone());
        if let Err(e) = copied {
            return Err(if after.is_ok_and(|a| a == now) { untouched(e) } else { Error::Host(format!("The member may be incomplete. Your text is still here, so try saving again. {e}")) });
        }
        let after = after.map_err(|e| Error::Host(format!("The member was saved, but couldn't be read again to check it. {e}")))?;
        match (0..new.len().max(after.lines.len())).find(|&i| after.lines.get(i).map(|l| l.text.as_str()) != new.get(i).copied()) {
            None => Ok(Some(after)),
            Some(i) => Err(Error::Host(format!("The member was saved, but line {} came back different. Compare it with your text before going on.", i + 1))),
        }
    }
}
enum Numbers { Fitted(Vec<i64>), Even(i64) }

/// How to make new lines from old ones: keep some, from an index, or add some.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step { Keep(usize, usize), Add(usize) }
fn steps(old: &[&str], new: &[&str]) -> Vec<Step> {
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(|(a, b)| a == b).count();
    let (a, b) = (&old[head..old.len() - tail], &new[head..new.len() - tail]);
    let mut out: Vec<Step> = vec![];
    let mut push = |s: Step| match (out.last_mut(), s) {
        (_, Step::Keep(_, 0) | Step::Add(0)) => {}
        (Some(Step::Keep(from, n)), Step::Keep(at, k)) if *from + *n == at => *n += k,
        (Some(Step::Add(n)), Step::Add(k)) => *n += k,
        _ => out.push(s),
    };
    push(Step::Keep(0, head));
    // The longest run of lines in common, unless that would take too much memory.
    if a.len() * b.len() <= 40_000_000 && a.len() < 65_000 && b.len() < 65_000 {
        let w = b.len() + 1;
        let mut t = vec![0u16; (a.len() + 1) * w];
        for i in (0..a.len()).rev() { for j in (0..b.len()).rev() { t[i * w + j] = if a[i] == b[j] { t[(i + 1) * w + j + 1] + 1 } else { t[(i + 1) * w + j].max(t[i * w + j + 1]) }; } }
        let (mut i, mut j) = (0, 0);
        while j < b.len() {
            if i < a.len() && a[i] == b[j] { push(Step::Keep(head + i, 1)); i += 1; j += 1; }
            else if i < a.len() && t[(i + 1) * w + j] >= t[i * w + j + 1] { i += 1; }
            else { push(Step::Add(1)); j += 1; }
        }
    } else { push(Step::Add(b.len())); }
    push(Step::Keep(old.len() - tail, tail));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn source(lines: &[(i64, &str)], ccsid: u16) -> Source { Source { member: Member::default(), lines: lines.iter().enumerate().map(|(i, l)| Line { at: i as i64 + 1, seq: l.0, text: l.1.into() }).collect(), width: 80, ccsid } }
    #[test]
    fn only_changed_lines_are_sent() {
        assert_eq!(steps(&["a", "b", "c", "d"], &["a", "x", "c", "y", "d"]), [Step::Keep(0, 1), Step::Add(1), Step::Keep(2, 1), Step::Add(1), Step::Keep(3, 1)]);
        assert_eq!((steps(&["a"], &["a"]), steps(&[], &["a", "b"]), steps(&["a", "b", "c"], &["a", "c"])), (vec![Step::Keep(0, 1)], vec![Step::Add(2)], vec![Step::Keep(0, 1), Step::Keep(2, 1)]));
        let s = source(&[(100, "a"), (200, "b"), (300, "c")], 37);
        let b = s.build(&["a", "it's", "c"]).unwrap();
        assert_eq!(b.len(), 3);
        assert!(b[0].0.ends_with("SELECT SRCSEQ, SRCDAT, SRCDTA FROM QTEMP.HALYARDSRC S WHERE RRN(S) BETWEEN 1 AND 1 ORDER BY RRN(S)") && b[1].0.contains("VALUES (2.00, ") && b[1].0.ends_with(", 'it''s')"), "{b:?}");
        assert!(source(&[(100, "a")], 65535).build(&["b"]).unwrap()[0].0.ends_with(&format!(", X'82{}')", "40".repeat(79))));
    }
    #[test]
    fn sequence_numbers_fit_or_start_over() {
        let n = |s: &Source, new: &[&str]| { let old: Vec<&str> = s.lines.iter().map(|l| l.text.as_str()).collect(); match s.numbers(&steps(&old, new), new.len()) { Numbers::Fitted(v) => v, Numbers::Even(s) => vec![-s] } };
        let s = source(&[(100, "a"), (200, "b"), (201, "c")], 37);
        assert_eq!(n(&s, &["a", "x", "b", "c", "y"]), [100, 150, 200, 201, 301]);
        assert_eq!((n(&s, &["a", "b", "x", "c"]), n(&source(&[(0, "a"), (0, "b")], 37), &["a", "b", "c"])), (vec![-100], vec![-100]));
        assert_eq!((hundredths("12.50"), hundredths("3"), hundredths("0.5"), sequence(1205)), (Some(1250), Some(300), Some(50), "12.05".into()));
    }
    #[test]
    fn new_things_have_safe_commands() {
        let m = |n: &str| Member { library: "mylib".into(), file: "qrpglesrc".into(), member: n.into(), kind: String::new() };
        assert_eq!(new_member(&m("hello"), "rpgle", "Jim's (first)").unwrap(), "ADDPFM FILE(MYLIB/QRPGLESRC) MBR(HELLO) TEXT('Jim''s (first)') SRCTYPE(RPGLE)");
        assert!(new_member(&m("hello"), "", " ").unwrap().ends_with(" TEXT(*BLANK) SRCTYPE(*NONE)"));
        assert!(new_member(&m("A) X("), "", "").is_err() && new_member(&m("A"), "X) Y(", "").is_err() && new_member(&m("A"), "", &"x".repeat(51)).is_err());
        assert_eq!(new_file("mylib", "haltest", 100, "").unwrap(), "CRTSRCPF FILE(MYLIB/HALTEST) RCDLEN(112) TEXT(*BLANK)");
        assert_eq!(new_text("MYLIB", "SRC", None, " Jim's source ").unwrap(), "CHGSRCPF FILE(MYLIB/SRC) TEXT('Jim''s source')");
        assert_eq!(new_text("MYLIB/SRC", "A", None, "").unwrap(), "CHGPFM FILE(MYLIB/SRC) MBR(A) TEXT(*BLANK)");
        assert_eq!(new_text("MYLIB/SRC", "A", Some("clle"), "x").unwrap(), "CHGPFM FILE(MYLIB/SRC) MBR(A) TEXT('x') SRCTYPE(CLLE)");
        assert!(new_text("MYLIB", "SRC", None, &"x".repeat(51)).is_err() && new_text("MYLIB/SRC", "A", Some("a b"), "").is_err());
        assert_eq!(new_name("MYLIB/QRPGLESRC", "OLD", "new").unwrap(), "RNMM FILE(MYLIB/QRPGLESRC) MBR(OLD) NEWMBR(NEW)");
        assert_eq!(new_name("MYLIB", "OLD", "new").unwrap(), "RNMOBJ OBJ(MYLIB/OLD) OBJTYPE(*FILE) NEWOBJ(NEW)");
        assert!(new_name("MYLIB", "OLD", "a) x(").is_err());
        assert!(new_file("mylib", "1bad", 80, "").is_err());
    }
    #[test]
    fn lines_must_fit() {
        let s = source(&[(100, "a")], 37);
        assert!(s.build(&[&"x".repeat(81)]).unwrap_err().starts_with("Line 1 is 81 characters") && s.build(&["a", "→"]).unwrap_err().contains("line 2"));
    }
}
