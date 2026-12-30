//! Keyboard shortcuts shared by the SQL, file and source editors.
use crate::lines::{self, Op, Remark};
use eframe::egui::{text::{CCursor, CCursorRange}, text_edit::TextEditState, *};
use std::ops::Range;

pub fn char_at(s: &str, byte: usize) -> usize { s[..byte.min(s.len())].chars().count() }
pub fn byte_at(s: &str, ch: usize) -> usize { s.char_indices().nth(ch).map_or(s.len(), |c| c.0) }

/// Shortcuts both editors have, for the list of them.
pub const LINES: [(&str, &str); 8] = [("Tab / Shift+Tab", "Indent / unindent"), ("Ctrl+/", "Comment or uncomment"), ("Ctrl+D", "Duplicate the line"), ("Ctrl+Shift+K", "Delete the line"), ("Alt+Up / Alt+Down", "Move the line"), ("Ctrl+Z / Ctrl+Y", "Undo / redo"), ("Ctrl+X, Ctrl+C, Ctrl+V", "Cut, copy, paste"), ("Ctrl+A", "Select everything")];
pub fn list(ui: &mut Ui, keys: &[(&str, &str)]) {
    Grid::new("shortcuts").num_columns(2).spacing(vec2(22.0, 5.0)).show(ui, |ui| for (k, what) in keys.iter().chain(&LINES) {
        ui.label(RichText::new(if cfg!(target_os = "macos") { k.replace("Ctrl", "Cmd") } else { k.to_string() }).monospace());
        super::theme::dim(ui, *what);
        ui.end_row();
    });
}

/// Replace all the text in an editor, in one step that can be undone.
pub fn put(ctx: &Context, id: Id, text: &mut String, new: String, to: Range<usize>) {
    let mut st = TextEditState::load(ctx, id).unwrap_or_default();
    let range = |s: &str, r: &Range<usize>| CCursorRange::two(CCursor::new(char_at(s, r.start)), CCursor::new(char_at(s, r.end)));
    let mut undo = st.undoer();
    undo.add_undo(&(st.cursor.char_range().unwrap_or_else(|| range(text, &(0..0))), text.clone()));
    let now = range(&new, &to);
    undo.add_undo(&(now, new.clone()));
    st.set_undoer(undo);
    st.cursor.set_char_range(Some(now));
    st.store(ctx, id);
    *text = new;
}
/// Handle the shortcuts for lines before the editor sees the keys. Returns
/// what to select if the text changed.
pub fn keys(ui: &Ui, id: Id, text: &mut String, tab: &str, remark: Remark) -> Option<Range<usize>> {
    if !ui.memory(|m| m.has_focus(id)) { return None; }
    let op = ui.input_mut(|i| {
        // Those with Shift or Alt first: the others would match them too.
        let keys = [(Modifiers::COMMAND | Modifiers::SHIFT, Key::K, Op::Delete), (Modifiers::SHIFT, Key::Tab, Op::Unindent), (Modifiers::ALT, Key::ArrowUp, Op::Up), (Modifiers::ALT, Key::ArrowDown, Op::Down),
            (Modifiers::COMMAND, Key::Slash, Op::Comment), (Modifiers::COMMAND, Key::D, Op::Duplicate), (Modifiers::NONE, Key::Tab, Op::Indent), (Modifiers::NONE, Key::Enter, Op::Break)];
        keys.into_iter().find(|k| i.consume_key(k.0, k.1)).map(|k| k.2)
    })?;
    let sel = TextEditState::load(ui.ctx(), id)?.cursor.char_range()?.as_sorted_char_range();
    let (new, to) = lines::change(text, byte_at(text, sel.start.0)..byte_at(text, sel.end.0), op, tab, remark);
    if new == *text { return None; }
    put(ui.ctx(), id, text, new, to.clone());
    Some(to)
}
