//! What an RPG or DDS member declares and where, for the editor's outline. RPG
//! can be free source, source laid out in columns, or a mix of the two.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section { Files, Constants, Structures, Variables, Prototypes, Procedures, Subroutines, Records, Fields, Keys }
use Section::*;
pub const SECTIONS: [(Section, &str); 10] = [(Files, "Files"), (Constants, "Constants"), (Structures, "Data structures"), (Variables, "Variables"), (Prototypes, "Prototypes"), (Procedures, "Procedures"), (Subroutines, "Subroutines"), (Records, "Record formats"), (Fields, "Fields"), (Keys, "Keys")];
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Layout { Rpg, /// RPG III, whose columns differ.
    OldRpg, Dds }
#[derive(Clone, Debug, PartialEq)]
pub struct Entry { pub section: Section, pub name: String, /// From 1.
    pub line: usize, /// The procedure or record format it belongs to, if any.
    pub within: Option<String> }

/// What's been read of a statement in free source.
#[derive(Default)]
struct Statement { words: Vec<(String, usize)>, /// The last word is a name that goes on.
    joined: bool, quoted: bool }
#[derive(Default)]
struct Reader { list: Vec<Entry>, within: Option<String>, /// How many data structures are open.
    deep: usize, now: Statement, /// The start of a long name in columns.
    long: Option<(String, usize)> }
