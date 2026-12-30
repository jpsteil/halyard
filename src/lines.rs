//! What an editor's shortcuts do to whole lines. Places in the text are bytes.
use std::ops::Range;

/// How to turn a line into a comment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Remark { Start(&'static str), Around(&'static str, &'static str), /// An asterisk in column 7, as in the old layouts.
    Seventh, Never }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op { Indent, Unindent, Comment, Duplicate, Delete, Up, Down, Break }

/// The lines a selection touches, without the last line break.
fn block(s: &str, sel: &Range<usize>) -> Range<usize> {
    let start = s[..sel.start].rfind('\n').map_or(0, |n| n + 1);
    // One that ends just before a line leaves that line out.
    let end = if sel.end > sel.start && s[..sel.end].ends_with('\n') { sel.end - 1 } else { sel.end };
    start..s[end..].find('\n').map_or(s.len(), |n| end + n)
}
/// Do `op` to the selection. Returns the new text and what's selected in it.
/// `tab` is one step of indentation.
pub fn change(s: &str, sel: Range<usize>, op: Op, tab: &str, remark: Remark) -> (String, Range<usize>) {
    let b = block(s, &sel);
    let lines = &s[b.clone()];
    let with = |new: &str, sel: Range<usize>| (format!("{}{new}{}", &s[..b.start], &s[b.end..]), sel);
    match op {
        Op::Break => {
            let lead: String = s[b.start..sel.start].chars().take_while(|c| matches!(c, ' ' | '\t')).collect();
            let at = sel.start + 1 + lead.len();
            (format!("{}\n{lead}{}", &s[..sel.start], &s[sel.end..]), at..at)
        }
        Op::Indent if sel.is_empty() => {
            // Blanks go up to the next stop.
            let add = if tab == "\t" { tab.to_string() } else { " ".repeat(tab.len() - s[b.start..sel.start].chars().count() % tab.len()) };
            let at = sel.start + add.len();
            (format!("{}{add}{}", &s[..sel.start], &s[sel.start..]), at..at)
        }
        Op::Indent => each(&with, lines, b.start, &sel, |l| if l.trim().is_empty() { l.into() } else { format!("{tab}{l}") }),
        Op::Unindent => each(&with, lines, b.start, &sel, |l| l.strip_prefix('\t').map(String::from).unwrap_or_else(|| l[l.bytes().take(tab.len().max(4)).take_while(|c| *c == b' ').count()..].into())),
        Op::Comment => comment(&with, lines, b.start, &sel, remark),
        Op::Duplicate => { let by = lines.len() + 1; with(&format!("{lines}\n{lines}"), sel.start + by..sel.end.min(b.end) + by) }
        Op::Delete => {
            let gone = if b.end < s.len() { b.start..b.end + 1 } else { b.start.saturating_sub(1)..b.end };
            let new = format!("{}{}", &s[..gone.start], &s[gone.end..]);
            let at = new[..gone.start.min(new.len())].rfind('\n').map_or(0, |n| n + 1);
            let at = if gone.start == b.start { b.start } else { at };
            (new, at..at)
        }
        Op::Up if b.start > 0 => {
            let above = s[..b.start - 1].rfind('\n').map_or(0, |n| n + 1);
            let by = b.start - above;
            (format!("{}{lines}\n{}{}", &s[..above], &s[above..b.start - 1], &s[b.end..]), sel.start - by..sel.end.min(b.end) - by)
        }
        Op::Down if b.end < s.len() => {
            let below = s[b.end + 1..].find('\n').map_or(s.len(), |n| b.end + 1 + n);
            let by = below - b.end;
            (format!("{}{}\n{lines}{}", &s[..b.start], &s[b.end + 1..below], &s[below..]), sel.start + by..sel.end.min(b.end) + by)
        }
        Op::Up | Op::Down => (s.into(), sel),
    }
}
type With<'a> = dyn Fn(&str, Range<usize>) -> (String, Range<usize>) + 'a;
/// Change each line. A selection grows to whole lines; a cursor stays by its text.
fn each(with: &With, lines: &str, start: usize, sel: &Range<usize>, f: impl Fn(&str) -> String) -> (String, Range<usize>) {
    let new = lines.split('\n').map(f).collect::<Vec<_>>().join("\n");
    let to = if sel.is_empty() {
        // What's after the cursor hasn't changed length, unless it was itself removed.
        let after = lines.len() - (sel.start - start);
        let mut at = new.len().saturating_sub(after);
        while !new.is_char_boundary(at) { at -= 1; }
        start + at..start + at
    } else { start..start + new.len() };
    with(&new, to)
}
fn comment(with: &With, lines: &str, start: usize, sel: &Range<usize>, remark: Remark) -> (String, Range<usize>) {
    let solid = || lines.split('\n').filter(|l| !l.trim().is_empty());
    let same = || with(lines, sel.clone());
    if solid().next().is_none() { return same(); }
    match remark {
        Remark::Never => same(),
        Remark::Seventh => {
            let seventh = |l: &str| l.char_indices().nth(6);
            let on = !solid().all(|l| seventh(l).is_some_and(|c| c.1 == '*'));
            each(with, lines, start, sel, |l| match seventh(l) {
                _ if l.trim().is_empty() => l.into(),
                Some((i, c)) if c == if on { ' ' } else { '*' } => format!("{}{}{}", &l[..i], if on { '*' } else { ' ' }, &l[i + 1..]),
                None if on => format!("{l:<6}*"),
                // Something else is there, such as a directive.
                _ => l.into(),
            })
        }
        Remark::Start(_) | Remark::Around(..) => {
            let (a, z) = match remark { Remark::Start(a) => (a, ""), Remark::Around(a, z) => (a, z), _ => unreachable!() };
            let off = solid().all(|l| l.trim().starts_with(a) && l.trim().ends_with(z) && l.trim().len() >= a.len() + z.len());
            let lead = |l: &str| l.len() - l.trim_start().len();
            let least = solid().map(lead).min().unwrap_or(0);
            each(with, lines, start, sel, |l| {
                if l.trim().is_empty() { return l.into(); }
                if !off { return format!("{}{a} {}{}{z}", &l[..least], &l[least..], if z.is_empty() { "" } else { " " }); }
                let t = &l.trim()[a.len()..l.trim().len() - z.len()];
                let t = t.strip_prefix(' ').unwrap_or(t);
                format!("{}{}", &l[..lead(l)], if z.is_empty() { t } else { t.strip_suffix(' ').unwrap_or(t) })
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// `[` and `]` mark the selection, or `|` the cursor.
    fn run(s: &str, op: Op, tab: &str, r: Remark) -> String {
        let (sel, plain) = match s.find('|') { Some(n) => (n..n, s.replace('|', "")), None => (s.find('[').unwrap()..s.find(']').unwrap() - 1, s.replace(['[', ']'], "")) };
        let (mut t, sel) = change(&plain, sel, op, tab, r);
        if sel.is_empty() { t.insert(sel.start, '|'); } else { t.insert(sel.end, ']'); t.insert(sel.start, '['); }
        t
    }
    #[test]
    fn whole_lines() {
        let r = |s, op| run(s, op, "    ", Remark::Never);
        assert_eq!((r("a\nb|b\nc", Op::Duplicate), r("a\nb|", Op::Duplicate)), ("a\nbb\nb|b\nc".into(), "a\nb\nb|".into()));
        assert_eq!((r("a\nb|b\nc", Op::Delete), r("a\nb|", Op::Delete), r("|a", Op::Delete), r("a\n|", Op::Delete)), ("a\n|c".into(), "|a".into(), "|".into(), "|a".into()));
        assert_eq!((r("a\nb|b\nc", Op::Up), r("a\nb|b\nc", Op::Down), r("a|\nb", Op::Up), r("a\nb|", Op::Down)), ("b|b\na\nc".into(), "a\nc\nb|b".into(), "a|\nb".into(), "a\nb|".into()));
        assert_eq!((r("x\n[a\nb\n]c", Op::Up), r("[a\nb\n]c", Op::Delete)), ("[a\nb]\nx\nc".into(), "|c".into()));
        assert_eq!((r("  é|x", Op::Break), r("  |", Op::Break), r(" |  a", Op::Break)), ("  é\n  |x".into(), "  \n  |".into(), " \n |  a".into()));
    }
    #[test]
    fn indenting() {
        let r = |s, op, t| run(s, op, t, Remark::Never);
        assert_eq!((r("ab|c", Op::Indent, "    "), r("a|", Op::Indent, "\t")), ("ab  |c".into(), "a\t|".into()));
        assert_eq!((r("[a\n\nb]", Op::Indent, "    "), r("[    a\n  b\n\tc]", Op::Unindent, "    "), r("    a|", Op::Unindent, "    "), r("  |  a", Op::Unindent, "    ")), ("[    a\n\n    b]".into(), "[a\nb\nc]".into(), "a|".into(), "|a".into()));
    }
    #[test]
    fn comments_go_on_and_off() {
        for (s, on, m) in [("[  a\n\n    b]", "[  // a\n\n  //   b]", Remark::Start("//")), ("  a|b", "  /* a|b */", Remark::Around("/*", "*/")), ("[     C   X]", "[     C*  X]", Remark::Seventh)] {
            let got = run(s, Op::Comment, "    ", m);
            assert_eq!(got.replace('|', ""), on.replace('|', ""));
            assert_eq!(run(&got, Op::Comment, "    ", m).replace('|', ""), s.replace('|', ""));
        }
        assert_eq!(run("[// a\nb]", Op::Comment, "", Remark::Start("//")), "[// // a\n// b]");
        assert_eq!(run("|      /COPY A", Op::Comment, "", Remark::Seventh).replace('|', ""), "      /COPY A");
    }
    #[test]
    fn nothing_breaks_on_odd_text() {
        let bits = ["é", "\n", " ", "\t", "//", "a", "*", "🦀", "/* ", " */"];
        let mut n = 7u32;
        let mut next = |most: usize| { n = n.wrapping_mul(1_103_515_245).wrapping_add(12345); (n >> 16) as usize % most };
        for _ in 0..4000 {
            let s: String = (0..next(14)).map(|_| bits[next(bits.len())]).collect();
            let at: Vec<usize> = s.char_indices().map(|c| c.0).chain([s.len()]).collect();
            let (a, b) = (at[next(at.len())], at[next(at.len())]);
            for op in [Op::Indent, Op::Unindent, Op::Comment, Op::Duplicate, Op::Delete, Op::Up, Op::Down, Op::Break] {
                for m in [Remark::Start("//"), Remark::Around("/*", "*/"), Remark::Seventh] {
                    let (t, r) = change(&s, a.min(b)..a.max(b), op, "    ", m);
                    assert!(t.get(r).is_some(), "{s:?} {op:?}");
                }
            }
        }
    }
}
