//! CL commands run through the database server, built so that no value can
//! turn into more command.
use super::database::{Database, Failure, Kind, Outcome};
use super::spool::Spooled;

/// An object name: up to ten characters, starting with a letter.
pub(super) fn name(s: &str, what: &str) -> Result<String, String> {
    let s = s.trim().to_uppercase();
    let ok = (1..=10).contains(&s.chars().count()) && !s.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '_' | '.')) && s.chars().all(|c| c.is_alphanumeric() || matches!(c, '#' | '@' | '$' | '_' | '.'));
    if ok { Ok(s) } else { Err(format!("\"{s}\" isn't a valid {what}")) }
}
pub(super) fn quoted(s: &str) -> String { format!("'{}'", s.replace('\'', "''")) }
/// The SQL that runs a command.
pub fn sql(cl: &str) -> String { format!("CALL QSYS2.QCMDEXC({})", quoted(cl)) }
pub fn run(d: &mut Database, cl: &str) -> Result<(), Failure> { d.run(&sql(cl), Kind::Call, 0, 0).map(|_| ()) }

/// What the job log says about a command that just failed. The error itself is
/// often no more than "Errors occurred in command".
pub fn reasons(d: &mut Database, said: &str) -> String {
    let q = "SELECT MESSAGE_ID, MESSAGE_TEXT FROM TABLE(QSYS2.JOBLOG_INFO('*')) X WHERE MESSAGE_TYPE IN ('DIAGNOSTIC', 'ESCAPE') ORDER BY ORDINAL_POSITION DESC FETCH FIRST 6 ROWS ONLY";
    let Ok(v) = d.run(q, Kind::Query, 0, 6) else { return String::new() };
    let mut out: Vec<String> = vec![];
    for r in v.iter().filter_map(|o| match o { Outcome::Rows(r) => Some(&r.rows), _ => None }).flatten() {
        let [id, text] = [0, 1].map(|i| r.get(i).map(|v| v.show().trim().to_string()).unwrap_or_default());
        // CPF2104 is from putting the library list in order before the command.
        if text.is_empty() || id == "CPF2104" || id.starts_with("SQL") || said.contains(&text) { continue; }
        let line = format!("\n{id}: {text}");
        if !out.contains(&line) { out.insert(0, line); }
    }
    out.concat()
}

/// Changes to a SPOOL file; `None` leaves something as it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Change { /// Library, if given, and output queue.
    pub queue: Option<(String, String)>, pub copies: Option<u32>, pub form: Option<String>, /// Move it to the top of its queue.
    pub next: bool }
impl Change {
    pub fn is_empty(&self) -> bool { *self == Change::default() }
    /// `LIBRARY/QUEUE`, or a queue found through the library list.
    pub fn parse_queue(s: &str) -> Result<Option<(String, String)>, String> {
        let s = s.trim();
        if s.is_empty() { return Ok(None); }
        Ok(Some(match s.split_once('/') { Some((l, q)) => (name(l, "library")?, name(q, "output queue")?), None => ("*LIBL".into(), name(s, "output queue")?) }))
    }
    pub fn parse_form(s: &str) -> Result<Option<String>, String> {
        let s = s.trim().to_uppercase();
        if s.is_empty() { return Ok(None); }
        let plain = s.chars().count() <= 10 && s.chars().all(|c| c.is_alphanumeric() || matches!(c, '#' | '@' | '$' | '_' | '.' | '-' | '/' | ' '));
        if s == "*STD" || plain { Ok(Some(s)) } else { Err(format!("\"{s}\" isn't a valid form type")) }
    }
    pub fn command(&self, f: &Spooled) -> Result<String, String> {
        if f.job_number.len() != 6 || !f.job_number.bytes().all(|b| b.is_ascii_digit()) { return Err("This SPOOL file's job can't be identified".into()); }
        let mut c = format!("CHGSPLFA FILE({}) JOB({}/{}/{}) SPLNBR({})", name(&f.name, "SPOOL file name")?, f.job_number, name(&f.user, "user")?, name(&f.job, "job")?, f.number);
        if let Some((l, q)) = &self.queue { c += &format!(" OUTQ({}/{})", if l == "*LIBL" { l.clone() } else { name(l, "library")? }, name(q, "output queue")?); }
        if let Some(n) = self.copies { if !(1..=255).contains(&n) { return Err("Copies must be from 1 to 255".into()); } c += &format!(" COPIES({n})"); }
        if let Some(t) = &self.form { c += &if t == "*STD" { " FORMTYPE(*STD)".into() } else { format!(" FORMTYPE({})", quoted(t)) }; }
        if self.next { c += " PRTSEQ(*NEXT)"; }
        Ok(c)
    }
}

/// An inquiry nobody has answered yet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message { pub library: String, pub queue: String, /// Eight hexadecimal digits.
    pub key: String, pub id: String, pub text: String, pub help: String, pub time: String, pub user: String, pub job: String }