impl Reader {
    fn add(&mut self, section: Section, name: &str, line: usize) {
        if name.is_empty() { return; }
        let within = self.within.clone().filter(|_| section != Procedures);
        self.list.push(Entry { section, name: name.into(), line, within });
        if section == Procedures { self.within = Some(name.into()); }
    }
    fn free(&mut self, text: &str, line: usize) {
        let mut word = String::new();
        let mut all = text.chars().peekable();
        while let Some(c) = all.next() {
            if self.now.quoted { self.now.quoted = c != '\''; continue; }
            if c == '/' && all.peek() == Some(&'/') { break; }
            // Only names matter, so what's in brackets can run into the next word.
            if c.is_alphanumeric() || matches!(c, '_' | '-' | '#' | '@' | '$' | '*' | '.') { word.push(c); continue; }
            self.word(&mut word, line);
            match c { '\'' => self.now.quoted = true, ';' => self.end(), _ => {} }
        }
        self.word(&mut word, line);
        // A string only goes on after a + or -, and then its next line says so.
        if self.now.quoted && !text.trim_end().ends_with(['+', '-']) { self.now.quoted = false; }
    }
    fn word(&mut self, w: &mut String, line: usize) {
        if w.is_empty() { return; }
        let mut w = std::mem::take(w);
        let more = w.ends_with("...");
        if more { w.truncate(w.len() - 3); }
        match self.now.words.last_mut() { Some(l) if self.now.joined => l.0.push_str(&w), _ => self.now.words.push((w, line)) }
        self.now.joined = more;
    }
    fn end(&mut self) {
        let words = std::mem::take(&mut self.now).words;
        let Some((verb, line)) = words.first() else { return };
        let name = words.get(1).map_or("", |w| w.0.as_str());
        let has = |k: &str| words.iter().any(|w| w.0.eq_ignore_ascii_case(k));
        match verb.to_ascii_lowercase().as_str() {
            "dcl-f" => self.add(Files, name, *line),
            "dcl-c" | "dcl-enum" => self.add(Constants, name, *line),
            "dcl-s" => self.add(Variables, name, *line),
            "dcl-pr" => self.add(Prototypes, name, *line),
            "dcl-proc" => self.add(Procedures, name, *line),
            "end-proc" => self.within = None,
            "begsr" => self.add(Subroutines, name, *line),
            "dcl-ds" => {
                // One inside another is a part of it.
                if self.deep == 0 { self.add(Structures, name, *line); }
                if !(has("likeds") || has("likerec") || has("end-ds")) { self.deep += 1; }
            }
            "end-ds" => self.deep = self.deep.saturating_sub(1),
            _ => {}
        }
    }
    /// A line in columns, by the letter in the sixth.
    fn columns(&mut self, l: &[char], letter: char, old: bool, line: usize) {
        let at = |from: usize, to: usize| l.get(from - 1..to.min(l.len())).unwrap_or_default().iter().collect::<String>().trim().to_string();
        if matches!(letter, 'D' | 'P') {
            // A name too long for its columns has a line to itself, or several.
            let whole = at(7, 80);
            if let Some(n) = whole.strip_suffix("...") { let l = self.long.get_or_insert((String::new(), line)); l.0.push_str(n.trim_end()); return; }
        }
        let long = self.long.take();
        let (name, line) = match long { Some((n, from)) => (n + &at(7, 21), from), None => (at(7, 21), line) };
        match (letter, old) {
            ('F', false) if !at(17, 17).is_empty() => self.add(Files, &at(7, 16), line),
            ('F', true) if !at(15, 15).is_empty() => self.add(Files, &at(7, 14), line),
            ('D', false) => match at(24, 25).to_ascii_uppercase().as_str() { "DS" => self.add(Structures, if name.is_empty() { "*N" } else { &name }, line), "S" => self.add(Variables, &name, line), "C" => self.add(Constants, &name, line), "PR" => self.add(Prototypes, &name, line), _ => {} },
            ('P', false) => match at(24, 24).to_ascii_uppercase().as_str() { "B" => self.add(Procedures, &name, line), "E" => self.within = None, _ => {} },
            ('C', false) if at(26, 35).eq_ignore_ascii_case("BEGSR") => self.add(Subroutines, &at(12, 25), line),
            ('C', true) if at(28, 32).eq_ignore_ascii_case("BEGSR") => self.add(Subroutines, &at(18, 27), line),
            ('I', true) if at(19, 20).eq_ignore_ascii_case("DS") => { let n = at(7, 12); self.add(Structures, if n.is_empty() { "*N" } else { &n }, line) }
            ('I', true) if at(43, 43).eq_ignore_ascii_case("C") => self.add(Constants, &at(53, 58), line),
            _ => {}
        }
    }
}
/// DDS names something in columns 19 to 28, and says what in column 17.
fn dds(s: &str) -> Vec<Entry> {
    let mut r = Reader::default();
    for (n, l) in s.lines().enumerate() {
        let l: Vec<char> = l.chars().take(28).collect();
        if l.get(6) == Some(&'*') || l.len() < 19 { continue; }
        let name = l[18..].iter().collect::<String>().trim().to_string();
        match l[16].to_ascii_uppercase() {
            'R' => { r.within = None; r.add(Records, &name, n + 1); r.within = Some(name); }
            'K' => r.add(Keys, &name, n + 1),
            ' ' => r.add(Fields, &name, n + 1),
            _ => {}
        }
    }
    r.list
}
/// Everything declared, in order.
pub fn of(s: &str, layout: Layout) -> Vec<Entry> {
    if layout == Layout::Dds { return dds(s); }
    let old = layout == Layout::OldRpg;
    let mut r = Reader::default();
    let mut free = false;
    for (n, l) in s.lines().enumerate() {
        if n == 0 && l.trim_end().eq_ignore_ascii_case("**free") { free = true; continue; }
        // Arrays and tables of data follow the program.
        if l.starts_with("**") && !free || l.get(..7).is_some_and(|l| l.eq_ignore_ascii_case("**ctdat")) { break; }
        let start = l.trim_start();
        if free { if !start.starts_with('/') { r.free(l, n + 1); } continue; }
        let l: Vec<char> = l.chars().take(80).collect();
        match (l.get(5).map(|c| c.to_ascii_uppercase()), l.get(6)) {
            // A comment, or a directive such as /COPY.
            (_, Some('*' | '/')) => {}
            (Some(c), _) if c.is_ascii_alphabetic() => r.columns(&l, c, old, n + 1),
            _ if !start.starts_with('/') => r.free(&l.iter().skip(7).collect::<String>(), n + 1),
            _ => {}
        }
    }
    r.list
}

