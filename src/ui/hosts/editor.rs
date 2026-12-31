//! Editing an IFS file or a source member, in place of its tab's list.
use super::{super::{icons::Style, typing::{self, byte_at}}, *};
use crate::{host::source::{Member, Source}, outline::{self, SECTIONS}, syntax::{self, Part}, term::screen::Color, text::{encoding_name, FileText, ENCODINGS}};

/// The largest file to edit. Bigger ones can still be downloaded.
const MOST: u64 = 2 << 20;

/// What is being edited, as it was last read.
#[derive(Clone)]
pub enum Doc { File(String, FileText), Member(Source) }
#[derive(Clone)]
pub enum Target { File(String, Option<u64>), Member(Member) }
impl Doc { fn title(&self) -> String { match self { Doc::File(p, _) => leaf(p).into(), Doc::Member(s) => s.member.title() } } }

#[derive(PartialEq)]
enum Question { Leave, Conflict }
pub struct Editor { pub(super) doc: Doc, text: String, saved: String, /// Waiting for the system.
    saving: bool, wrong: Option<String>, question: Option<Question>, find: String, swap: String, /// The row for replacing is open.
    replacing: bool, /// A line number being typed, to go there.
    line: Option<String>, said: Option<String>, /// What's selected, and the match last found, in characters.
    sel: (usize, usize), hit: Option<(usize, usize)>, /// Select this and scroll to it.
    jump: Option<(usize, usize)>, /// Scroll it to the top, not just into view.
    high: bool, at: usize, pub(super) focus: bool, pub(super) compile: super::compile::Compiling, /// The text as last coloured, and with what.
    painted: Option<(theme::Palette, std::sync::Arc<text::LayoutJob>)>, /// The outline, and the text it's of.
    outline: Option<(String, Vec<outline::Entry>)> }