impl Message {
    pub fn answer(&self, reply: &str) -> Result<String, String> {
        let r = reply.trim();
        if r.is_empty() { return Err("Type a reply first".into()); }
        if r.chars().count() > 132 || r.chars().any(char::is_control) { return Err("A reply can have up to 132 characters, on one line".into()); }
        if self.key.len() != 8 || !self.key.bytes().all(|b| b.is_ascii_hexdigit()) { return Err("This message can't be identified".into()); }
        Ok(format!("SNDRPY MSGKEY(X'{}') MSGQ({}/{}) RPY({}) RMV(*NO)", self.key, name(&self.library, "library")?, name(&self.queue, "message queue")?, quoted(r)))
    }
    /// Whether this looks like it's about a printer or SPOOL file.
    pub fn about(&self, words: &[&str]) -> bool {
        let writer = self.job.rsplit('/').next().unwrap_or("");
        words.iter().any(|w| writer == *w || self.text.split(|c: char| !c.is_alphanumeric() && !matches!(c, '#' | '@' | '$' | '_')).any(|t| t == *w))
    }
}
/// Unanswered inquiries on the operator's queue and on queues named like these printers.
pub fn messages(d: &mut Database, printers: &[String]) -> Result<Vec<Message>, Failure> {
    let extra: String = printers.iter().filter_map(|p| name(p, "").ok()).map(|p| format!(" OR MESSAGE_QUEUE_NAME = '{p}'")).collect();
    let q = format!("SELECT MESSAGE_QUEUE_LIBRARY, MESSAGE_QUEUE_NAME, HEX(MESSAGE_KEY), HEX(ASSOCIATED_MESSAGE_KEY), MESSAGE_TYPE, MESSAGE_ID, MESSAGE_TEXT, MESSAGE_SECOND_LEVEL_TEXT, MESSAGE_TIMESTAMP, FROM_USER, FROM_JOB \
        FROM QSYS2.MESSAGE_QUEUE_INFO WHERE MESSAGE_TYPE IN ('INQUIRY', 'REPLY') AND ((MESSAGE_QUEUE_LIBRARY = 'QSYS' AND MESSAGE_QUEUE_NAME = 'QSYSOPR'){extra}) ORDER BY MESSAGE_TIMESTAMP DESC");
    let mut rows = vec![];
    for o in d.run(&q, Kind::Query, 0, 20_000)? { if let Outcome::Rows(r) = o { rows.extend(r.rows.into_iter().map(|r| r.iter().map(|v| v.show().trim().to_string()).collect::<Vec<_>>())); } }
    let answered: std::collections::HashSet<_> = rows.iter().filter(|r| r.get(4).is_some_and(|t| t == "REPLY")).map(|r| (r[0].clone(), r[1].clone(), r[3].clone())).collect();
    Ok(rows.into_iter().filter(|r| r.len() == 11 && r[4] == "INQUIRY" && !answered.contains(&(r[0].clone(), r[1].clone(), r[2].clone()))).map(|r| {
        let [library, queue, key, _, _, id, text, help, time, user, job] = <[String; 11]>::try_from(r).unwrap_or_default();
        Message { library, queue, key, id, text, help: super::database::tidy(&help), time, user, job }
    }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn file() -> Spooled { let mut f = Spooled::default(); (f.name, f.number, f.job, f.user, f.job_number) = ("QSYSPRT".into(), 12, "NIGHTLY".into(), "JIM".into(), "012345".into()); f }
    #[test]
    fn changes_become_one_command() {
        let c = Change { queue: Change::parse_queue("qgpl/prt01").unwrap(), copies: Some(2), form: Change::parse_form("a-4").unwrap(), next: true };
        assert_eq!(c.command(&file()).unwrap(), "CHGSPLFA FILE(QSYSPRT) JOB(012345/JIM/NIGHTLY) SPLNBR(12) OUTQ(QGPL/PRT01) COPIES(2) FORMTYPE('A-4') PRTSEQ(*NEXT)");
        assert_eq!(Change { queue: Change::parse_queue("prt01").unwrap(), form: Some("*STD".into()), ..Default::default() }.command(&file()).unwrap(), "CHGSPLFA FILE(QSYSPRT) JOB(012345/JIM/NIGHTLY) SPLNBR(12) OUTQ(*LIBL/PRT01) FORMTYPE(*STD)");
        assert!(Change { copies: Some(0), ..Default::default() }.command(&file()).is_err());
    }
    #[test]
    fn nothing_can_add_to_a_command() {
        for bad in ["A) DLTLIB(X", "A B", "a/b/c", "'", "A'", "1ABC", "TOOLONGNAME", "*ALL"] { assert!(Change::parse_queue(bad).is_err(), "{bad}"); }
        for bad in ["X') Y('", "*NONE", "ELEVENCHARS"] { assert!(Change::parse_form(bad).is_err(), "{bad}"); }
        let mut f = file();
        f.job = "X) CMD(".into();
        assert!(Change { copies: Some(1), ..Default::default() }.command(&f).is_err());
        let m = Message { library: "QSYS".into(), queue: "QSYSOPR".into(), key: "00000A40".into(), ..Default::default() };
        assert_eq!(m.answer(" it's G) X( ").unwrap(), "SNDRPY MSGKEY(X'00000A40') MSGQ(QSYS/QSYSOPR) RPY('it''s G) X(') RMV(*NO)");
        assert_eq!(sql("A B('x')"), "CALL QSYS2.QCMDEXC('A B(''x'')')");
        assert!(m.answer(" ").is_err() && m.answer("a\nb").is_err() && Message { key: "0'".into(), ..m.clone() }.answer("G").is_err());
    }
    #[test]
    fn messages_about_a_printer() {
        let m = Message { text: "Load form type 'LABELS' device PRT01 writer PRT01. (C G I)".into(), job: "123456/QSPLJOB/PRT01".into(), ..Default::default() };
        assert!(m.about(&["PRT01"]) && m.about(&["LABELS"]) && !m.about(&["PRT0", "QSPLJOB"]));
    }
}
