//! The list of libraries, source files and members.
use super::{editor::Target, *};
use crate::host::source::Member;

impl HostTab {
    pub(super) fn source_summary(&self) -> String {
        let what = match self.dir.matches('/').count() { _ if self.dir.is_empty() => return format!("{} in {}", if self.items.len() == 1 { "1 library".into() } else { format!("{} libraries", self.items.len()) }, self.set.as_deref().unwrap_or("your library list")), 0 => "source file", _ => "member" };
        count(self.items.len() as u64, what)
    }
    pub(super) fn source_view(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        self.file_dialog(ui.ctx());
        self.set_dialog(ui.ctx());
        let mut go = None;
        CentralPanel::default().frame(Frame::new().fill(p.bg).inner_margin(16)).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                self.set_picker(ui);
                if icons::button(ui, !self.busy && !self.dir.is_empty(), Icon::Up, "Up").clicked() { go = Some(self.dir.rsplit_once('/').map_or("", |d| d.0).to_string()); }
                let r = ui.add(TextEdit::singleline(&mut self.path_edit).hint_text("Library or LIBRARY/FILE").desired_width(260.0).margin(vec2(10.0, 7.0)));
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) { go = Some(self.path_edit.trim().to_string()); }
                if icons::button(ui, !self.busy, Icon::Refresh, "Refresh").clicked() { go = Some(self.dir.clone()); }
                self.recent_button(ui);
                // Members begin with the type the others have.
                if self.dir.contains('/') { if icons::button(ui, !self.busy, Icon::NewFile, "New member").clicked() { self.task = Some(Task::NewMember { name: String::new(), focused: false, kind: self.items.first().map(|i| i.kind.clone()).unwrap_or_default(), about: String::new() }); } }
                else if !self.dir.is_empty() && icons::button(ui, !self.busy, Icon::NewFolder, "New source file").clicked() { self.task = Some(Task::NewSource { name: String::new(), focused: false, width: 100, about: String::new() }); }
                ui.add_space(8.0);
                ui.add(TextEdit::singleline(&mut self.filter).hint_text("Filter").desired_width(180.0).margin(vec2(10.0, 7.0)));
            });
            self.messages(ui);
            ui.add_space(6.0);
            let members = self.dir.contains('/');
            let head: &[Col] = if members { &[col("Member", 0.18), col("Type", 0.12), col("Text", 0.4), Col { right: true, ..col("Lines", 0.1) }, Col { right: true, ..col("Changed", 0.2) }] } else { &[col("Name", 0.3), col("Text", 0.7)] };
            if let Some(i) = theme::headings(ui, head, self.sort) { self.sort = next_sort(self.sort, i, members && i > 2); self.sort_items(); }
            let want = self.filter.trim().to_lowercase();
            let shown: Vec<_> = self.items.iter().filter(|i| want.is_empty() || [&i.name, &i.kind, &i.text].iter().any(|s| s.to_lowercase().contains(&want))).cloned().collect();
            if shown.is_empty() && !self.busy { ui.add_space(24.0); ui.vertical_centered(|ui| theme::dim(ui, if self.items.is_empty() { "Nothing here" } else { "Nothing matches the filter" })); }
            ui.spacing_mut().item_spacing.y = 0.0;
            ScrollArea::vertical().auto_shrink(false).show_rows(ui, theme::ROW, shown.len(), |ui, range| for i in &shown[range] {
                let lines = commas(i.lines);
                let on = self.marked.as_ref() == Some(&i.name);
                let r = if members { row(ui, &[col(&i.name, 0.18), Col { color: Some(p.dim), ..col(&i.kind, 0.12) }, col(&i.text, 0.4), Col { right: true, color: Some(p.dim), ..col(&lines, 0.1) }, Col { right: true, color: Some(p.dim), ..col(&i.changed, 0.2) }], on, false) }
                    else { row(ui, &[Col { color: Some(p.accent), ..col(&i.name, 0.3) }, col(&i.text, 0.7)], on, false) };
                if marks(&r) { self.marked = Some(i.name.clone()); }
                let place = if self.dir.is_empty() { i.name.clone() } else { format!("{}/{}", self.dir, i.name) };
                let member = self.dir.split_once('/').map(|(l, f)| Member { library: l.into(), file: f.into(), member: i.name.clone(), kind: i.kind.clone() });
                r.context_menu(|ui| {
                    ui.set_min_width(170.0);
                    ui.add_enabled_ui(!self.busy, |ui| {
                        if let Some(m) = &member {
                            if ui.button("Edit").clicked() { self.send(Ask::Edit(Target::Member(m.clone()))); }
                            if super::compile::can(m) && ui.button("Compile…").clicked() { self.compile_next = true; self.send(Ask::Edit(Target::Member(m.clone()))); }
                            let kind = if i.kind.is_empty() { "txt".into() } else { i.kind.to_lowercase() };
                            if ui.button("Download").clicked() { self.send(Ask::SaveSource(m.clone(), downloads(&format!("{}.{kind}", i.name)))); }
                        } else if ui.button("Open").clicked() { go = Some(place.clone()); }
                        // Libraries themselves are left alone.
                        if self.dir.is_empty() { self.set_menu(ui, &i.name); } else {
                            if ui.button(if members { "Change text or type…" } else { "Change text…" }).clicked() { self.task = Some(Task::Describe { name: i.name.clone(), focused: false, was: i.kind.clone(), kind: i.kind.clone(), about: i.text.clone() }); }
                            if ui.button("Rename…").clicked() { self.task = Some(renaming(&place)); }
                            if ui.button("Delete…").clicked() { self.task = Some(Task::Remove { path: place.clone(), folder: !members, link: false }); }
                        }
                    });
                    if ui.button("Copy name").clicked() { ui.ctx().copy_text(place.clone()); }
                });
                let hint = match (theme::double(ui.ctx()), members) { (true, true) => "Double-click to edit", (true, false) => "Double-click to open", (false, true) => "Edit", _ => "Open" };
                if !theme::opens(&r.on_hover_text(hint)) || self.busy { continue; }
                match member { Some(m) => self.send(Ask::Edit(Target::Member(m))), None => go = Some(place) }
            });
        });
        if let Some(d) = go.filter(|_| !self.busy) { if d != self.dir { self.filter.clear(); } self.send(self.sources(d)); }
    }
    pub(super) fn sort_items(&mut self) {
        let (at, down) = self.sort;
        // Lists of libraries and files have only a name and text.
        let at = if self.dir.contains('/') || at == 0 { at } else { 2 };
        self.items.sort_by(|a, b| {
            let o = match at { 1 => a.kind.cmp(&b.kind), 2 => a.text.to_lowercase().cmp(&b.text.to_lowercase()), 3 => a.lines.cmp(&b.lines), 4 => a.changed.cmp(&b.changed), _ => a.name.cmp(&b.name) };
            (if down { o.reverse() } else { o }).then_with(|| a.name.cmp(&b.name))
        });
    }
}
