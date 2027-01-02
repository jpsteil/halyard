//! The spooled file search box: field suggestions as you type, removable tags
//! for what is applied, and a menu of status filters and groupings.
use super::hosts::{commas, status_label};
use super::theme::{self, medium, palette};
use crate::host::spool::Spooled;
use eframe::egui::{text::LayoutJob, *};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key { Any, File, Job, User, Queue, UserData, Form, Created, Status, /// What the files have inside. The tab fetches them to find out.
    Inside }
const TYPED: [Key; 9] = [Key::Any, Key::Inside, Key::File, Key::Job, Key::User, Key::Queue, Key::UserData, Key::Form, Key::Created];
const GROUPS: [Key; 8] = [Key::User, Key::Status, Key::Queue, Key::File, Key::Job, Key::UserData, Key::Form, Key::Created];

impl Key {
    fn label(self) -> &'static str {
        match self { Key::Any => "Anything", Key::File => "File", Key::Job => "Job", Key::User => "User", Key::Queue => "Queue", Key::UserData => "User data", Key::Form => "Form", Key::Created => "Created", Key::Status => "Status", Key::Inside => "Contents" }
    }
    fn of(self, f: &Spooled) -> String {
        match self {
            Key::Any | Key::Inside => String::new(),
            Key::File => f.name.clone(), Key::Job => f.job.clone(), Key::User => f.user.clone(), Key::Queue => format!("{}/{}", f.library, f.queue),
            Key::UserData => f.user_data.clone(), Key::Form => f.form.clone(), Key::Created => format!("{} {}", f.date, f.time), Key::Status => status_label(&f.status),
        }
    }
    /// `v` is lower case.
    fn matches(self, f: &Spooled, v: &str) -> bool {
        match self {
            Key::Any => [&f.name, &f.job, &f.queue, &f.user_data, &f.user].iter().any(|s| s.to_lowercase().contains(v)),
            Key::Status => self.of(f).to_lowercase() == v,
            Key::Inside => true,
            _ => self.of(f).to_lowercase().contains(v),
        }
    }
    fn group(self, f: &Spooled) -> String {
        let s = if self == Key::Created { f.date.clone() } else { self.of(f) };
        if s.trim().is_empty() { "None".into() } else { s }
    }
}

/// Values of one tag are alternatives; different tags must all match.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Tag { key: Key, values: Vec<String> }

#[derive(Default)]
pub struct Search { text: String, tags: Vec<Tag>, group: Option<Key>, unfolded: BTreeSet<String>, at: usize, suggest: bool }

pub enum Row { Group { label: String, files: usize, pages: u64, open: bool }, File(usize) }

/// What the search matches, worked out once per change.
#[derive(Default)]
pub struct Tally { pub rows: Vec<Row>, /// The files that match, also those in closed groups, whatever they have inside.
    pub files: Vec<usize>, pub shown: usize, pub pages: u64, pub by_status: BTreeMap<String, usize>,
    /// Every status in the list, whatever is being searched for.
    pub statuses: BTreeSet<String> }
impl Tally {
    #[cfg(test)]
    fn of(files: &[Spooled], q: &Search) -> Tally { Tally::among(files, q, |_| true) }
    /// Of these, list only the ones wanted. Status counts ignore the status tag, so choosing one status doesn't
    /// hide the others.
    pub fn among(files: &[Spooled], q: &Search, wanted: impl Fn(&Spooled) -> bool) -> Tally {
        let text = q.text.trim().to_lowercase();
        let tags: Vec<(Key, Vec<String>)> = q.tags.iter().map(|t| (t.key, t.values.iter().map(|v| v.to_lowercase()).collect())).collect();
        let mut t = Tally::default();
        let mut groups: BTreeMap<String, (Vec<usize>, u64)> = BTreeMap::new();
        for (i, f) in files.iter().enumerate() {
            let status = status_label(&f.status);
            if !t.statuses.contains(&status) { t.statuses.insert(status.clone()); }
            if !text.is_empty() && !Key::Any.matches(f, &text) { continue; }
            let hit = |status: bool| tags.iter().filter(|t| (t.0 == Key::Status) == status).all(|(k, v)| v.iter().any(|v| k.matches(f, v)));
            if !hit(false) { continue; }
            let (shown, wanted) = (hit(true), wanted(f));
            if shown { t.files.push(i); }
            if !wanted { continue; }
            *t.by_status.entry(status).or_default() += 1;
            if !shown { continue; }
            t.shown += 1;
            t.pages += f.pages as u64;
            match q.group {
                Some(k) => { let g = groups.entry(k.group(f)).or_default(); g.0.push(i); g.1 += f.pages as u64; }
                None => t.rows.push(Row::File(i)),
            }
        }
        let mut groups: Vec<_> = groups.into_iter().collect();
        if q.group == Some(Key::Created) { groups.reverse(); }
        for (label, (files, pages)) in groups {
            let open = q.unfolded.contains(&label);
            t.rows.push(Row::Group { label, files: files.len(), pages, open });
            if open { t.rows.extend(files.into_iter().map(Row::File)); }
        }
        t
    }
}

