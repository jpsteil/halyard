//! The Recent button: what was opened lately in Source and Files.
use super::{editor::{Doc, Target}, *};
use crate::history::{Places, Spot};
use crate::host::source::Member;

impl HostTab {
    fn remember(&mut self, f: impl FnOnce(&mut Places)) { if let Err(e) = self.recent.change(f) { self.error = Some(format!("The recent list couldn't be saved. {e}")); } }
    /// Something was opened, so where it is counts too, not just as somewhere passed through.
    pub(super) fn opened(&mut self, d: &Doc) {
        self.passing = None;
        match d {
            Doc::File(p, _) => self.saw_file(p.clone()),
            Doc::Member(s) => { let m = s.member.clone(); self.remember(|r| { Places::add(&mut r.members, &format!("{}/{}/{}", m.library, m.file, m.member), &m.kind); Places::add(&mut r.sources, &format!("{}/{}", m.library, m.file), ""); }); }
        }
    }
    pub(super) fn saw_file(&mut self, p: String) { self.passing = None; self.remember(|r| { Places::add(&mut r.files, &p, ""); Places::add(&mut r.folders, &parent(&p), ""); }); }
    /// The tab moved to a folder or a source file. On the way down through
    /// folders only the last one is kept, unless something was opened there.
    pub(super) fn arrived(&mut self, to: &str) {
        if to == self.dir { return; }
        if self.kind == Kind::Source { if to.contains('/') { self.remember(|r| Places::add(&mut r.sources, to, "")); } return; }
        // Going back up says nothing about where the user wants to be.
        if parent(&self.dir) == to { self.passing = None; return; }
        let through = self.passing.take().filter(|p| parent(to) == *p);
        if !self.recent.now.folders.iter().any(|s| s.place == to) { self.passing = Some(to.into()); }
        self.remember(|r| { if let Some(p) = through { r.folders.retain(|s| s.place != p); } Places::add(&mut r.folders, to, ""); });
    }
    pub(super) fn recent_button(&mut self, ui: &mut Ui) {
        let hint = if self.kind == Kind::Source { "Members and source files you opened lately" } else { "Files and folders you opened lately" };
        let r = icons::hinted(ui, !self.busy, Icon::Recent, "Recent", hint);
        // Other tabs and windows add to it as well.
        if r.clicked() { if let Err(e) = self.recent.reload() { self.error = Some(format!("The recent list can't be read. {e}")); } }
        let source = self.kind == Kind::Source;
        let (mut thing, mut place, mut clear) = (None, None, false);
        Popup::menu(&r).show(|ui| {
            let (a, b, names) = if source { (&self.recent.now.members, &self.recent.now.sources, ["Members", "Source files"]) } else { (&self.recent.now.files, &self.recent.now.folders, ["Files", "Folders"]) };
            ui.set_width(560.0);
            if a.is_empty() && b.is_empty() { theme::dim(ui, "Nothing yet. What you open here is listed for next time."); return; }
            ScrollArea::vertical().max_height(480.0).show(ui, |ui| ui.columns(2, |c| for (ui, (list, name), to) in c.iter_mut().zip([(a, names[0]), (b, names[1])]).zip([&mut thing, &mut place]).map(|((u, l), t)| (u, l, t)) {
                ui.label(RichText::new(name).small().color(palette(ui.ctx()).dim));
                ui.spacing_mut().item_spacing.y = 1.0;
                for s in list { if spot(ui, s) { *to = Some(s.clone()); } }
            }));
            ui.separator();
            clear = ui.button("Clear").on_hover_text(if source { "Forget these members and source files" } else { "Forget these files and folders" }).clicked();
        });
        if clear { self.passing = None; self.remember(|r| if source { r.members.clear(); r.sources.clear(); } else { r.files.clear(); r.folders.clear(); }); }
        if let Some(s) = thing { self.reopen(s); }
        else if let Some(s) = place { self.filter.clear(); self.send(if source { Ask::Sources(s.place) } else { Ask::Dir(s.place) }); }
    }
    #[cfg(test)]
    pub fn recents(&self) -> (Vec<String>, Vec<String>) { let v = |l: &Vec<Spot>| l.iter().map(|s| s.place.clone()).collect(); (v(&self.recent.now.files), v(&self.recent.now.folders)) }
    /// As if a file opened earlier had since been deleted.
    #[cfg(test)]
    pub fn forget_file(&mut self, p: &str) { self.saw_file(p.into()); }
    #[cfg(test)]
    pub fn showing(&self) -> Option<&str> { self.file.as_ref().filter(|_| self.peek.is_some()).map(|f| f.name.as_str()) }
    /// A member opens in the editor. A file shows in its folder, whatever it holds.
    fn reopen(&mut self, s: Spot) {
        if self.kind == Kind::Files { self.wanted = Some(leaf(&s.place).into()); return self.send(Ask::Dir(parent(&s.place))); }
        let [library, file, member] = &s.place.split('/').collect::<Vec<_>>()[..] else { return };
        // Its type may have changed since.
        let kind = self.items.iter().find(|i| i.name == *member && self.dir == format!("{library}/{file}")).map_or(s.kind.clone(), |i| i.kind.clone());
        self.send(Ask::Edit(Target::Member(Member { library: library.to_string(), file: file.to_string(), member: member.to_string(), kind })));
    }
    /// Show the file that Recent asked for, now that its folder is listed.
    pub(super) fn find_wanted(&mut self) {
        let Some(n) = self.wanted.take() else { return };
        match self.entries.iter().find(|e| e.name == n && !e.directory).cloned() {
            Some(e) => self.preview(e),
            None => self.error = Some(format!("{n} isn't in this folder any more")),
        }
    }
    pub(super) fn preview(&mut self, e: Entry) { let a = Ask::Peek(join(&self.dir, &e.name), listed(&e)); (self.file, self.peek) = (Some(e), None); self.send(a); }
}
/// One line: the name, then where it is as far as that fits.
fn spot(ui: &mut Ui, s: &Spot) -> bool {
    let p = palette(ui.ctx());
    let (name, place) = match s.place.trim_end_matches('/').rsplit_once('/') { Some((d, n)) if !n.is_empty() => (n, if d.is_empty() { "/" } else { d }), _ => (s.place.as_str(), "") };
    let mut job = text::LayoutJob::default();
    job.append(name, 0.0, TextFormat::simple(FontId::proportional(14.0), p.text));
    job.append(place, 10.0, TextFormat::simple(FontId::proportional(12.5), p.dim));
    ui.add(Button::new(job).frame_when_inactive(false).truncate().min_size(vec2(ui.available_width(), 26.0))).on_hover_text(&s.place).clicked()
}