fn hidden() -> Id { Id::unique("no-outline") }
/// Whether the outline is turned off, for every editor.
pub fn no_outline(ctx: &Context) -> Option<bool> { ctx.data(|d| d.get_temp(hidden())) }
pub fn set_no_outline(ctx: &Context, off: bool) { ctx.data_mut(|d| d.insert_temp(hidden(), off)); }
impl Editor {
    pub fn new(doc: Doc, text: String) -> Editor { Editor { doc, saved: text.clone(), text, saving: false, wrong: None, question: None, find: String::new(), swap: String::new(), replacing: false, line: None, said: None, sel: (0, 0), hit: None, jump: Some((0, 0)), high: false, at: 0, focus: true, compile: Default::default(), painted: None, outline: None } }
    pub fn title(&self) -> String { self.doc.title() }
    /// Only the name, and where it is as well.
    pub fn short(&self) -> String { match &self.doc { Doc::File(p, _) => leaf(p).into(), Doc::Member(s) => s.member.member.clone() } }
    pub fn full(&self) -> String { match &self.doc { Doc::File(p, _) => p.clone(), Doc::Member(s) => s.member.title() } }
    pub fn unsaved(&self) -> bool { self.text != self.saved }
    pub fn failed(&mut self, e: String) { self.saving = false; self.compile.failed(); self.wrong = Some(e); }
    pub fn stored(&mut self, doc: Doc) { self.doc = doc; self.saved.clone_from(&self.text); self.saving = false; }
    pub fn conflict(&mut self) { self.saving = false; self.compile.failed(); self.question = Some(Question::Conflict); }
    /// Line and column of the cursor, from 1.
    pub fn place(&self) -> (usize, usize) { let (mut l, mut c) = (1, 1); for ch in self.text.chars().take(self.at) { if ch == '\n' { l += 1; c = 1; } else { c += 1; } } (l, c) }
    /// Where the text looked for is, ignoring upper and lower case.
    fn hits(&self) -> Vec<usize> {
        let low = |s: &str| s.chars().map(|c| c.to_ascii_lowercase()).collect::<Vec<char>>();
        let (all, want) = (low(&self.text), low(&self.find));
        let (mut v, mut at) = (vec![], 0);
        if want.is_empty() { return v; }
        while at + want.len() <= all.len() { if all[at..].starts_with(&want) { v.push(at); at += want.len(); } else { at += 1; } }
        v
    }
    /// Go to the match after or before what's selected, starting over at the end.
    fn seek(&mut self, back: bool) {
        if self.find.is_empty() { return; }
        let v = self.hits();
        let to = if back { v.iter().rposition(|i| *i < self.sel.0).or(v.len().checked_sub(1)) } else { v.iter().position(|i| *i >= self.sel.1).or((!v.is_empty()).then_some(0)) };
        match to {
            Some(n) => { let r = (v[n], v[n] + self.find.chars().count()); (self.jump, self.hit, self.sel, self.at) = (Some(r), Some(r), r, r.0); self.said = Some(format!("{} of {}", n + 1, v.len())); }
            None => { self.hit = None; self.said = Some("Not found".into()); }
        }
    }
    /// Replace the match that's selected and go to the next, or replace them all.
    fn replace(&mut self, ctx: &Context, id: Id, all: bool) {
        let n = self.find.chars().count();
        let v: Vec<usize> = self.hits().into_iter().filter(|i| all || self.sel == (*i, i + n)).collect();
        if v.is_empty() { return self.seek(false); }
        let (mut new, mut at, mut to) = (String::new(), 0, 0);
        for i in &v {
            let from = byte_at(&self.text, *i);
            new.push_str(&self.text[at..from]);
            new.push_str(&self.swap);
            (at, to) = (from + self.find.len(), new.len());
        }
        new.push_str(&self.text[at..]);
        let c = typing::char_at(&new, to);
        typing::put(ctx, id, &mut self.text, new, to..to);
        (self.sel, self.jump, self.hit) = ((c, c), Some((c, c)), None);
        if all { self.said = Some(format!("Replaced {}", v.len())); } else { self.seek(false); }
    }
    /// Go to the start of a line, from 1.
    fn go_to(&mut self, line: usize) { let c = self.text.split_inclusive('\n').take(line.max(1) - 1).map(|l| l.chars().count()).sum(); (self.jump, self.sel, self.focus) = (Some((c, c)), (c, c), true); }
    pub(super) fn go_to_column(&mut self, line: usize, column: usize) {
        self.go_to(line);
        let long = self.text.split('\n').nth(line.max(1) - 1).map_or(0, |l| l.chars().count());
        let c = self.sel.0 + column.saturating_sub(1).min(long);
        (self.jump, self.sel) = (Some((c, c)), (c, c));
    }
    /// What the member declares, beside its text. A click goes there.
    fn outline(&mut self, ui: &mut Ui, layout: outline::Layout) {
        if self.outline.as_ref().is_none_or(|o| o.0 != self.text) { self.outline = Some((self.text.clone(), outline::of(&self.text, layout))); }
        let p = palette(ui.ctx());
        let here = self.place().0;
        let mut to = None;
        let most = (ui.available_width() * 0.45).max(140.0);
        Panel::right(ui.scope_id().with("outline")).default_size(240.0).min_size(140.0).max_size(most).frame(Frame::new().fill(p.side).inner_margin(12)).show(ui, |ui| {
            let list = self.outline.as_ref().map_or(&[][..], |o| &o.1);
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                if list.is_empty() { theme::dim(ui, "Nothing is declared here yet"); }
                // Where the cursor is: the last thing declared before it.
                let at = list.iter().rposition(|e| e.line <= here);
                ui.spacing_mut().item_spacing.y = 1.0;
                for (section, title) in SECTIONS {
                    let n = list.iter().filter(|e| e.section == section).count();
                    if n == 0 { continue; }
                    CollapsingHeader::new(RichText::new(format!("{title} ({n})")).color(p.dim)).id_salt(title).default_open(true).show(ui, |ui| {
                        for (i, e) in list.iter().enumerate().filter(|e| e.1.section == section) {
                            let mut job = text::LayoutJob::default();
                            let font = FontId::monospace(13.0);
                            job.append(&e.name, 0.0, TextFormat::simple(font.clone(), p.text));
                            if let Some(w) = &e.within { job.append(&format!("  {w}"), 0.0, TextFormat::simple(font, p.dim)); }
                            let r = ui.add(Button::selectable(at == Some(i), job).truncate()).on_hover_text(match &e.within { Some(w) => format!("{} in {w}, line {}", e.name, e.line), None => format!("{}, line {}", e.name, e.line) });
                            if r.clicked() { to = Some(e.line); }
                        }
                    });
                }
            });
        });
        if let Some(l) = to { self.go_to(l); self.high = true; self.hit = None; }
    }
    #[cfg(test)]
    pub fn retype(&mut self, kind: &str) { if let Doc::Member(s) = &mut self.doc { s.member.kind = kind.into(); } }
    #[cfg(test)]
    pub fn text(&mut self) -> &mut String { &mut self.text }
    #[cfg(test)]
    pub fn asks(&self) -> bool { self.question.is_some() }
    #[cfg(test)]
    pub fn wrong(&self) -> Option<&str> { self.wrong.as_deref() }
}

