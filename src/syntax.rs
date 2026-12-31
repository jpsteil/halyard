//! Colouring for the editor: enough of each language to tell comments,
//! strings, numbers, names and keywords apart, by the kind of file.
use crate::{lines::Remark, outline::Layout, sql};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part { Plain, Comment, Text, Number, /// Keys, tags, attributes, variables and directives.
    Name, Keyword }
use Part::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flavour { C, Rust, Json, Python, Shell, Script, Keys, Css, Rpg, Cl, Dds, Cobol }
#[derive(Debug)]
pub struct Language { flavour: Flavour, /// What starts a comment that ends with its line.
    line: &'static [&'static str], block: Option<(&'static str, &'static str)>, quotes: &'static str, /// Quotes whose strings can span lines.
    long: &'static [&'static str], /// Lower case, between spaces.
    words: &'static str, /// Upper and lower case are the same.
    any_case: bool }
#[derive(Clone, Copy, Debug)]
pub enum Syntax { Plain, Sql, Markup, Markdown, Code(&'static Language) }

const C_LIKE: Language = Language { flavour: Flavour::C, line: &["//"], block: Some(("/*", "*/")), quotes: "\"'", long: &[], words: "", any_case: false };
static C: Language = Language { words: " alignas alignof auto bool break case catch char class const constexpr const_cast continue decltype default delete do double dynamic_cast else enum explicit export extern false final float for friend goto if inline int long mutable namespace new noexcept nullptr operator override private protected public register reinterpret_cast return short signed sizeof static static_assert static_cast struct switch template this throw true try typedef typeid typename union unsigned using virtual void volatile wchar_t while null ", ..C_LIKE };
static JAVA: Language = Language { long: &["\"\"\""], words: " abstract as assert async await base bool boolean break byte case catch char class const continue data decimal default delegate do double else enum event extends false final finally float for foreach fun get goto if implements import in instanceof int interface internal is long namespace native new null object open operator out override package private protected public readonly record ref return sealed set short static strictfp string super switch synchronized this throw throws transient true try typeof uint ulong using val var virtual void volatile when where while yield ", ..C_LIKE };
static JS: Language = Language { long: &["`"], words: " abstract any as async await boolean break case catch class const continue debugger declare default delete do else enum export extends false finally for from function get if implements import in infer instanceof interface keyof let namespace never new null number of private protected public readonly return satisfies set static string super switch this throw true try type typeof undefined unknown var void while with yield ", ..C_LIKE };
static GO: Language = Language { long: &["`"], words: " any bool break byte case chan const continue default defer else error fallthrough false float32 float64 for func go goto if import int int32 int64 interface iota map nil package range return rune select string struct switch true type uint uint32 uint64 var ", ..C_LIKE };
static RUST: Language = Language { flavour: Flavour::Rust, quotes: "", long: &["\""], words: " as async await bool box break char const continue crate dyn else enum extern false f32 f64 fn for i16 i32 i64 i8 if impl in isize let loop match mod move mut pub ref return self static str struct super trait true type u16 u32 u64 u8 union unsafe use usize where while ", ..C_LIKE };
static JSON: Language = Language { flavour: Flavour::Json, quotes: "\"", words: " true false null ", ..C_LIKE };
static CSS: Language = Language { flavour: Flavour::Css, line: &[], words: " important auto inherit initial none unset ", ..C_LIKE };
static PYTHON: Language = Language { flavour: Flavour::Python, line: &["#"], block: None, long: &["\"\"\"", "'''"], words: " and as assert async await break case class continue def del elif else except false finally for from global if import in is lambda match none nonlocal not or pass raise return self true try while with yield ", any_case: true, ..C_LIKE };
static SHELL: Language = Language { flavour: Flavour::Shell, line: &["#"], block: None, quotes: "", long: &["\"", "'", "`"], words: " alias break case cd continue declare do done echo elif else esac eval exec exit export fi for function if in local printf read readonly return select set shift source test then trap true false typeset umask unset until while ", any_case: false };
static PHP: Language = Language { flavour: Flavour::Script, line: &["//", "#"], words: " abstract and array as break callable case catch class clone const continue declare default do echo else elseif empty enum extends false final finally fn for foreach function global if implements include include_once instanceof interface isset list match namespace new null or print private protected public readonly require require_once return static string switch this throw trait true try unset use var while yield int bool float void ", any_case: true, ..C_LIKE };
static PERL: Language = Language { flavour: Flavour::Script, line: &["#"], block: None, words: " and alias begin break case class cmp def defined do each else elsif end ensure eq exit false foreach for ge gt if in join keys last le lt local module my ne new next nil no not open or our package print push raise redo require rescue return self shift split sub super then true undef unless until use values when while yield ", ..C_LIKE };
static KEYS: Language = Language { flavour: Flavour::Keys, line: &["#", ";"], block: None, words: " true false yes no on off null ", any_case: true, ..C_LIKE };
static MAKE: Language = Language { flavour: Flavour::Shell, line: &["#"], block: None, quotes: "\"'", words: " add arg cmd copy define else endef endif entrypoint env export expose from healthcheck ifdef ifeq ifndef ifneq include label onbuild run shell user volume workdir ", any_case: true, ..C_LIKE };
static RPG: Language = Language { flavour: Flavour::Rpg, line: &["//"], block: None, quotes: "'", words: " acq add adddur alloc and andeq andge andgt andle andlt andne begsr bitoff biton cabeq cabge cabgt cable cablt cabne callb callp caseq casge casgt casle caslt casne cat chain check checkr clear close commit comp const ctl-opt data-gen data-into dcl-c dcl-ds dcl-f dcl-parm dcl-pi dcl-pr dcl-proc dcl-s dcl-subf dealloc define delete div do dou doueq douge dougt doule doult doune dow doweq dowge dowgt dowle dowlt downe dsply dump else elseif end end-ds end-pi end-pr end-proc endcs enddo endfor endif endmon endsl endsr eval eval-corr evalr except exec exfmt exsr extrct feod for for-each force goto if ifeq ifge ifgt ifle iflt ifne in iter kfld klist leave leavesr like likeds likerec lookup mhhzo mhlzo mlhzo mllzo monitor move movea movel mult mvr next not occur on-error on-exit open or oreq orge orgt orle orlt orne other out parm plist post qualified read readc reade readp readpe realloc rel reset return rolbk scan select seton setoff setgt setll shtdn snd-msg sorta sql sqrt sub subdur subst tag test testb testn testz time unlock update when wheneq whenge whengt whenle whenlt whenne write xfoot xlate xml-into xml-sax z-add z-sub char varchar packed zoned int uns ind date timestamp pointer inz dim value template usage keyed ", any_case: true, long: &[] };
static CL: Language = Language { flavour: Flavour::Cl, line: &[], quotes: "'", any_case: true, ..C_LIKE };
static DDS: Language = Language { flavour: Flavour::Dds, line: &[], block: None, quotes: "'", any_case: true, ..C_LIKE };
static COBOL: Language = Language { flavour: Flavour::Cobol, line: &["*>"], block: None, words: " accept add address after all alphabetic also and are assign at author before binary by call cancel close comp comp-3 comp-5 compute configuration continue control copy count data date delete delimited depending display divide division down else end end-call end-evaluate end-exec end-if end-perform end-read end-string end-write environment equal error evaluate exec exit external false fd file file-control from giving go goback greater high-values i-o identification if in initialize input input-output inspect into invalid is justified key leading length less linkage low-values merge move multiply next no not numeric object occurs of on open or organization output packed-decimal perform pic picture procedure program program-id read record redefines remainder repository replacing return returning rewrite rounded run search section select sentence set size sort source space spaces sql start stop string subtract than then through thru times to true unstring until up usage using value values varying when with working-storage write zero zeros zeroes ", any_case: true, ..C_LIKE };

/// From a file's name, and its first line if the name says nothing.
pub fn of_file(name: &str, text: &str) -> Syntax {
    let name = name.to_lowercase();
    match name.as_str() { "makefile" | "gnumakefile" | "dockerfile" => return Syntax::Code(&MAKE), ".profile" | ".bashrc" | ".bash_profile" | ".bash_aliases" | ".kshrc" => return Syntax::Code(&SHELL), ".gitconfig" | ".npmrc" | ".editorconfig" => return Syntax::Code(&KEYS), _ => {} }
    match name.rsplit_once('.').map_or(Syntax::Plain, |n| of_type(n.1)) {
        Syntax::Plain => {}
        s => return s,
    }
    let first = text.lines().next().unwrap_or_default();
    if first.starts_with("#!") {
        let has = |w: &str| first.contains(w);
        return Syntax::Code(if has("python") { &PYTHON } else if has("node") { &JS } else if has("php") { &PHP } else if has("perl") || has("ruby") { &PERL } else if first.trim_end().ends_with("sh") || has("sh ") { &SHELL } else { return Syntax::Plain });
    }
    if first.trim_start().starts_with("<?xml") || first.trim_start().to_lowercase().starts_with("<!doctype") { Syntax::Markup } else { Syntax::Plain }
}
/// From a file's extension or a source member's type.
pub fn of_type(kind: &str) -> Syntax {
    Syntax::Code(match kind.trim().to_lowercase().as_str() {
        "sql" | "table" | "view" | "sqlprc" | "sqludf" | "sqltrg" => return Syntax::Sql,
        "xml" | "html" | "htm" | "xhtml" | "svg" | "xsl" | "xslt" | "xsd" | "wsdl" | "vue" | "jsp" | "pnlgrp" | "mbrhtml" => return Syntax::Markup,
        "md" | "markdown" => return Syntax::Markdown,
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "cle" | "cppl" | "cpple" | "sqlc" | "sqlcpp" => &C,
        "java" | "cs" | "kt" | "kts" | "scala" | "groovy" | "gradle" | "swift" => &JAVA,
        "js" | "mjs" | "cjs" | "jsx" | "ts" | "tsx" => &JS,
        "go" => &GO, "rs" => &RUST, "json" | "jsonc" | "json5" | "ipynb" => &JSON, "css" | "scss" | "less" => &CSS,
        "py" | "pyw" => &PYTHON, "sh" | "bash" | "ksh" | "zsh" | "profile" => &SHELL, "php" | "inc" => &PHP, "pl" | "pm" | "rb" => &PERL,
        "yml" | "yaml" | "toml" | "ini" | "conf" | "cfg" | "cnf" | "properties" | "env" => &KEYS, "mk" | "mak" => &MAKE,
        "rpg" | "rpgle" | "sqlrpg" | "sqlrpgle" | "rpgleinc" | "rpg38" => &RPG,
        "cl" | "clp" | "clle" | "cl38" | "clp38" | "cmd" | "bnd" => &CL,
        "pf" | "lf" | "dspf" | "prtf" | "icff" | "dds" => &DDS,
        "cbl" | "cob" | "cobol" | "cblle" | "sqlcbl" | "sqlcblle" | "cpy" => &COBOL,
        _ => return Syntax::Plain,
    })
}

impl Syntax {
    /// How to read an outline from this, given a member's or file's type.
    pub fn layout(self, kind: &str) -> Option<Layout> {
        let Syntax::Code(l) = self else { return None };
        match l.flavour { Flavour::Rpg => Some(if matches!(kind.trim().to_lowercase().as_str(), "rpg" | "sqlrpg" | "rpg38") { Layout::OldRpg } else { Layout::Rpg }), Flavour::Dds => Some(Layout::Dds), _ => None }
    }
}

/// From a source member's type, or without one, what its file usually holds.
pub fn of_member(kind: &str, file: &str) -> Syntax {
    if !kind.trim().is_empty() { return of_type(kind); }
    of_type(match file { "QRPGLESRC" | "QRPGSRC" | "QRPGLEREF" => "rpgle", "QCLSRC" | "QCLLESRC" | "QCMDSRC" => "clle", "QDDSSRC" => "dds", "QSQLSRC" => "sql", "QCSRC" => "c", "QCBLLESRC" | "QCBLSRC" | "QLBLSRC" => "cblle", _ => "" })
}

/// Every byte of `s` in order, cut into parts.
pub fn parts(s: &str, syntax: Syntax) -> Vec<(Part, Range<usize>)> {
    let mut out = Out { list: vec![], at: 0 };
    match syntax {
        Syntax::Plain => {}
        Syntax::Sql => for (t, r) in sql::tokens(s) { out.add(match t { sql::Token::Comment => Comment, sql::Token::Text => Text, sql::Token::Number => Number, sql::Token::Quoted => Name, sql::Token::Word if sql::keyword(&s[r.clone()]) => Keyword, _ => Plain }, r.end); },
        Syntax::Markup => markup(s, &mut out),
        Syntax::Markdown => markdown(s, &mut out),
        Syntax::Code(l) => code(s, l, &mut out),
    }
    out.add(Plain, s.len());
    out.list
}
struct Out { list: Vec<(Part, Range<usize>)>, at: usize }
impl Out {
    /// Everything up to `end` is this. Joins what came before if that's the same.
    fn add(&mut self, p: Part, end: usize) {
        if end <= self.at { return; }
        match self.list.last_mut() { Some((q, r)) if *q == p => r.end = end, _ => self.list.push((p, self.at..end)) }
        self.at = end;
    }
}
fn end_of_line(s: &str, at: usize) -> usize { s[at..].find('\n').map_or(s.len(), |n| at + n) }
/// Just past the next `what`, or the end.
fn past(s: &str, at: usize, what: &str) -> usize { s[at..].find(what).map_or(s.len(), |n| at + n + what.len()) }

/// Whether columns matter, as in source laid out for punched cards.
fn columns(s: &str, l: &Language) -> bool { matches!(l.flavour, Flavour::Rpg | Flavour::Dds | Flavour::Cobol) && !s.trim_start().get(..6).is_some_and(|t| t.eq_ignore_ascii_case("**free")) }
/// How to turn a line of this text into a comment.
pub fn remark(s: &str, syntax: Syntax) -> Remark {
    match syntax {
        Syntax::Plain => Remark::Never, Syntax::Sql => Remark::Start("--"), Syntax::Markup | Syntax::Markdown => Remark::Around("<!--", "-->"),
        Syntax::Code(l) if columns(s, l) => Remark::Seventh,
        Syntax::Code(l) => match (l.line.first(), l.block) { (Some(m), _) => Remark::Start(m), (None, Some((a, z))) => Remark::Around(a, z), _ => Remark::Never },
    }
}

fn code(s: &str, l: &Language, out: &mut Out) {
    let b = s.as_bytes();
    let fixed = columns(s, l);
    let word_char = |c: char| c.is_alphanumeric() || c == '_' || (matches!(l.flavour, Flavour::Rpg | Flavour::Cl | Flavour::Dds) && matches!(c, '#' | '@' | '$')) || (matches!(l.flavour, Flavour::Cobol | Flavour::Css) && c == '-');
    let word_end = |at: usize| s[at..].find(|c| !word_char(c)).map_or(s.len(), |n| at + n);
    let (mut at, mut line, mut first) = (0, 0, true);
    // Whether this CL line carries on from the one before.
    let (mut carried, mut solid) = (false, 0u8);
    let mut before = '\n';
    while let Some(c) = s[at..].chars().next() {
        let rest = &s[at..];
        if at == line {
            first = true;
            // Column 7 marks a comment in the old layouts.
            if fixed && b.get(at + 6) == Some(&b'*') && !b[at..at + 6].contains(&b'\n') || fixed && l.flavour == Flavour::Cobol && b.get(at + 6) == Some(&b'/') && !b[at..at + 6].contains(&b'\n') {
                let e = end_of_line(s, at);
                out.add(Comment, e);
                if e == s.len() { return; }
                (at, line, before) = (e + 1, e + 1, '\n');
                out.add(Plain, at);
                continue;
            }
        }
        let opens_word = before.is_alphanumeric() || before == '_';
        let (part, end) = if c == '\n' {
            (carried, solid) = (matches!(solid, b'+' | b'-'), 0);
            line = at + 1;
            (Plain, at + 1)
        } else if c.is_whitespace() { (Plain, at + c.len_utf8()) }
        else if let Some(e) = comment(l, s, at, before, first) { (Comment, e) }
        else if let Some(q) = l.long.iter().find(|q| rest.starts_with(**q)) {
            let raw = matches!((l.flavour, *q), (Flavour::Shell, "'") | (_, "`")) && l.flavour != Flavour::C || l.flavour == Flavour::Shell && *q == "'";
            (Text, string(s, at + q.len(), q, !raw, true))
        }
        else if l.quotes.contains(c) && !(l.flavour == Flavour::Keys && opens_word) {
            let doubled = matches!(l.flavour, Flavour::Rpg | Flavour::Cl | Flavour::Dds | Flavour::Cobol);
            let e = string(s, at + 1, &rest[..1], !doubled, false);
            // A string before a colon is a key.
            (if matches!(l.flavour, Flavour::Json) && s[e..].trim_start().starts_with(':') { Name } else { Text }, e)
        }
        // A character, not a lifetime.
        else if l.flavour == Flavour::Rust && c == '\'' {
            let mut i = rest[1..].char_indices();
            match i.next() { Some((_, '\\')) => (Text, string(s, at + 1, "'", true, false)), Some(_) if i.next().is_some_and(|n| n.1 == '\'') => (Text, at + 1 + rest[1..].char_indices().nth(1).map_or(0, |n| n.0) + 1), _ => (Name, word_end(at + 1)) }
        }
        else if c.is_ascii_digit() && !opens_word {
            let n = rest.find(|c: char| !(c.is_ascii_digit() || c == '.' || l.flavour != Flavour::Dds && (c.is_ascii_alphanumeric() || c == '_'))).unwrap_or(rest.len());
            (Number, at + n)
        }
        else if let Some(e) = sigil(l, s, at, c, first, before, &word_end) { (Name, e) }
        // Built-in values, such as *INLR and *YES.
        else if c == '*' && matches!(l.flavour, Flavour::Rpg | Flavour::Cl | Flavour::Dds) && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) { (Number, word_end(at + 1)) }
        else if word_char(c) {
            let mut e = word_end(at);
            // RPG joins a few of its words with a hyphen.
            if l.flavour == Flavour::Rpg && b.get(e) == Some(&b'-') { let long = word_end(e + 1); if known(l, &s[at..long]) { e = long; } }
            let follows = |c: char| s[e..].starts_with(c);
            let p = match l.flavour {
                Flavour::Cl if follows(':') => Name,
                Flavour::Cl if follows('(') => Name,
                Flavour::Cl if (first || before == ':') && !carried => Keyword,
                Flavour::Dds => if at - line >= 44 && before != '(' { Keyword } else { Plain },
                Flavour::Keys if first && key(s, e) => { e = s[at..].find([':', '=']).map_or(e, |n| at + n); Name }
                Flavour::Css if s[e..].trim_start_matches(' ').starts_with(':') && first => Name,
                _ if known(l, &s[at..e]) => Keyword,
                _ => Plain,
            };
            (p, e)
        }
        else { (Plain, at + c.len_utf8()) };
        if part != Comment && !s[at..end].trim().is_empty() { solid = b[end - 1]; first = false; }
        // After a string or comment that spans lines, the current line is its last.
        if part != Plain && let Some(n) = s[at..end].rfind('\n') { line = at + n + 1; }
        before = s[at..end].chars().next_back().unwrap_or(before);
        out.add(part, end);
        // A label or bracket comes before a command.
        if l.flavour == Flavour::Cl && (before == ':' && !carried) { first = true; }
        at = end;
    }
}
fn known(l: &Language, w: &str) -> bool {
    if w.len() > 24 { return false; }
    let w = if l.any_case { w.to_ascii_lowercase() } else { w.to_string() };
    l.words.contains(&format!(" {w} "))
}
/// Where the comment starting here ends, if one does.
fn comment(l: &Language, s: &str, at: usize, before: char, first: bool) -> Option<usize> {
    let rest = &s[at..];
    if let Some((a, z)) = l.block && rest.starts_with(a) { return Some(past(s, at + a.len(), z)); }
    let mark = l.line.iter().find(|m| rest.starts_with(**m))?;
    // In these a # inside a word means something else, and ; only starts a line.
    let apart = match l.flavour { Flavour::Shell | Flavour::Keys => before.is_whitespace() && (*mark != ";" || first), _ => true };
    apart.then(|| end_of_line(s, at))
}
/// Where a string ends, from just inside it.
fn string(s: &str, mut at: usize, quote: &str, escapes: bool, spans: bool) -> usize {
    let b = s.as_bytes();
    while at < b.len() {
        if s.is_char_boundary(at) && s[at..].starts_with(quote) { return at + quote.len(); }
        if b[at] == b'\n' && !spans { return at; }
        at += if escapes && b[at] == b'\\' && at + 1 < b.len() && (spans || b[at + 1] != b'\n') { 2 } else { 1 };
    }
    s.len()
}
/// Where a name marked by the character before it ends: $variable, @annotation, #include.
fn sigil(l: &Language, s: &str, at: usize, c: char, first: bool, before: char, word_end: &dyn Fn(usize) -> usize) -> Option<usize> {
    let next = s[at + c.len_utf8()..].chars().next().unwrap_or(' ');
    let end = |from: usize| Some(word_end(from)).filter(|e| *e > from);
    match (l.flavour, c) {
        (Flavour::C, '#') if first => end(at + 1),
        (Flavour::Rust, '#') if matches!(next, '[' | '!') => Some(s[at..].find([']', '\n']).map_or(s.len(), |n| at + n + usize::from(s[at + n..].starts_with(']')))),
        (Flavour::C | Flavour::Python, '@') if !before.is_alphanumeric() => end(at + 1),
        (Flavour::Css, '@' | '#' | '.') => end(at + 1),
        (Flavour::Shell, '$') if matches!(next, '{' | '(') => if next == '{' { Some(s[at..].find(['}', '\n']).map_or(s.len(), |n| at + n + usize::from(s[at + n..].starts_with('}')))) } else { None },
        (Flavour::Shell | Flavour::Script, '$') => end(at + 1),
        (Flavour::Script, '@') => end(at + 1),
        (Flavour::Keys, '[') if first => Some(s[at..].find([']', '\n']).map_or(s.len(), |n| at + n + usize::from(s[at + n..].starts_with(']')))),
        (Flavour::Cl, '&' | '%') | (Flavour::Rpg, '%') => end(at + 1),
        (Flavour::Rpg, '*') if first && next == '*' => end(at + 2),
        (Flavour::Rpg, '/') if first => end(at + 1),
        _ => None,
    }
}
/// Whether a setting's name ends here or a little later on the line.
fn key(s: &str, at: usize) -> bool {
    let line = &s[at..end_of_line(s, at)];
    match line.find([':', '=']) { Some(n) => !line[..n].contains(['"', '\'', '#', '{', '[']) && (line[n..].starts_with('=') || line[n + 1..].is_empty() || line[n + 1..].starts_with([' ', '\t', '\r'])), None => false }
}

fn markup(s: &str, out: &mut Out) {
    let mut at = 0;
    while let Some(n) = s[at..].find(['<', '&']) {
        at += n;
        out.add(Plain, at);
        let rest = &s[at..];
        if rest.starts_with('&') {
            let n = rest[1..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '#')).map_or(rest.len(), |n| n + 1);
            at += if n > 1 && rest[n..].starts_with(';') { n + 1 } else { 1 };
            if at > out.at + 1 { out.add(Number, at); }
            continue;
        }
        if rest.starts_with("<!--") { at = past(s, at + 4, "-->"); out.add(Comment, at); continue; }
        if rest.starts_with("<![CDATA[") { at = past(s, at, "]]>"); out.add(Text, at); continue; }
        let lead = rest[1..].find(|c| !matches!(c, '/' | '?' | '!' | '%')).map_or(rest.len(), |n| n + 1);
        if !rest[lead..].starts_with(|c: char| c.is_alphabetic() || c == '_') { at += 1; continue; }
        let tag = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '.');
        let name = &rest[lead..lead + rest[lead..].find(|c| !tag(c)).unwrap_or(rest.len() - lead)];
        at += lead + name.len();
        out.add(Keyword, at);
        while let Some(c) = s[at..].chars().next() {
            let end = match c {
                '>' => { at += 1; out.add(Keyword, at); break; }
                '<' => break,
                '"' | '\'' => { at = string(s, at + 1, &s[at..at + 1], false, true); out.add(Text, at); continue; }
                '/' | '?' => { at += 1; out.add(Keyword, at); continue; }
                c if tag(c) => { at += s[at..].find(|c| !tag(c)).unwrap_or(s.len() - at); out.add(Name, at); continue; }
                c => at + c.len_utf8(),
            };
            out.add(Plain, end);
            at = end;
        }
        // What's inside these isn't markup.
        for t in ["script", "style"] {
            if !rest.starts_with("</") && name.eq_ignore_ascii_case(t) && !s[..at].ends_with("/>") {
                let close = format!("</{t}");
                let end = s.as_bytes()[at..].windows(close.len()).position(|w| w.eq_ignore_ascii_case(close.as_bytes())).map_or(s.len(), |n| at + n);
                for (p, r) in parts(&s[at..end], Syntax::Code(if t == "script" { &JS } else { &CSS })) { out.add(p, at + r.end); }
                at = end;
            }
        }
    }
}
fn markdown(s: &str, out: &mut Out) {
    let (mut at, mut fenced) = (0, false);
    for l in s.split_inclusive('\n') {
        let end = at + l.len();
        let t = l.trim_start();
        let fence = t.starts_with("```") || t.starts_with("~~~");
        if fence || fenced { out.add(Text, end); fenced ^= fence; }
        else if t.starts_with('#') { out.add(Keyword, end); }
        else if t.starts_with('>') { out.add(Comment, end); }
        else {
            // `Code`, in pairs.
            let mut from = at;
            while let Some(a) = s[from..end].find('`') { let Some(z) = s[from + a + 1..end].find('`') else { break }; out.add(Plain, from + a); from += a + z + 2; out.add(Text, from); }
            out.add(Plain, end);
        }
        at = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// What's coloured, as `part:text`.
    fn show(kind: &str, s: &str) -> String { parts(s, of_type(kind)).into_iter().filter(|p| p.0 != Plain).map(|(p, r)| format!("{}:{}", match p { Comment => "c", Text => "t", Number => "n", Name => "k", _ => "w" }, &s[r])).collect::<Vec<_>>().join("|") }
    #[test]
    fn common_languages() {
        assert_eq!(show("js", "const a = 'it\\'s'; // hi\nlet b = `x\ny` + 10;"), "w:const|t:'it\\'s'|c:// hi|w:let|t:`x\ny`|n:10");
        assert_eq!(show("json", "{\"a\": \"b\", \"n\": [1.5, true]}"), "k:\"a\"|t:\"b\"|k:\"n\"|n:1.5|w:true");
        assert_eq!(show("py", "@app.route\ndef f(x1):\n  \"\"\"a\n# b\"\"\"\n  return None # c"), "k:@app|w:def|t:\"\"\"a\n# b\"\"\"|w:return|w:None|c:# c");
        assert_eq!(show("sh", "if [ $# -gt 0 ]; then echo \"${HOME}\" $PATH a#b; fi # end"), "w:if|n:0|w:then|w:echo|t:\"${HOME}\"|k:$PATH|w:fi|c:# end");
        assert_eq!(show("c", "#include <a.h>\nint x = 0xFF; /* a\nb */"), "k:#include|w:int|n:0xFF|c:/* a\nb */");
        assert_eq!(show("rs", "#[test]\nfn f<'a>(c: &'a str) { 'x' == '\\n' }"), "k:#[test]|w:fn|k:'a|k:'a|w:str|t:'x'|t:'\\n'");
        assert_eq!(show("css", "a.b { color: #fff; /* x */ }"), "k:.b|k:#fff|c:/* x */");
        assert_eq!(show("sql", "select 'a' from t -- x"), "w:select|t:'a'|w:from|c:-- x");
    }
    #[test]
    fn settings_and_markup() {
        assert_eq!(show("cfg", "home = /QOpenSys/pkgs/bin\ninclude-system = true\n# note\n[part]"), "k:home |k:include-system |w:true|c:# note|k:[part]");
        assert_eq!(show("yaml", "name: it's\nurl: http://x:80\n- a: \"b\""), "k:name|k:url|n:80|t:\"b\"");
        assert_eq!(show("xml", "<!-- a --><b c=\"d\">x &amp; y</b>"), "c:<!-- a -->|w:<b|k:c|t:\"d\"|w:>|n:&amp;|w:</b>");
        assert_eq!(show("html", "<script>var a = '<b>';</script>"), "w:<script>var|t:'<b>'|w:</script>");
        assert_eq!(show("md", "# Hi\nuse `x` now\n```\na\n```\n"), "w:# Hi\n|t:`x`|t:```\na\n```\n");
    }
    #[test]
    fn ibm_i_languages() {
        assert_eq!(show("rpgle", "**free\ndcl-s total packed(11:2);\nif %eof(f) and a-b > 1; // x\n*inlr = *on;"), "k:**free|w:dcl-s|w:packed|n:11|n:2|w:if|k:%eof|w:and|n:1|c:// x|n:*inlr|n:*on");
        assert_eq!(show("RPGLE", "     C* old comment\n     C                   EVAL      X = 'it''s'\n      /COPY A"), "c:     C* old comment|w:EVAL|t:'it''s'|k:/COPY");
        assert_eq!(show("CLLE", "PGM\n  /* a */\n  DCL VAR(&A) TYPE(*CHAR) +\n    LEN(10)\nL1: CALL PGM(X)"), "w:PGM|c:/* a */|w:DCL|k:VAR|k:&A|k:TYPE|n:*CHAR|k:LEN|n:10|k:L1|w:CALL|k:PGM");
        assert_eq!(show("DSPF", "     A*  note\n     A            NAME          10A  B  5 10DSPATR(HI)"), "c:     A*  note|n:10|n:5|n:10|w:DSPATR");
        assert_eq!(show("CBLLE", "      * note\n           MOVE ZERO TO A-B."), "c:      * note|w:MOVE|w:ZERO|w:TO");
    }
    #[test]
    fn kinds_are_recognised() {
        let is = |n: &str, t: &str| match of_file(n, t) { Syntax::Code(l) => format!("{:?}", l.flavour), s => format!("{s:?}") };
        assert_eq!([is("A.PY", ""), is("run", "#!/usr/bin/env bash\n"), is("x", "<?xml version=\"1.0\"?>"), is("notes.txt", "a"), is("Makefile", ""), is("a.b.json", "")], ["Python", "Shell", "Markup", "Plain", "Shell", "Json"]);
    }
    /// Whatever it is given, nothing is lost, repeated or cut through a letter.
    #[test]
    fn everything_is_covered() {
        let bits = ["\"", "'", "`", "\\", "é", "\n", "/*", "*/", "//", "#", "$", "${", "<", ">", "</", "<!--", "&", "&a;", "*", "%", "@", "[", "a", "if", "1", " ", ":", "=", "-", "      *", "<script>", "'''", "🦀", "\u{85}"];
        let mut n = 12345u32;
        for kind in "sql xml md c java js go rs json css py sh php pl yml mk rpgle clle dspf cblle txt".split(' ') {
            for _ in 0..300 {
                let s: String = (0..30).map(|_| { n = n.wrapping_mul(1_103_515_245).wrapping_add(12345); bits[(n >> 16) as usize % bits.len()] }).collect();
                let p = parts(&s, of_type(kind));
                assert_eq!(p.iter().map(|p| &s[p.1.clone()]).collect::<String>(), s, "{kind}");
                assert!(p.windows(2).all(|w| w[0].1.end == w[1].1.start));
            }
        }
    }
}