#[cfg(test)]
mod tests {
    use super::*;
    fn told(s: &str, layout: Layout) -> Vec<String> { of(s, layout).into_iter().map(|e| format!("{:?} {} {}{}", e.section, e.name, e.line, e.within.map(|w| format!(" in {w}")).unwrap_or_default())).collect() }
    #[test]
    fn free_source() {
        let s = "**free
ctl-opt main(run);
/copy qrpglesrc,protos
dcl-f contactd workstn sfile(sfl: rrn); // dcl-s not_this char(1);
dcl-c MAX 'a; dcl-s nor_this';
Dcl-S rrn packed(4); dcl-s two int(10);
dcl-ds row qualified;
  name char(40);
  dcl-ds inner;
    a char(1);
  end-ds;
end-ds;
dcl-ds other likeds(row);
dcl-ds short qualified end-ds;
dcl-pr
  callIt extpgm('X');
end-pr;
exec sql declare c1 cursor for select 1 from t;
dcl-proc aVery...
  LongName export;
  dcl-pi *n ind end-pi;
  dcl-s i int(10);
  begsr tidy;
  endsr;
end-proc;
dcl-s last char(1);
**CTDATA x
dcl-s data char(1);";
        assert_eq!(told(s, Layout::Rpg), ["Files contactd 4", "Constants MAX 5", "Variables rrn 6", "Variables two 6", "Structures row 7", "Structures other 13", "Structures short 14", "Prototypes callIt 15", "Procedures aVeryLongName 19", "Variables i 22 in aVeryLongName", "Subroutines tidy 23 in aVeryLongName", "Variables last 26"]);
    }
    #[test]
    fn source_in_columns() {
        let s = "     H DFTACTGRP(*NO)
     FORDERS    IF   E           K DISK
     F                                     RENAME(A:B)
      * D Comment       S             10A
     D total           S             11P 2
     D limit           C                   100
     D info            DS
     D  part                         10A
     D                 DS
     D aVeryLongNameThatGoes...
     D On              PR
      /free
       dcl-s mixed char(1);
      /end-free
     C     tidy          BEGSR
     C                   ENDSR
     P doIt            B
     D doIt            PI
     D n               S              5I 0
     P                 E
     D after           S              1A
** data
     D not             S              1A";
        assert_eq!(told(s, Layout::Rpg), ["Files ORDERS 2", "Variables total 5", "Constants limit 6", "Structures info 7", "Structures *N 9", "Prototypes aVeryLongNameThatGoesOn 10", "Variables mixed 13", "Subroutines tidy 15", "Procedures doIt 17", "Variables n 19 in doIt", "Variables after 21"]);
    }
    #[test]
    fn rpg_iii() {
        let line = |at: &[(usize, &str)]| { let mut l = vec![' '; 80]; for (c, t) in at { for (i, ch) in t.chars().enumerate() { l[c - 1 + i] = ch; } } l.into_iter().collect::<String>() };
        let s = [line(&[(6, "FORDERS"), (15, "IF")]), line(&[(6, "IDATA"), (19, "DS")]), line(&[(6, "I"), (21, "'X'"), (43, "C"), (53, "FLAG")]), line(&[(6, "C"), (18, "TIDY"), (28, "BEGSR")])].join("\n");
        assert_eq!(told(&s, Layout::OldRpg), ["Files ORDERS 1", "Structures DATA 2", "Constants FLAG 3", "Subroutines TIDY 4"]);
    }
    #[test]
    fn dds_source() {
        let s = "     A*%%TS  SD  20261230
     A                                      DSPSIZ(24 80 *DS3)
     A                                      CA03(03 'Exit')
     A          R SFL                       SFL
     A            OPT            1A  B  7  3VALUES(' ' '2' -
     A                                      '4')
     A  30        NAME          40A  O  7  6
     A                                  6  3'Opt'
     A* A         GONE          10A
                R CTL                       SFLCTL(SFL)
     A            NAME          40A  B  4 12
     A          K NAME                      DESCEND
     A          S STATUS                    COMP(EQ 'A')
     A
     A          R";
        assert_eq!(told(s, Layout::Dds), ["Records SFL 4", "Fields OPT 5 in SFL", "Fields NAME 7 in SFL", "Records CTL 10", "Fields NAME 11 in CTL", "Keys NAME 12 in CTL"]);
    }
    /// It's read again at every keystroke.
    #[test]
    fn large_members_are_quick() {
        let s = format!("**free\n{}", "dcl-s aVariable packed(11:2) inz(0); // some words\n".repeat(20_000));
        let began = std::time::Instant::now();
        assert_eq!(of(&s, Layout::Rpg).len(), 20_000);
        println!("{} bytes in {:?}", s.len(), began.elapsed());
    }
}
