//! Finding text in the SPOOL file that's open. All of it is here already, so nothing is asked of the system.
use super::*;
use std::ops::Range;

/// One match: its page, its line there, and where in the line.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Hit { page: usize, line: usize, at: Range<usize> }
#[derive(Default)]
pub(super) struct Find { text: String, hits: Vec<Hit>, /// Which match was gone to.
    now: Option<usize>, /// Scroll to it.
    jump: bool }
/// More than this many matches help nobody.
const MOST: usize = 10_000;

pub(super) fn hits(pages: &[String], want: &str) -> Vec<Hit> {
    let plain = want.is_ascii();
    // Quick to rule out, as nearly every line of a long report is.
    let may = |l: &str| !plain || !l.is_ascii() || l.as_bytes().windows(want.len().max(1)).any(|w| w.eq_ignore_ascii_case(want.as_bytes()));
    if want.is_empty() { return vec![]; }
    pages.iter().enumerate().flat_map(|(page, t)| t.lines().enumerate().filter(|(_, l)| may(l)).flat_map(move |(line, l)| crate::ui::sql::matches(l, want).into_iter().map(move |at| Hit { page, line, at }))).take(MOST).collect()
}

impl Find { pub(super) fn look_for(&mut self, text: String) { self.text = text; } }
impl HostTab {
    /// Look again, in other pages or for other text.
    pub(super) fn look(&mut self) { self.find.hits = hits(&self.pages, &self.find.text); self.find.now = None; }
    fn go_to(&mut self, n: usize) { if let Some(h) = self.find.hits.get(n) { self.page = h.page; self.find.now = Some(n); self.find.jump = true; } }
    /// The next or previous match, starting over at the end. The first time, from the page on screen.
    pub(super) fn seek(&mut self, back: bool) {
        let v = &self.find.hits;
        let Some(last) = v.len().checked_sub(1) else { return };
        // Turning pages by hand moves the starting point too.
        let n = match self.find.now.filter(|n| v[*n].page == self.page) {
            Some(n) if back => n.checked_sub(1).unwrap_or(last),
            Some(n) => if n == last { 0 } else { n + 1 },
            None if back => v.iter().rposition(|h| h.page < self.page).unwrap_or(last),
            None => v.iter().position(|h| h.page >= self.page).unwrap_or(0),
        };
        self.go_to(n);
    }
    pub(super) fn find_bar(&mut self, ui: &mut Ui) {
        let id = ui.scope_id().with("find");
        let (mut next, mut back) = (false, false);
        if !self.confirm && self.print.is_none() && self.change.is_none() && self.inbox.is_none() {
            ui.input_mut(|i| { back = i.consume_key(Modifiers::SHIFT, Key::F3); next = i.consume_key(Modifiers::NONE, Key::F3); });
            if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) { ui.memory_mut(|m| m.request_focus(id)); }
        }
        ui.horizontal_wrapped(|ui| {
            let r = ui.add(TextEdit::singleline(&mut self.find.text).id(id).hint_text("Find in this file").desired_width(180.0).margin(vec2(10.0, 7.0))).on_hover_text(if cfg!(target_os = "macos") { "Cmd+F" } else { "Ctrl+F" });
            if r.changed() { self.look(); self.seek(false); }
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) { if ui.input(|i| i.modifiers.shift) { back = true; } else { next = true; } r.request_focus(); }
            if self.find.text.is_empty() { return; }
            let some = !self.find.hits.is_empty();
            back |= icons::hinted(ui, some, Icon::Previous, "Previous match", "Shift+F3").clicked();
            next |= icons::hinted(ui, some, Icon::Next, "Next match", "F3").clicked();
            if back || next { self.seek(back); }
            let n = self.find.hits.len();
            let all = if n == MOST { format!("the first {}", commas(n as u64)) } else { commas(n as u64) };
            theme::dim(ui, match self.find.now { _ if n == 0 => "Not found".into(), Some(i) => format!("{} of {all}", commas(i as u64 + 1)), None if n == 1 => "1 match".into(), None => format!("{all} matches") });
        });
    }
    /// The page on screen, with its matches marked.
    pub(super) fn spool_page(&mut self, ui: &mut Ui) {
        let f = &self.find;
        let first = f.hits.partition_point(|h| h.page < self.page);
        let marks: Vec<Mark> = f.hits[first..].iter().take_while(|h| h.page == self.page).enumerate().map(|(i, h)| Mark { line: h.line, at: h.at.clone(), now: f.now == Some(first + i) }).collect();
        if let Some(t) = self.pages.get(self.page) { code(ui, t, &marks, f.jump); self.find.jump = false; }
    }
    #[cfg(test)]
    pub fn found(&self) -> (usize, Option<usize>, usize) { (self.find.hits.len(), self.find.now, self.page) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_in_every_page_whatever_the_case() {
        let p = ["Total  10\nother".to_string(), String::new(), "é TOTAL total".to_string()];
        let at = |page, line, at| Hit { page, line, at };
        assert_eq!(hits(&p, "total"), [at(0, 0, 0..5), at(2, 0, 3..8), at(2, 0, 9..14)]);
        assert_eq!(hits(&p, "É"), [at(2, 0, 0..2)]);
        assert!(hits(&p, "").is_empty() && hits(&p, "a longer line than any of these").is_empty());
        assert_eq!(hits(&["x".repeat(MOST + 5)], "x").len(), MOST);
    }
}