impl Search {
    fn add(&mut self, key: Key, value: &str) {
        let v = value.trim().to_string();
        if v.is_empty() { return; }
        // One at a time, as each takes a search of its own.
        if key == Key::Inside { self.not_inside(); }
        match self.tags.iter_mut().find(|t| t.key == key) {
            Some(t) => if !t.values.iter().any(|x| x.eq_ignore_ascii_case(&v)) { t.values.push(v); },
            None => self.tags.push(Tag { key, values: vec![v] }),
        }
    }
    /// The text to look for inside the files.
    pub fn inside(&self) -> Option<&str> { self.tags.iter().find(|t| t.key == Key::Inside).map(|t| t.values[0].as_str()) }
    pub fn not_inside(&mut self) { self.tags.retain(|t| t.key != Key::Inside); }
    fn has(&self, key: Key, v: &str) -> bool { self.tags.iter().any(|t| t.key == key && t.values.iter().any(|x| x == v)) }
    fn toggle(&mut self, key: Key, v: &str) {
        if !self.has(key, v) { return self.add(key, v); }
        for t in self.tags.iter_mut().filter(|t| t.key == key) { t.values.retain(|x| x != v); }
        self.tags.retain(|t| !t.values.is_empty());
    }
    fn group_by(&mut self, k: Option<Key>) { self.group = k; self.unfolded.clear(); }
    pub fn fold(&mut self, label: &str) { if !self.unfolded.remove(label) { self.unfolded.insert(label.into()); } }
    /// Undo the newest thing applied: grouping shows last, so it goes first.
    fn pop(&mut self) -> bool {
        if self.group.is_some() { self.group_by(None); true } else { self.tags.pop().is_some() }
    }
    fn suggestions(&self, statuses: &BTreeSet<String>) -> Vec<(Key, String)> {
        let q = self.text.trim();
        if q.is_empty() { return vec![]; }
        let mut v: Vec<(Key, String)> = TYPED.iter().map(|k| (*k, q.to_string())).collect();
        let low = q.to_lowercase();
        v.extend(statuses.iter().filter(|s| s.to_lowercase().contains(&low)).map(|s| (Key::Status, s.clone())));
        v
    }

