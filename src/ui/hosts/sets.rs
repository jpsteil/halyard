//! Library sets: libraries kept together under a name, to work with in Source.
//! They only decide what's listed. The job's library list is never changed.
use super::*;

/// A new set, or changes to one.
pub(super) struct SetDialog { was: Option<String>, name: String, libraries: String, focused: bool }
/// The libraries someone typed, in capitals and once each, or what's wrong with one.
fn typed(s: &str) -> Result<Vec<String>, String> {
    let mut v: Vec<String> = vec![];
    for n in s.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';')).filter(|n| !n.is_empty()) {
        if let Some(w) = members::bad_name(n, "library") { return Err(w); }
        let n = n.to_uppercase();
        if !v.contains(&n) { v.push(n); }
    }
    Ok(v)
}
const USUAL: &str = "Library list";
/// The same, in a compile.
pub(super) const MINE: &str = "Your library list";

impl HostTab {
    /// What to ask for to list a place. The top level is the chosen set, if there is one.
    pub(super) fn sources(&self, place: String) -> Ask {
        match self.set.as_ref().and_then(|s| self.sets.now.sets.get(s)).filter(|_| place.trim().trim_matches('/').is_empty()) { Some(v) => Ask::Set(v.clone()), None => Ask::Sources(place) }
    }
    pub(super) fn keep_sets(&mut self, f: impl FnOnce(&mut crate::history::Sets)) -> bool {
        let r = self.sets.change(f);
        if let Err(e) = &r { self.error = Some(format!("The library sets couldn't be saved. {e}")); }
        r.is_ok()
    }
    /// Work with a set, or with the library list.
    fn choose_set(&mut self, set: Option<String>) {
        let kept = self.keep_sets(|s| s.chosen = set.clone());
        let wrong = self.error.take().filter(|_| !kept);
        self.set = set;
        // Another set's libraries mustn't show under this one's name if listing fails.
        (self.dir, self.path_edit, self.filter) = Default::default();
        self.items.clear();
        self.send(self.sources(String::new()));
        self.error = wrong;
    }
    pub(super) fn set_picker(&mut self, ui: &mut Ui) {
        let (mut pick, mut open) = (None, None);
        let r = ui.add_enabled_ui(!self.busy, |ui| ComboBox::from_id_salt("library-set").width(150.0).selected_text(self.set.as_deref().unwrap_or(USUAL)).show_ui(ui, |ui| {
            if ui.selectable_label(self.set.is_none(), USUAL).clicked() { pick = Some(None); }
            for n in self.sets.now.sets.keys() { if ui.selectable_label(self.set.as_ref() == Some(n), n).clicked() { pick = Some(Some(n.clone())); } }
            ui.separator();
            if ui.selectable_label(false, "New set…").clicked() { open = Some(None); }
            if let Some(n) = &self.set { if ui.selectable_label(false, "Edit this set…").clicked() { open = Some(Some(n.clone())); } }
        })).inner.response.on_hover_text("The libraries to work with: your library list, or a set of your own");
        // Other tabs and windows change them as well.
        if r.clicked() && let Err(e) = self.sets.reload() { self.error = Some(format!("The library sets can't be read. {e}")); }
        if !self.busy {
            if self.set.as_ref().is_some_and(|s| !self.sets.now.sets.contains_key(s)) { self.choose_set(None); }
        }
        if let Some(s) = pick { self.choose_set(s); }
        if let Some(s) = open { self.open_set(s, ""); }
    }
    pub(super) fn open_set(&mut self, was: Option<String>, libraries: &str) {
        let libraries = was.as_ref().and_then(|n| self.sets.now.sets.get(n)).map_or(libraries.into(), |v| v.join("\n"));
        self.set_dialog = Some(SetDialog { name: was.clone().unwrap_or_default(), was, libraries, focused: false });
    }
    /// What right-clicking a library offers.
    pub(super) fn set_menu(&mut self, ui: &mut Ui, library: &str) {
        ui.menu_button("Add to set", |ui| {
            let mut to = None;
            for (n, v) in &self.sets.now.sets { if ui.add_enabled(!v.iter().any(|l| l == library), Button::new(n)).on_disabled_hover_text("Already in it").clicked() { to = Some(n.clone()); } }
            if !self.sets.now.sets.is_empty() { ui.separator(); }
            if ui.button("New set…").clicked() { self.open_set(None, library); }
            if let Some(n) = to {
                // It may have gone from there, or gained this library, in another tab.
                let mut there = false;
                if self.keep_sets(|s| if let Some(v) = s.sets.get_mut(&n) { there = true; if !v.iter().any(|l| l == library) { v.push(library.into()); } }) {
                    if there { self.note = Some(format!("Added {library} to {n}")); } else { self.error = Some(format!("The set {n} isn't there any more")); }
                }
            }
        });
        if let Some(n) = self.set.clone() && ui.button("Remove from this set").on_hover_text("The library itself stays on the system").clicked() {
            if self.keep_sets(|s| if let Some(v) = s.sets.get_mut(&n) { v.retain(|l| l != library); }) { self.items.retain(|i| i.name != library); self.note = Some(format!("Removed {library} from {n}")); }
        }
    }
    #[cfg(test)]
    pub fn working_with(&self) -> (Option<&str>, Vec<&str>) { (self.set.as_deref(), self.items.iter().map(|i| i.name.as_str()).collect()) }
    pub(super) fn set_dialog(&mut self, ctx: &Context) {
        let Some(mut d) = self.set_dialog.take() else { return };
        let p = palette(ctx);
        let (mut save, mut delete, mut close) = (false, false, false);
        let libraries = typed(&d.libraries);
        let m = Modal::new(Id::unique("library-set")).frame(theme::dialog(ctx)).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading(if d.was.is_some() { "Edit library set" } else { "New library set" });
            theme::dim(ui, "Source can list these libraries, and a compile can look in them, in this order. Your library list on the system stays as it is.");
            let r = theme::field(ui, "Name", &mut d.name, "Such as Payroll", false);
            if !std::mem::replace(&mut d.focused, true) { r.request_focus(); }
            let l = ui.label(RichText::new("Libraries").small().color(p.dim));
            ScrollArea::vertical().max_height(220.0).show(ui, |ui| ui.add(TextEdit::multiline(&mut d.libraries).hint_text("One on each line, or with spaces between").desired_rows(6).desired_width(f32::INFINITY).margin(vec2(10.0, 7.0))).labelled_by(l.id));
            let name = d.name.trim();
            let taken = |n: &String| n.to_lowercase() == name.to_lowercase() && Some(n) != d.was.as_ref();
            let wrong = if [USUAL, MINE].iter().any(|u| u.to_lowercase() == name.to_lowercase()) || self.sets.now.sets.keys().any(taken) { Some("That name is already used".to_string()) } else { libraries.as_ref().err().cloned() };
            if let Some(w) = &wrong { ui.colored_label(p.bad, w); }
            let ready = wrong.is_none() && !name.is_empty() && libraries.as_ref().is_ok_and(|v| !v.is_empty());
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                save = ui.add_enabled_ui(ready, |ui| primary(ui, "Save")).inner.clicked() || ready && r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                close = ui.button("Cancel").clicked();
                if d.was.is_some() { delete = ui.add(Button::new(RichText::new("Delete set").color(p.bad))).on_hover_text("The libraries themselves stay on the system").clicked(); }
            });
        });
        // Opened from a compile, which goes on afterwards. What Source lists only follows a new name.
        let compiling = self.editor.is_some();
        let (mut kept, mut to) = (false, None);
        if save {
            let (name, v) = (d.name.trim().to_string(), libraries.unwrap_or_default());
            kept = self.keep_sets(|s| {
                if let Some(w) = &d.was { s.sets.remove(w); if s.compile.as_ref() == Some(w) { s.compile = Some(name.clone()); } }
                if compiling { s.compile = Some(name.clone()); }
                s.sets.insert(name.clone(), v);
            });
            to = Some(name);
        } else if delete { kept = self.keep_sets(|s| if let Some(w) = &d.was { s.sets.remove(w); if s.compile.as_ref() == Some(w) { s.compile = None; } }); }
        else if !close && !m.should_close() { self.set_dialog = Some(d); return; }
        if !compiling { if kept { self.choose_set(to); } return; }
        if kept && d.was.is_some() && self.set == d.was { self.set = to; }
        self.plan_compile();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn typed_libraries_are_checked() {
        assert_eq!(super::typed(" paylib, PAYDATA\nqgpl;paylib ").unwrap(), ["PAYLIB", "PAYDATA", "QGPL"]);
        assert!(super::typed("ok 1bad").is_err() && super::typed("a') or 1=1").is_err() && super::typed(" \n").unwrap().is_empty());
    }
}
