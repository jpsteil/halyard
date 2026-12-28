//! What the terminal's keys do. The user's choices override the usual ones.
use super::terminal::Act;
use crate::term::stream::Aid;
use eframe::egui::{Key, Modifiers};
use std::collections::BTreeMap;

/// The user's changes: a key combination to a command, or to nothing.
pub type Map = BTreeMap<String, String>;

#[derive(Clone, Debug, PartialEq)]
pub enum Do { Act(Act), Reset, Attention, SystemRequest, Macro(String) }

const COMMANDS: [(&str, &str); 26] = [
    ("enter", "Enter"), ("field-exit", "Field Exit"), ("field-minus", "Field Minus"), ("dup", "Dup"), ("reset", "Reset"), ("attention", "Attention"), ("system-request", "System Request"),
    ("page-up", "Page Up (Roll Down)"), ("page-down", "Page Down (Roll Up)"), ("help", "Help"), ("print", "Print screen on host"), ("clear", "Clear"), ("tab", "Next field"), ("back-tab", "Previous field"),
    ("home", "Home"), ("end", "End of field"), ("up", "Cursor up"), ("down", "Cursor down"), ("left", "Cursor left"), ("right", "Cursor right"), ("backspace", "Backspace"), ("delete", "Delete"),
    ("insert", "Insert"), ("erase-eof", "Erase to end of field"), ("erase-input", "Erase all input"), ("copy", "Copy")];
const USUAL: [(&str, &str); 24] = [
    ("Enter", "enter"), ("Ctrl+Enter", "field-exit"), ("Ctrl+Minus", "field-minus"), ("Ctrl+D", "dup"), ("Ctrl+R", "reset"), ("LeftCtrl", "reset"), ("RightCtrl", "reset"), ("Escape", "attention"), ("Shift+Escape", "system-request"),
    ("PageUp", "page-up"), ("PageDown", "page-down"), ("Tab", "tab"), ("Shift+Tab", "back-tab"), ("Home", "home"), ("End", "end"), ("Up", "up"), ("Down", "down"), ("Left", "left"), ("Right", "right"),
    ("Backspace", "backspace"), ("Delete", "delete"), ("Insert", "insert"), ("Ctrl+Delete", "erase-eof"), ("Ctrl+Insert", "copy")];

/// Every command except macros, as (name in settings, label).
pub fn commands() -> Vec<(String, String)> {
    let f = (1..=24).map(|n| (format!("f{n}"), format!("F{n}")));
    COMMANDS.iter().map(|(a, b)| (a.to_string(), b.to_string())).chain(f).collect()
}
/// F1 to F12, shifted for the next twelve, and F13 to F24 where a keyboard has them.
fn usual_function(chord: &str) -> Option<u8> {
    let (shift, k) = chord.strip_prefix("Shift+").map_or((false, chord), |k| (true, k));
    let n: u8 = k.strip_prefix('F')?.parse().ok()?;
    if shift { (1..=12).contains(&n).then_some(n + 12) } else { (1..=24).contains(&n).then_some(n) }
}
fn usual(chord: &str) -> Option<String> {
    USUAL.iter().find(|u| u.0 == chord).map(|u| u.1.to_string()).or_else(|| usual_function(chord).map(|n| format!("f{n}")))
}
fn exact(map: &Map, chord: &str) -> Option<String> { map.get(chord).cloned().or_else(|| usual(chord)) }
/// The command for a key combination.
pub fn lookup(map: &Map, chord: &str) -> Option<String> {
    // Shift by itself changes nothing, unless it was given a meaning.
    exact(map, chord).or_else(|| chord.strip_prefix("Shift+").filter(|k| usual_function(k).is_none()).and_then(|k| exact(map, k))).filter(|c| !c.is_empty())
}
/// The key combinations that run a command.
pub fn chords(map: &Map, command: &str) -> Vec<String> {
    let f = (1..=24u8).map(|n| format!("F{n}")).chain((1..=12u8).map(|n| format!("Shift+F{n}")));
    let mut v: Vec<String> = USUAL.iter().map(|u| u.0.to_string()).chain(f).filter(|c| !map.contains_key(c) && usual(c).is_some_and(|u| u == command)).collect();
    v.extend(map.iter().filter(|m| m.1 == command).map(|m| m.0.clone()));
    v
}
/// The first combination, for a menu.
pub fn shown(map: &Map, command: &str) -> String { chords(map, command).first().map(|c| pretty(c)).unwrap_or_default() }
pub fn pretty(chord: &str) -> String { match chord { "LeftCtrl" => "Left Ctrl".into(), "RightCtrl" => "Right Ctrl".into(), c => c.replace("PageUp", "Page Up").replace("PageDown", "Page Down").replace("Escape", "Esc").replace("Minus", "-") } }
/// Give a combination a command, replacing what it did.
pub fn assign(map: &mut Map, chord: &str, command: &str) {
    if usual(chord).as_deref() == Some(command) { map.remove(chord); } else { map.insert(chord.into(), command.into()); }
}
/// Make a combination do nothing.
pub fn unassign(map: &mut Map, chord: &str) { if usual(chord).is_some() { map.insert(chord.into(), String::new()); } else { map.remove(chord); } }