    /// Draw the box. Returns whether what it matches may have changed.
    pub fn show(&mut self, ui: &mut Ui, tally: &Tally) -> bool {
        let p = palette(ui.ctx());
        let id = Id::unique("spool-search");
        let mut changed = false;
        let options = self.suggestions(&tally.statuses);
        self.at = self.at.min(options.len().saturating_sub(1));
        let mut chosen = None;
        let focused = ui.memory(|m| m.has_focus(id));
        // Take these keys before the text box sees them.
        if focused {
            let key = |ui: &mut Ui, k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
            if !options.is_empty() {
                if key(ui, Key_::ArrowDown) { if self.suggest { self.at = (self.at + 1) % options.len(); } self.suggest = true; }
                if key(ui, Key_::ArrowUp) { self.at = (self.at + options.len() - 1) % options.len(); self.suggest = true; }
                if key(ui, Key_::Enter) { chosen = Some(if self.suggest { self.at } else { 0 }); }
            } else if self.text.is_empty() && key(ui, Key_::Backspace) { changed |= self.pop(); }
        }
        if self.suggest && ui.input(|i| i.key_pressed(Key_::Escape)) { self.suggest = false; ui.memory_mut(|m| m.request_focus(id)); }

        let mut remove = None;
        let mut ungroup = false;
        let mut caret = None;
        let outline = if focused { p.accent } else { p.dim.gamma_multiply(0.6) };
        let width = ui.available_width().min(760.0);
        let frame = ui.scope(|ui| {
            ui.set_max_width(width);
            Frame::new().fill(p.input).stroke(Stroke::new(1.0, outline)).corner_radius(6).inner_margin(Margin::symmetric(5, 3)).show(ui, |ui| ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(5.0, 4.0);
                ui.spacing_mut().interact_size.y = 26.0;
                ui.spacing_mut().button_padding = vec2(8.0, 3.0);
                for (i, t) in self.tags.iter().enumerate() {
                    if tag(ui, t.key.label(), &t.values.join(" or ")).on_hover_text("Remove this filter").clicked() { remove = Some(i); }
                }
                if let Some(g) = self.group { if tag(ui, "Group by", g.label()).on_hover_text("Stop grouping").clicked() { ungroup = true; } }
                const CARET: f32 = 30.0;
                if ui.available_size_before_wrap().x < CARET + 150.0 { ui.end_row(); }
                let w = ui.available_size_before_wrap().x - CARET - 10.0;
                let hint = if self.tags.is_empty() && self.group.is_none() { "Search SPOOL files" } else { "" };
                let r = ui.add(TextEdit::singleline(&mut self.text).id(id).frame(Frame::NONE.inner_margin(Margin::symmetric(6, 4))).hint_text(hint).desired_width(w - 12.0));
                if r.changed() { changed = true; self.at = 0; self.suggest = !self.text.trim().is_empty(); }
                caret = Some(menu_button(ui, CARET));
            })).response
        }).inner;
        if let Some(i) = remove { self.tags.remove(i); changed = true; }
        if ungroup { self.group_by(None); changed = true; }

        let options = self.suggestions(&tally.statuses);
        if self.suggest && !options.is_empty() {
            let shown = Popup::from_response(&frame).id(id.with("suggestions")).open(true).close_behavior(PopupCloseBehavior::IgnoreClicks).width(frame.rect.width().min(440.0)).show(|ui| {
                ui.set_width(frame.rect.width().min(440.0) - 16.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.with_layout(Layout::top_down_justified(Align::Min), |ui| for (i, (k, v)) in options.iter().enumerate() {
                    let mut job = LayoutJob::default();
                    let part = |job: &mut LayoutJob, s: &str, font, color| job.append(s, 0.0, TextFormat::simple(font, color));
                    let (plain, strong) = (FontId::proportional(14.0), FontId::new(14.0, medium()));
                    if *k == Key::Any { part(&mut job, "Search everything for ", plain, p.dim); }
                    else if *k == Key::Inside { part(&mut job, "Search ", plain.clone(), p.dim); part(&mut job, "inside the files", strong.clone(), p.text); part(&mut job, " for ", plain, p.dim); }
                    else if *k == Key::Status { part(&mut job, "Status", strong.clone(), p.text); part(&mut job, " is ", plain, p.dim); }
                    else { part(&mut job, "Search ", plain.clone(), p.dim); part(&mut job, k.label(), strong.clone(), p.text); part(&mut job, " for ", plain, p.dim); }
                    part(&mut job, v, strong, p.accent);
                    if ui.add(Button::selectable(i == self.at, job).truncate()).clicked() { chosen = Some(i); }
                });
            });
            // Clicking a suggestion takes focus from the text, so judge by where the click landed.
            let away = shown.is_some_and(|s| s.response.clicked_elsewhere()) && !ui.input(|i| i.pointer.interact_pos()).is_some_and(|at| frame.rect.contains(at));
            if away { self.suggest = false; }
        }
        if let Some((k, v)) = chosen.and_then(|i| options.get(i).cloned()) {
            self.add(k, &v);
            self.text.clear();
            (self.at, self.suggest, changed) = (0, false, true);
            ui.memory_mut(|m| m.request_focus(id));
        }
        if let Some(c) = caret { changed |= self.menu(&c, &tally.by_status); }
        if changed { ui.ctx().request_repaint(); }
        changed
    }

    fn menu(&mut self, button: &Response, statuses: &BTreeMap<String, usize>) -> bool {
        let mut changed = false;
        let ui_ctx = &button.ctx;
        Popup::menu(button).align(RectAlign::BOTTOM_END).close_behavior(PopupCloseBehavior::CloseOnClickOutside).style(eframe::egui::style::StyleModifier::default()).frame(theme::dialog(ui_ctx).inner_margin(16)).show(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.spacing_mut().interact_size.y = 26.0;
            ui.horizontal_top(|ui| {
                let column = |ui: &mut Ui, title: &str, add: &mut dyn FnMut(&mut Ui)| {
                    ui.allocate_ui_with_layout(vec2(190.0, 0.0), Layout::top_down_justified(Align::Min), |ui| {
                        ui.set_width(190.0);
                        ui.label(RichText::new(title).family(medium()));
                        ui.add_space(4.0);
                        add(ui);
                    });
                };
                column(ui, "Filters", &mut |ui| {
                    let mut labels: Vec<(String, usize)> = statuses.iter().map(|(l, n)| (l.clone(), *n)).collect();
                    // An active filter stays listed even when nothing has that status.
                    for v in self.tags.iter().filter(|t| t.key == Key::Status).flat_map(|t| &t.values) { if !statuses.contains_key(v) { labels.push((v.clone(), 0)); } }
                    if labels.is_empty() { theme::dim(ui, "No files to filter"); }
                    for (l, n) in labels {
                        let mut on = self.has(Key::Status, &l);
                        if ui.checkbox(&mut on, format!("{l} ({})", commas(n as u64))).changed() { self.toggle(Key::Status, &l); changed = true; }
                    }
                });
                ui.add_space(16.0);
                column(ui, "Group by", &mut |ui| for k in GROUPS {
                    let on = self.group == Some(k);
                    if ui.radio(on, k.label()).clicked() { self.group_by(if on { None } else { Some(k) }); changed = true; }
                });
            });
            if !self.tags.is_empty() || self.group.is_some() || !self.text.is_empty() {
                ui.add_space(8.0);
                if ui.button("Clear everything").clicked() { *self = Search::default(); changed = true; }
            }
        });
        changed
    }
}
use eframe::egui::Key as Key_;

