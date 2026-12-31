//! Compiling the member in the editor, and the list of what the compiler said.
use super::{editor::{Doc, Editor}, *};
use crate::host::{compile::{self, Compiled, Object}, source::Member};

/// The command about to be run.
struct Plan { library: String, command: String, /// The library set to look in, or none for only the library list.
    set: Option<String>, /// Typed over, so it no longer follows the library.
    own: bool, focused: bool }
/// What the editor knows about compiling its member.
#[derive(Default)]
pub(super) struct Compiling { plan: Option<Plan>, /// The library and command used last.
    last: Option<(String, String, bool)>, pub running: bool, /// Run this once the member is saved.
    after: Option<String>, /// What's there already, and the command that would replace it.
    there: Option<(Object, String)>, /// Replacing this one was agreed to before.
    agreed: Option<Object>, using: Option<String>, result: Option<Compiled>, /// Notes are shown as well.
    notes: bool }
impl Compiling {
    pub fn asking(&self) -> bool { self.plan.is_some() || self.there.is_some() }
    pub fn failed(&mut self) { self.running = false; self.after = None; }
}
/// Errors, warnings and notes.
fn counts(c: &Compiled) -> [usize; 3] { let mut n = [0; 3]; for q in c.problems.iter().flatten() { n[match q.severity { 20.. => 0, 10.. => 1, _ => 2 }] += 1; } n }
pub(super) fn can(m: &Member) -> bool { compile::usual(m, &m.library).is_some() }