pub fn chord(key: Key, m: Modifiers) -> String {
    let mut s = String::new();
    for (on, name) in [(m.ctrl, "Ctrl+"), (m.alt, "Alt+"), (m.shift, "Shift+")] { if on { s += name; } }
    s + key.name()
}
/// Whether pressing this also types something, so it can't be a command by itself.
pub fn types(key: Key) -> bool {
    use Key::*;
    !(matches!(key, Enter | Escape | Tab | Backspace | Insert | Delete | Home | End | PageUp | PageDown | ArrowUp | ArrowDown | ArrowLeft | ArrowRight) || usual_function(key.name()).is_some())
}

pub fn act(command: &str) -> Option<Do> {
    if let Some(m) = command.strip_prefix("macro:") { return Some(Do::Macro(m.into())); }
    if let Some(n) = command.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=24).contains(n)) { return Some(Do::Act(Act::Send(Aid::F(n)))); }
    Some(Do::Act(match command {
        "reset" => return Some(Do::Reset), "attention" => return Some(Do::Attention), "system-request" => return Some(Do::SystemRequest),
        "enter" => Act::Send(Aid::Enter), "page-up" => Act::Send(Aid::PageUp), "page-down" => Act::Send(Aid::PageDown), "help" => Act::Send(Aid::Help), "print" => Act::Send(Aid::Print), "clear" => Act::Send(Aid::Clear),
        "field-exit" => Act::FieldExit, "field-minus" => Act::FieldMinus, "dup" => Act::Dup, "tab" => Act::Tab, "back-tab" => Act::BackTab, "home" => Act::Home, "end" => Act::End,
        "up" => Act::Move(-1, 0), "down" => Act::Move(1, 0), "left" => Act::Move(0, -1), "right" => Act::Move(0, 1), "backspace" => Act::Back, "delete" => Act::Del, "insert" => Act::Insert,
        "erase-eof" => Act::EraseEof, "erase-input" => Act::EraseInput, "copy" => Act::Copy,
        _ => return None,
    }))
}
/// The command that does this, for recording.
pub fn command_for(a: &Act) -> Option<String> { commands().into_iter().map(|c| c.0).find(|c| act(c).is_some_and(|d| d == Do::Act(a.clone()))) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn usual_keys_and_changes() {
        let mut m = Map::new();
        let get = |m: &Map, c: &str| lookup(m, c).unwrap_or_default();
        assert_eq!((get(&m, "Shift+F3"), get(&m, "F13"), get(&m, "Shift+Up"), get(&m, "Ctrl+Tab"), get(&m, "Shift+F13")), ("f15".into(), "f13".into(), "up".into(), "".into(), "".into()));
        assign(&mut m, "RightCtrl", "enter");
        assign(&mut m, "Alt+M", "macro:Sign on");
        unassign(&mut m, "Escape");
        assert_eq!((get(&m, "RightCtrl"), get(&m, "LeftCtrl"), get(&m, "Escape"), get(&m, "Alt+M")), ("enter".into(), "reset".into(), "".into(), "macro:Sign on".into()));
        assert_eq!((chords(&m, "enter"), chords(&m, "reset"), chords(&m, "attention")), (vec!["Enter".to_string(), "RightCtrl".into()], vec!["Ctrl+R".to_string(), "LeftCtrl".into()], vec![]));
        // Putting everything back leaves nothing to save.
        assign(&mut m, "RightCtrl", "reset");
        assign(&mut m, "Escape", "attention");
        unassign(&mut m, "Alt+M");
        assert!(m.is_empty());
    }
    #[test]
    fn every_command_and_key_is_real() {
        for (c, _) in commands() { assert!(act(&c).is_some(), "{c}"); }
        for (k, c) in USUAL {
            assert!(act(c).is_some(), "{c}");
            if !k.ends_with("tCtrl") { assert!(Key::ALL.iter().any(|x| x.name() == k.rsplit('+').next().unwrap()), "{k}"); }
        }
        assert_eq!(command_for(&Act::Send(Aid::F(7))).as_deref(), Some("f7"));
        assert_eq!(chord(Key::F3, Modifiers::CTRL | Modifiers::SHIFT), "Ctrl+Shift+F3");
        assert!(types(Key::A) && types(Key::Space) && types(Key::Minus) && !types(Key::F5) && !types(Key::Tab));
    }
}