/// Colouring something bigger on every keystroke would lag.
const MOST_COLOURED: usize = 500_000;
fn colours(s: &str, kind: syntax::Syntax, p: &theme::Palette, font: &FontId) -> text::LayoutJob {
    let mut job = text::LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    for (part, r) in syntax::parts(s, if s.len() > MOST_COLOURED { syntax::Syntax::Plain } else { kind }) {
        let color = match part { Part::Plain => p.text, Part::Comment => p.dim, Part::Text => p.host(Color::Green), Part::Number => p.host(Color::Turquoise), Part::Name => p.host(Color::Yellow), Part::Keyword => p.host(Color::Blue) };
        job.append(&s[r], 0.0, TextFormat::simple(font.clone(), color));
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Typing in the largest file that's coloured must not lag.
    #[test]
    fn colouring_keeps_the_text_and_is_quick() {
        let s = "     C                   EVAL      X = 'a' + %char(12)  // é\n".repeat(MOST_COLOURED / 64);
        let began = std::time::Instant::now();
        let j = colours(&s, syntax::of_type("RPGLE"), &theme::DARK, &FontId::monospace(14.0));
        println!("{} bytes, {} sections, {:?}", s.len(), j.sections.len(), began.elapsed());
        assert!(j.text == s && j.sections.len() > 10_000);
        assert_eq!(colours(&s.repeat(2), syntax::of_type("RPGLE"), &theme::DARK, &FontId::monospace(14.0)).sections.len(), 1);
    }
}

impl Worker {
    fn whole(&mut self, path: &str, size: Option<u64>) -> Result<Vec<u8>, Error> {
        let large = || Error::Host("Files over 2 MB can't be edited here. Download it instead.".into());
        if size.is_some_and(|n| n > MOST) { return Err(large()); }
        let mut v = vec![];
        self.files()?.read(path, size, |b| { v.extend_from_slice(b); Ok(v.len() as u64 <= MOST) })?;
        if v.len() as u64 > MOST { Err(large()) } else { Ok(v) }
    }
    /// A database connection of its own, so nothing left open can lock the member.
    pub(super) fn alone(&self) -> Result<Database, Error> {
        let (l, g, n) = self.login.as_ref().ok_or(Error::Host("Sign on first".into()))?;
        g.using(|| Database::connect(l, *n)).map_err(|e| match e { e @ Error::Io(_) => Error::Host(format!("This needs the database server, which didn't answer. {e}")), e => e })
    }
    pub(super) fn fetch(&mut self, t: Target) -> Result<Got, Error> {
        Ok(match t {
            Target::File(p, size) => { let (f, text) = FileText::open(self.whole(&p, size)?, None).map_err(Error::Host)?; Got::Opened(Box::new(Doc::File(p, f)), text) }
            Target::Member(m) => { let s = Source::load(&mut self.alone()?, &m)?; let text = s.text(); Got::Opened(Box::new(Doc::Member(s)), text) }
        })
    }
    pub(super) fn store(&mut self, doc: Doc, text: &str, force: bool) -> Result<Got, Error> {
        Ok(match doc {
            Doc::File(p, f) => {
                let bytes = f.encode(text).map_err(Error::Host)?;
                if !force && self.whole(&p, None)? != f.bytes { return Ok(Got::Conflict); }
                self.files()?.rewrite(&p, &bytes[..])?;
                if self.whole(&p, None)? != bytes { return Err(Error::Host("The file was saved, but came back different. Check it before going on.".into())); }
                Got::Stored(Box::new(Doc::File(p, f.now(bytes))))
            }
            Doc::Member(s) => match s.save(&mut self.alone()?, text, force)? { Some(s) => Got::Stored(Box::new(Doc::Member(s))), None => Got::Conflict },
        })
    }
}

impl HostTab {
    /// The name of something edited here but not saved.
    pub fn unsaved(&self) -> Option<String> { self.editor.as_ref().filter(|e| e.unsaved()).map(Editor::title) }
    pub(super) fn store(&mut self, force: bool) {
        let Some(e) = &mut self.editor.as_mut().filter(|e| !e.compile.running) else { return };
        (e.saving, e.wrong, e.question) = (true, None, None);
        let a = Ask::Store(Box::new(e.doc.clone()), e.text.clone(), force);
        self.send(a);
    }
    fn close_editor(&mut self) { self.editor = None; self.refresh(); }
    pub(super) fn editor_view(&mut self, ui: &mut Ui) {
        self.set_dialog(ui.ctx());
        self.compile_dialogs(ui.ctx());
        // The list, which usually shows these, is hidden.
        if let (Some(e), Some(w)) = (&mut self.editor, self.error.take()) { e.wrong = Some(w); }
        let (busy, naming) = (self.busy, self.set_dialog.is_some());
        let Some(e) = &mut self.editor else { return };
        let p = palette(ui.ctx());
        let id = ui.scope_id().with("editor");
        let (mut save, mut close, mut build) = (false, false, false);
        let (find, swap) = (ui.scope_id().with("find"), ui.scope_id().with("replace"));
        let kind = match &e.doc { Doc::File(path, _) => syntax::of_file(leaf(path), &e.text), Doc::Member(s) => syntax::of_member(&s.member.kind, &s.member.file) };
        let ready = e.question.is_none() && e.line.is_none() && !e.saving && !e.compile.asking() && !naming;
        let builds = matches!(&e.doc, Doc::Member(s) if super::compile::can(&s.member));
        let free = !e.saving && !e.compile.running;
        let (mut next, mut back) = (false, false);
        if ready {
            let (mut look, mut change) = (false, false);
            ui.input_mut(|i| {
                save = i.consume_key(Modifiers::COMMAND, Key::S) && e.unsaved() && free;
                close = i.consume_key(Modifiers::COMMAND, Key::W);
                look = i.consume_key(Modifiers::COMMAND, Key::F);
                change = i.consume_key(Modifiers::COMMAND, Key::H);
                build = i.consume_key(Modifiers::COMMAND, Key::E) && builds && free && !busy;
                back = i.consume_key(Modifiers::SHIFT, Key::F3);
                next = i.consume_key(Modifiers::NONE, Key::F3);
                if i.consume_key(Modifiers::COMMAND, Key::G) { e.line = Some(String::new()); }
            });
            if look || change {
                let picked = &e.text[byte_at(&e.text, e.sel.0)..byte_at(&e.text, e.sel.1)];
                if !picked.is_empty() && !picked.contains('\n') { e.find = picked.into(); }
                e.replacing |= change;
                ui.memory_mut(|m| m.request_focus(find));
            }
            // Tab goes by what the text already uses; columns matter in source, so it gets blanks.
            let tab = if matches!(e.doc, Doc::File(..)) && (matches!(kind, syntax::Syntax::Plain) || e.text.contains("\n\t")) { "\t" } else { "    " };
            let remark = syntax::remark(&e.text, kind);
            if let Some(r) = typing::keys(ui, id, &mut e.text, tab, remark) { let r = (typing::char_at(&e.text, r.start), typing::char_at(&e.text, r.end)); (e.jump, e.sel, e.hit, e.focus) = (Some(r), r, None, true); }
        }
        e.compile_result(ui);
        let layout = kind.layout(match &e.doc { Doc::Member(s) => &s.member.kind, Doc::File(p, _) => p.rsplit('.').next().unwrap_or_default() });
        let outlined = layout.is_some() && !no_outline(ui.ctx()).unwrap_or(false);
        if let Some(l) = layout.filter(|_| outlined) { e.outline(ui, l); }
        CentralPanel::default().frame(Frame::new().fill(p.bg).inner_margin(16)).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.heading(e.title());
                if e.saving { ui.spinner(); theme::dim(ui, "Saving"); } else if e.compile.running { ui.spinner(); theme::dim(ui, "Compiling"); } else if e.unsaved() { theme::dim(ui, "Not saved"); }
            });
            let key = |k: &str| if cfg!(target_os = "macos") { k.replace("Ctrl", "Cmd") } else { k.into() };
            ui.horizontal_wrapped(|ui| {
                save |= icons::styled(ui, free && e.unsaved(), Icon::Save, "Save", &key("Ctrl+S"), Style::Main).clicked();
                close |= icons::hinted(ui, !e.saving, Icon::Close, "Close", &key("Ctrl+W")).clicked();
                if matches!(e.doc, Doc::Member(_)) { build |= icons::hinted(ui, builds && free && !busy, Icon::Compile, "Compile", &key("Ctrl+E")).on_disabled_hover_text(if builds { "Wait for the system to answer" } else { "Halyard can't compile this type of member" }).clicked(); }
                ui.add_space(8.0);
                let r = ui.add(TextEdit::singleline(&mut e.find).id(find).hint_text("Find").desired_width(180.0).margin(vec2(10.0, 7.0)));
                if r.changed() { (e.said, e.hit) = (None, None); }
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) { if ui.input(|i| i.modifiers.shift) { back = true; } else { next = true; } r.request_focus(); }
                else if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) { e.focus = true; }
                let some = !e.find.is_empty();
                back |= icons::hinted(ui, some, Icon::Previous, "Previous", "Shift+F3").clicked();
                next |= icons::hinted(ui, some, Icon::Next, "Next", "F3").clicked();
                if icons::styled(ui, true, Icon::Replace, "Replace", &key("Ctrl+H"), if e.replacing { Style::On } else { Style::Usual }).clicked() { e.replacing = !e.replacing; }
                if back || next { e.seek(back); }
                if let Some(s) = &e.said { theme::dim(ui, s.as_str()); }
                match &e.doc {
                    Doc::File(path, f) => {
                        let mut pick = None;
                        // The same bytes read another way, so only before anything has changed.
                        ui.add_enabled_ui(!e.saving && e.text == e.saved && !f.bytes.is_empty(), |ui| ComboBox::from_id_salt("encoding").width(190.0).selected_text(encoding_name(f.encoding)).show_ui(ui, |ui| for (n, name) in ENCODINGS { if ui.selectable_label(n == f.encoding, name).clicked() { pick = Some(n); } })).response.on_disabled_hover_text("Save or discard your changes first");
                        if let Some(n) = pick {
                            match FileText::open(f.bytes.clone(), Some(n)) { Ok((f, text)) => { let path = path.clone(); *e = Editor::new(Doc::File(path, f), text); } Err(w) => e.wrong = Some(w) }
                        }
                    }
                    Doc::Member(s) => {
                        let (_, c) = e.place();
                        if c > s.width + 1 { ui.colored_label(p.bad, format!("Past column {}, where this member's lines end", s.width)); }
                    }
                }
                if layout.is_some() && icons::styled(ui, true, Icon::Outline, "Outline", if outlined { "Hide what this declares" } else { "Show what this declares" }, if outlined { Style::On } else { Style::Usual }).clicked() { set_no_outline(ui.ctx(), outlined); }
                let r = icons::button(ui, true, Icon::Keyboard, "Keyboard shortcuts");
                Popup::menu(&r).show(|ui| typing::list(ui, &[("Ctrl+S", "Save"), ("Ctrl+W", "Close"), ("Ctrl+E", "Compile"), ("Ctrl+F", "Find"), ("F3 / Shift+F3", "Next / previous match"), ("Ctrl+H", "Replace"), ("Ctrl+G", "Go to a line")]));
            });
            if e.replacing {
                ui.horizontal_wrapped(|ui| {
                    ui.add(TextEdit::singleline(&mut e.swap).id(swap).hint_text("Replace with").desired_width(180.0).margin(vec2(10.0, 7.0)));
                    ui.add_enabled_ui(ready && !e.find.is_empty(), |ui| {
                        if ui.button("Replace").clicked() { e.replace(ui.ctx(), id, false); }
                        if ui.button("Replace all").clicked() { e.replace(ui.ctx(), id, true); }
                    });
                });
            }
            if let Some(w) = &e.wrong { ui.add(Label::new(RichText::new(w).color(p.bad)).wrap()); }
            ui.add_space(6.0);
            Frame::new().fill(p.screen).corner_radius(6).stroke(Stroke::new(1.0, p.line)).inner_margin(10).show(ui, |ui| {
                let font = FontId::monospace(14.0);
                let mut painted = e.painted.take();
                // Coloured again only when something changed. Lines are never wrapped.
                let mut lay = |ui: &Ui, s: &dyn TextBuffer, _: f32| {
                    let s = s.as_str();
                    let job = match &painted { Some((q, j)) if *q == p && j.text == s => j.clone(), _ => { let j = std::sync::Arc::new(colours(s, kind, &p, &font)); painted = Some((p, j.clone())); j } };
                    ui.fonts_mut(|f| f.layout_job((*job).clone()))
                };
                let room = ui.available_size();
                ScrollArea::both().id_salt(e.title()).auto_shrink(false).show(ui, |ui| {
                    if let Some((a, b)) = e.jump {
                        let mut s = text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
                        s.cursor.set_char_range(Some(text::CCursorRange::two(text::CCursor::new(a), text::CCursor::new(b))));
                        s.store(ui.ctx(), id);
                    }
                    let out = TextEdit::multiline(&mut e.text).id(id).frame(Frame::NONE).font(font.clone()).desired_width(f32::INFINITY).min_size(room).lock_focus(true).interactive(ready).layouter(&mut lay).show(ui);
                    if let Some((a, _)) = e.jump.take() { let r = out.galley.pos_from_cursor(text::CCursor::new(a)).translate(out.galley_pos.to_vec2()); ui.scroll_to_rect(r.expand(40.0), std::mem::take(&mut e.high).then_some(Align::TOP)); }
                    if std::mem::take(&mut e.focus) { out.response.response.request_focus(); }
                    if let Some(c) = out.cursor_range { e.at = c.primary.index.0; let r = c.as_sorted_char_range(); e.sel = (r.start.0, r.end.0); }
                    if out.response.response.changed() { (e.hit, e.said) = (None, None); }
                    // The match shows even while the search has the keyboard.
                    if let Some((a, b)) = e.hit {
                        let at = |c: usize| out.galley.pos_from_cursor(text::CCursor::new(c)).translate(out.galley_pos.to_vec2());
                        ui.painter().rect_filled(Rect::from_min_max(at(a).left_top(), at(b).left_bottom()), 2, p.accent.gamma_multiply(0.35));
                    }
                });
                e.painted = painted;
            });
        });
        if let Some(mut n) = e.line.take() {
            let (mut go, mut no) = (false, false);
            let m = Modal::new(Id::unique("edit-line")).frame(theme::dialog(ui.ctx())).show(ui.ctx(), |ui| {
                ui.set_width(240.0);
                let r = theme::field(ui, "Go to line", &mut n, "", false);
                go = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if !go { r.request_focus(); }
                ui.horizontal(|ui| { go |= primary(ui, "Go").clicked(); no = ui.button("Cancel").clicked(); });
            });
            match n.trim().parse() { Ok(l) if go => e.go_to(l), _ if no || go || m.should_close() => e.focus = true, _ => e.line = Some(n) }
        }
        if save { return self.store(false); }
        if build { return self.plan_compile(); }
        if close { if e.unsaved() { e.question = Some(Question::Leave); } else { return self.close_editor(); } }
        let Some(q) = &e.question else { return };
        let (mut yes, mut again, mut no) = (false, false, false);
        let m = Modal::new(Id::unique("edit-question")).frame(theme::dialog(ui.ctx())).show(ui.ctx(), |ui| {
            ui.set_width(440.0);
            match q {
                Question::Leave => {
                    ui.heading(format!("Save changes to {}?", e.title()));
                    ui.horizontal(|ui| { yes = primary(ui, "Save").clicked(); again = ui.button("Discard").on_hover_text("Close without saving").clicked(); no = ui.button("Go back").clicked(); });
                }
                Question::Conflict => {
                    ui.heading(format!("{} has changed", e.title()));
                    ui.label("It was changed on the system after you opened it, so your version hasn't been saved.");
                    ui.horizontal(|ui| {
                        no = primary(ui, "Go back").clicked();
                        yes = ui.add(Button::new(RichText::new("Replace it with mine").color(p.bad))).clicked();
                        again = ui.add(Button::new(RichText::new("Open theirs, lose mine").color(p.bad))).clicked();
                    });
                }
            }
        });
        let conflict = *q == Question::Conflict;
        if yes { self.store(conflict); }
        else if again && conflict {
            let t = match &e.doc { Doc::File(p, _) => Target::File(p.clone(), None), Doc::Member(s) => Target::Member(s.member.clone()) };
            e.question = None;
            e.saving = true;
            self.send(Ask::Edit(t));
        } else if again { self.close_editor(); }
        else if no || m.should_close() { e.question = None; }
    }
}
