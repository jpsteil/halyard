//! Terminal macros: recorded steps, and playing them back safely.
use crate::term::screen::Screen;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Step {
    /// Go on only when this screen is showing.
    Screen(String),
    Type(String), Paste(String),
    /// A command, as named in `keys`.
    Key(String),
    /// Row and column, from 0.
    Cursor(usize, usize),
    /// Hidden input is never recorded; the user types it each time.
    Hidden,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Macro { pub name: String, pub steps: Vec<Step> }
impl Macro {
    /// The steps in words.
    pub fn describe(&self) -> String {
        let label = |c: &str| super::keys::commands().into_iter().find(|x| x.0 == c).map_or(c.to_string(), |x| x.1);
        self.steps.iter().map(|s| match s {
            Step::Screen(h) => format!("Wait for \"{h}\""), Step::Type(t) => format!("Type \"{t}\""), Step::Paste(t) => format!("Paste {} characters", t.chars().count()),
            Step::Key(k) => label(k), Step::Cursor(r, c) => format!("Cursor to row {}, column {}", r + 1, c + 1), Step::Hidden => "You type the hidden value".into(),
        }).collect::<Vec<_>>().join("\n")
    }
}

/// What identifies a screen: its first line of text, without numbers, which
/// may be a date or time.
pub fn heading(s: &Screen) -> String {
    let first = (0..s.rows).map(|r| s.row_text(r)).find(|t| !t.trim().is_empty()).unwrap_or_default();
    first.chars().filter(|c| !c.is_ascii_digit()).collect::<String>().split_whitespace().filter(|w| w.chars().any(char::is_alphanumeric)).collect::<Vec<_>>().join(" ")
}
/// Whether typing at the cursor is hidden, as for a password.
pub fn hidden_here(s: &Screen) -> bool { s.styles().get(s.cursor).is_some_and(|x| x.hidden) }
/// Pasted lines can run on into other fields, so any hidden one counts.
pub fn hidden_anywhere(s: &Screen) -> bool { let v = s.styles(); s.fields.iter().any(|f| !f.bypass() && v.get(f.start).is_some_and(|x| x.hidden)) }

#[derive(Default)]
pub struct Recorder { pub steps: Vec<Step>, /// The next step may be on another screen.
    moved: bool }
impl Recorder {
    pub fn start() -> Recorder { Recorder { steps: vec![], moved: true } }
    /// Note a step, given the screen it's about to act on.
    pub fn add(&mut self, s: &Screen, step: Step, moves: bool) {
        if std::mem::replace(&mut self.moved, moves) { self.steps.push(Step::Screen(heading(s))); }
        match (self.steps.last_mut(), step) {
            (Some(Step::Type(t)), Step::Type(n)) => t.push_str(&n),
            (Some(Step::Hidden), Step::Hidden) => {}
            (Some(l @ Step::Cursor(..)), n @ Step::Cursor(..)) => *l = n,
            (_, n) => self.steps.push(n),
        }
    }
}

/// How long to wait for the expected screen once the keyboard is free.
const PATIENCE: Duration = Duration::from_secs(10);
#[derive(Debug, PartialEq)]
pub enum Next { Wait, Do(Step), /// The user has something to type.
    Pause, Done, Stop(String) }
pub struct Player { /// What hidden steps type, when nobody is there to do it.
    hidden: Option<VecDeque<String>>, pub name: String, steps: VecDeque<Step>, since: Instant, begun: bool, pub paused: bool }
impl Player {
    pub fn new(m: &Macro) -> Player { Player { hidden: None, name: m.name.clone(), steps: m.steps.clone().into(), since: Instant::now(), begun: false, paused: false } }
    /// Play with nobody watching: never stop to ask, and give the first screen time to appear.
    pub fn unattended(m: &Macro, hidden: Vec<String>) -> Player { Player { hidden: Some(hidden.into()), begun: true, ..Player::new(m) } }
    /// Whether Reset comes next, which is the only step that can follow an error. Takes it if so.
    pub fn resets(&mut self) -> bool { !self.paused && matches!(self.steps.front(), Some(Step::Key(k)) if k == "reset") && self.steps.pop_front().is_some() }
    /// What to do now that the keyboard is free.
    pub fn next(&mut self, s: &Screen) -> Next {
        if self.paused { return Next::Pause; }
        match self.steps.pop_front() {
            None => Next::Done,
            Some(Step::Screen(h)) if heading(s) == h => { self.begun = true; self.since = Instant::now(); self.next(s) }
            Some(Step::Screen(h)) => {
                if !self.begun { return Next::Stop(format!("This macro starts on \"{h}\"")); }
                if self.since.elapsed() > PATIENCE { return Next::Stop(format!("Macro stopped: it expected \"{h}\"")); }
                self.steps.push_front(Step::Screen(h));
                Next::Wait
            }
            Some(Step::Hidden) if self.hidden.is_some() => match self.hidden.as_mut().and_then(VecDeque::pop_front) {
                // A password must never land where it can be read.
                Some(_) if !hidden_here(s) => Next::Stop("Macro stopped: the cursor wasn't in a hidden field, so the hidden value wasn't typed".into()),
                Some(v) => { self.since = Instant::now(); Next::Do(Step::Type(v)) }
                None => Next::Stop("Macro stopped: it needs a hidden value that wasn't given".into()),
            },
            Some(Step::Hidden) if self.steps.is_empty() => Next::Done,
            Some(Step::Hidden) => { self.paused = true; Next::Pause }
            Some(x) => { self.since = Instant::now(); Next::Do(x) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ebcdic::encode;
    fn screen(title: &str) -> Screen { let mut s = Screen::default(); let b = encode(title); s.cells[83..83 + b.len()].copy_from_slice(&b); s }
    #[test]
    fn recording_joins_typing_and_notes_screens() {
        let (a, b) = (screen("Main Menu  12/28/26 09:30"), screen("Orders"));
        assert_eq!(heading(&a), "Main Menu");
        let mut r = Recorder::start();
        for c in ["1", "2"] { r.add(&a, Step::Type(c.into()), false); }
        r.add(&a, Step::Key("enter".into()), true);
        r.add(&b, Step::Hidden, false);
        r.add(&b, Step::Hidden, false);
        r.add(&b, Step::Key("f3".into()), true);
        let want = vec![Step::Screen("Main Menu".into()), Step::Type("12".into()), Step::Key("enter".into()), Step::Screen("Orders".into()), Step::Hidden, Step::Key("f3".into())];
        assert_eq!(r.steps, want);
        let m = Macro { name: "x".into(), steps: want };
        assert_eq!(serde_json::from_str::<Macro>(&serde_json::to_string(&m).unwrap()).unwrap(), m);

        let mut p = Player::new(&m);
        assert_eq!(p.next(&b), Next::Stop("This macro starts on \"Main Menu\"".into()));
        let mut p = Player::new(&m);
        assert_eq!((p.next(&a), p.next(&a), p.next(&a), p.next(&b), p.next(&b)), (Next::Do(Step::Type("12".into())), Next::Do(Step::Key("enter".into())), Next::Wait, Next::Pause, Next::Pause));
        p.paused = false;
        assert_eq!((p.next(&b), p.next(&b)), (Next::Do(Step::Key("f3".into())), Next::Done));
        // The wrong screen never gets the next step.
        let mut p = Player::new(&m);
        (p.next(&a), p.next(&a));
        p.since = Instant::now().checked_sub(PATIENCE * 2).unwrap();
        assert!(matches!(p.next(&a), Next::Stop(_)));
    }
}