impl HostTab {
    fn compiling(&mut self) -> Option<(&mut Compiling, Member)> { self.editor.as_mut().and_then(|e| match &e.doc { Doc::Member(s) => Some((&mut e.compile, s.member.clone())), _ => None }) }
    /// Ask how to compile the member in the editor.
    pub(super) fn plan_compile(&mut self) {
        if let Err(e) = self.sets.reload() { self.error = Some(format!("The library sets can't be read. {e}")); }
        // The one used last on this system, or else the one Source is using.
        let set = match &self.sets.now.compile { Some(s) => Some(s.clone()), None => self.set.clone() }.filter(|s| self.sets.now.sets.contains_key(s));
        let Some((c, m)) = self.compiling() else { return };
        let (library, command, own) = c.last.clone().unwrap_or_else(|| (m.library.clone(), compile::usual(&m, &m.library).unwrap_or_default(), false));
        c.plan = Some(Plan { library, command, set, own, focused: false });
    }
    fn compile(&mut self, command: String, replace: bool) {
        let using = self.compiling().and_then(|(c, _)| c.using.clone());
        let libraries = using.and_then(|s| self.sets.now.sets.get(&s).cloned()).unwrap_or_default();
        let production = self.system.production;
        let Some((c, m)) = self.compiling() else { return };
        let replace = replace || !production && c.agreed.is_some() && c.agreed == compile::makes(&command).ok();
        (c.running, c.result) = (true, None);
        self.send(Ask::Compile(m, command, libraries, replace));
    }
    /// The member is saved, which a compile may have been waiting for.
    pub(super) fn compile_saved(&mut self) { if let Some(a) = self.compiling().and_then(|(c, _)| c.after.take()) { self.compile(a, false); } }
    pub(super) fn compile_exists(&mut self, m: Member, command: String, o: Object) { if let Some((c, now)) = self.compiling() && now == m { c.running = false; c.there = Some((o, command)); } }
    pub(super) fn compiled(&mut self, m: Member, r: Compiled) {
        let failed = r.failed.is_some().then(|| format!("{} wasn't made", r.object));
        if failed.is_none() { self.note = Some(format!("Compiled {}", r.object)); }
        // The editor may have been closed since, or show another member.
        if let Some((c, now)) = self.compiling() && now == m { c.running = false; c.notes = false; c.result = Some(r); } else if failed.is_some() { self.error = failed; }
    }
    pub(super) fn compile_dialogs(&mut self, ctx: &Context) {
        let (production, busy, bad) = (self.system.production, self.busy, palette(ctx).bad);
        let title = self.system.title().to_string();
        let (sets, mut picked, mut open) = (&self.sets.now.sets, false, None);
        let Some(e) = &mut self.editor else { return };
        let Doc::Member(s) = &e.doc else { return };
        let m = &s.member;
        let unsaved = e.unsaved();
        let c = &mut e.compile;
        let (mut run, mut close) = (false, false);
        if let Some(mut p) = c.plan.take() {
            let made = compile::makes(&p.command);
            let d = Modal::new(Id::unique("compile")).frame(theme::dialog(ctx)).show(ctx, |ui| {
                ui.set_width(520.0);
                ui.heading(format!("Compile {}", m.title()));
                if production { ui.colored_label(bad, format!("{title} is a production system.")); }
                let r = theme::field(ui, "Library for what it makes", &mut p.library, "", false);
                if r.changed() && !p.own { p.command = compile::usual(m, &p.library).unwrap_or_default(); }
                let l = ui.label(RichText::new("Command").small().color(palette(ui.ctx()).dim));
                if ui.add(TextEdit::multiline(&mut p.command).font(FontId::monospace(13.0)).desired_rows(4).desired_width(f32::INFINITY).margin(vec2(10.0, 7.0))).labelled_by(l.id).changed() { p.own = true; }
                if let Err(w) = &made { ui.colored_label(bad, w); }
                ui.horizontal(|ui| {
                    let l = ui.label("Library list");
                    ComboBox::from_id_salt("compile-list").width(200.0).selected_text(p.set.as_deref().unwrap_or(sets::MINE)).show_ui(ui, |ui| {
                        if ui.selectable_label(p.set.is_none(), sets::MINE).clicked() { (p.set, picked) = (None, true); }
                        for n in sets.keys() { if ui.selectable_label(p.set.as_ref() == Some(n), n).clicked() { (p.set, picked) = (Some(n.clone()), true); } }
                        ui.separator();
                        if ui.selectable_label(false, "New set…").clicked() { open = Some(None); }
                        if let Some(n) = &p.set { if ui.selectable_label(false, "Edit this set…").clicked() { open = Some(Some(n.clone())); } }
                    }).response.labelled_by(l.id);
                });
                if let Ok(o) = &made { theme::dim(ui, format!("Looks in {}, then in your own library list. Only this compile's job is affected.", compile::search(&o.library, &m.library, p.set.as_ref().and_then(|s| sets.get(s)).map_or(&[], Vec::as_slice)).join(", "))); }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let b = ui.add_enabled_ui(made.is_ok() && !busy, |ui| primary(ui, if unsaved { "Save and compile" } else { "Compile" })).inner;
                    if !std::mem::replace(&mut p.focused, true) { b.request_focus(); }
                    run = b.clicked() || made.is_ok() && !busy && r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    close = ui.button("Cancel").clicked();
                    if p.own && ui.button("Usual command").on_hover_text("Undo your changes to the command").clicked() { p.own = false; p.command = compile::usual(m, &p.library).unwrap_or_default(); }
                });
            });
            let set = p.set.clone();
            if open.is_none() && !run && !close && !d.should_close() { c.plan = Some(p); if picked { self.keep_sets(|s| s.compile = Some(set.unwrap_or_default())); } return; }
            c.last = Some((p.library, p.command.clone(), p.own));
            c.using = set;
            // The set's own dialog comes next, and then this one again.
            if let Some(s) = open { return self.open_set(s, ""); }
            if !run { e.focus = true; }
            else if unsaved { c.after = Some(p.command); self.store(false); }
            else { self.compile(p.command, false); }
            return;
        }
        let Some((o, command)) = c.there.take() else { return };
        let d = Modal::new(Id::unique("compile-replace")).frame(theme::dialog(ctx)).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.heading(format!("Replace {o}?"));
            ui.label(format!("There's already {} {o} on {title}. {}", match o.kind.as_str() { "*PGM" => "a program", "*MODULE" => "a module", "*FILE" => "a file", "*CMD" => "a command", _ => "an object" }, if production { "This is a production system, so others may be using it." } else { "Halyard won't ask again while this member is open." }));
            ui.horizontal(|ui| { close = primary(ui, "Go back").clicked(); run = ui.add(Button::new(RichText::new("Replace it").color(bad))).clicked(); });
        });
        if run { c.agreed = Some(o); self.compile(command, true); }
        else if !close && !d.should_close() { c.there = Some((o, command)); }
    }
}
impl Editor {
    /// What the last compile said, below the text.
    pub(super) fn compile_result(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        let Some(r) = &self.compile.result else { return };
        let n = counts(r);
        let (mut close, mut to) = (false, None);
        let notes = &mut self.compile.notes;
        Panel::bottom(ui.scope_id().with("compiled")).resizable(true).default_size(210.0).frame(Frame::new().fill(p.side).inner_margin(Margin::symmetric(16, 10))).show(ui, |ui| {
            ui.horizontal(|ui| {
                match &r.failed {
                    None => ui.colored_label(p.good, format!("Made {} in {:.1} seconds", r.object, r.took.as_secs_f32())),
                    Some(_) => ui.colored_label(p.bad, format!("{} wasn't made", r.object)),
                };
                for (n, what) in [(n[0], "error"), (n[1], "warning")] { if n > 0 { theme::dim(ui, count(n as u64, what)); } }
                if n[2] > 0 { ui.checkbox(notes, format!("Show {}", count(n[2] as u64, "note"))); }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| close = icons::button(ui, true, Icon::Close, "Close messages").clicked());
            });
            // The compiler's own list says more than this does, if there is one.
            if n[0] == 0 && let Some(f) = &r.failed { ui.add(Label::new(f).wrap()); }
            if r.problems.is_none() { theme::dim(ui, "The compiler left no list of messages that Halyard can read. Its listing may be in your SPOOL files."); }
            let v: Vec<_> = r.problems.iter().flatten().filter(|q| *notes || q.severity >= 10).collect();
            ui.spacing_mut().item_spacing.y = 0.0;
            ScrollArea::vertical().auto_shrink(false).show_rows(ui, theme::ROW, v.len(), |ui, range| for q in &v[range] {
                let at = if q.line == 0 { String::new() } else { q.line.to_string() };
                let text = match &q.elsewhere { Some(f) => format!("In {f}: {}", q.text), None => q.text.clone() };
                let tint = match q.severity { 20.. => p.bad, 10.. => p.accent, _ => p.dim };
                let row = theme::row(ui, &[Col { right: true, color: Some(p.dim), ..col(&at, 0.07) }, Col { color: Some(tint), ..col(&q.id, 0.12) }, col(&text, 0.81)], false, false);
                if row.on_hover_text(format!("{text}\nSeverity {}", q.severity)).clicked() && q.line > 0 && q.elsewhere.is_none() { to = Some((q.line, q.column)); }
            });
        });
        if let Some((l, c)) = to { self.go_to_column(l, c); }
        if close { self.compile.result = None; }
    }
    #[cfg(test)]
    pub fn said(&self) -> Option<(bool, [usize; 3])> { self.compile.result.as_ref().map(|r| (r.failed.is_none(), counts(r))) }
    #[cfg(test)]
    pub fn compile_uses(&self) -> Option<&str> { self.compile.plan.as_ref().and_then(|p| p.set.as_deref()) }
    #[cfg(test)]
    pub fn compile_asks(&self) -> bool { self.compile.asking() }
}