fn tag(ui: &mut Ui, key: &str, value: &str) -> Response {
    let p = palette(ui.ctx());
    let short: String = if value.chars().count() > 42 { value.chars().take(40).chain(['…']).collect() } else { value.into() };
    let mut job = LayoutJob::default();
    let part = |job: &mut LayoutJob, s: &str, gap, font, color| job.append(s, gap, TextFormat::simple(font, color));
    part(&mut job, key, 0.0, FontId::new(13.0, medium()), p.accent);
    part(&mut job, &short, 7.0, FontId::proportional(13.0), p.text);
    part(&mut job, "×", 7.0, FontId::proportional(13.0), p.dim);
    let r = ui.add(Button::new(job).fill(p.accent.gamma_multiply(0.18)).stroke(Stroke::NONE).corner_radius(4));
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Remove {key} {value}")));
    r
}
fn menu_button(ui: &mut Ui, width: f32) -> Response {
    let p = palette(ui.ctx());
    let r = ui.add(Button::new("").min_size(vec2(width, 26.0)).fill(Color32::TRANSPARENT).stroke(Stroke::NONE)).on_hover_text("Filters and grouping");
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Filters and grouping"));
    theme::triangle(ui.painter(), r.rect.center(), true, if r.hovered() || r.has_focus() { p.text } else { p.dim });
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    fn file(name: &str, user: &str, status: &str, pages: u32) -> Spooled {
        let mut s = Spooled::default();
        (s.name, s.user, s.status, s.pages, s.date) = (name.into(), user.into(), status.into(), pages, format!("2026-12-0{pages}"));
        s
    }
    fn files() -> Vec<Spooled> { vec![file("ORDERS", "ANN", "*READY", 5), file("STOCK", "ANN", "*HELD", 7), file("ORDERS", "BOB", "*HELD", 1)] }
    fn hits(q: &Search) -> Vec<usize> { Tally::of(&files(), q).rows.iter().filter_map(|r| if let Row::File(i) = r { Some(*i) } else { None }).collect() }

    #[test]
    fn same_field_widens_and_other_fields_narrow() {
        let mut q = Search::default();
        q.add(Key::File, "order");
        assert_eq!(hits(&q), [0, 2]);
        q.add(Key::File, " stock ");
        assert_eq!(hits(&q), [0, 1, 2]);
        q.add(Key::User, "ann");
        assert_eq!(hits(&q), [0, 1]);
        q.toggle(Key::Status, "Held");
        assert_eq!(hits(&q), [1]);
        let t = Tally::of(&files(), &q);
        assert_eq!((t.shown, t.pages, t.by_status["Ready"], t.by_status["Held"]), (1, 7, 1, 1));
        q.toggle(Key::Status, "Held");
        assert_eq!(q.tags.len(), 2);
        q.text = "stock".into();
        assert_eq!(hits(&q), [1]);
    }
    #[test]
    fn groups_fold_count_and_undo_first() {
        let mut q = Search::default();
        q.add(Key::Any, "o");
        q.group_by(Some(Key::User));
        q.fold("BOB");
        let heads = |q: &Search| Tally::of(&files(), q).rows.iter().filter_map(|r| if let Row::Group { label, files, pages, open } = r { Some(format!("{label} {files} {pages} {open}")) } else { None }).collect::<Vec<_>>();
        assert_eq!(heads(&q), ["ANN 2 12 false", "BOB 1 1 true"]);
        assert_eq!((hits(&q), Tally::of(&files(), &q).shown), (vec![2], 3));
        q.group_by(Some(Key::Created));
        assert_eq!(heads(&q), ["2026-12-07 1 7 false", "2026-12-05 1 5 false", "2026-12-01 1 1 false"]);
        assert!(q.pop() && q.group.is_none() && q.tags.len() == 1);
        assert!(q.pop() && q.tags.is_empty() && !q.pop());
    }
    #[test]
    fn suggests_fields_and_matching_statuses() {
        let q = Search { text: " hel ".into(), ..Default::default() };
        let v = q.suggestions(&Tally::of(&files(), &q).statuses);
        assert_eq!((v.len(), &v[0], v.last().unwrap()), (10, &(Key::Any, "hel".to_string()), &(Key::Status, "Held".to_string())));
        assert!(Search::default().suggestions(&BTreeSet::new()).is_empty());
    }
}
