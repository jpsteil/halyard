//! The schema browser: schemas, their tables and views, and their columns.
use super::hosts::count;
use super::theme::{self, palette};
use crate::edit::{ident, quoted};
use eframe::egui::*;
use std::collections::{BTreeMap, BTreeSet};

/// Something to look up in the catalog.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum What { Schemas, Tables(String), Columns(String, String) }
/// The most rows one lookup returns.
pub const MOST: usize = 50_000;
impl What {
    /// How many columns the lookup below asks for.
    fn width(&self) -> usize { match self { What::Schemas => 2, What::Tables(_) => 3, What::Columns(..) => 6 } }
    pub fn sql(&self) -> String {
        match self {
            What::Schemas => "SELECT SCHEMA_NAME, SCHEMA_TEXT FROM QSYS2.SYSSCHEMAS ORDER BY SCHEMA_NAME".into(),
            What::Tables(s) => format!("SELECT TABLE_NAME, TABLE_TYPE, TABLE_TEXT FROM QSYS2.SYSTABLES WHERE TABLE_SCHEMA = {} ORDER BY TABLE_NAME", quoted(s)),
            What::Columns(s, t) => format!("SELECT COLUMN_NAME, DATA_TYPE, LENGTH, NUMERIC_SCALE, IS_NULLABLE, COLUMN_TEXT FROM QSYS2.SYSCOLUMNS WHERE TABLE_SCHEMA = {} AND TABLE_NAME = {} ORDER BY ORDINAL_POSITION", quoted(s), quoted(t)),
        }
    }
}
type Found = Result<Vec<Vec<String>>, String>;
pub enum Pick { /// Put this at the cursor.
    Insert(String), /// Add this statement to the editor.
    Query(String) }

#[derive(Default)]
pub struct Browser { pub open: bool, find: String, /// `None` while on its way.
    got: BTreeMap<What, Option<Found>>, unfolded: BTreeSet<What> }

fn column_type(r: &[String]) -> String {
    let (t, len, scale) = (r[1].trim(), &r[2], &r[3]);
    match t { "DECIMAL" | "NUMERIC" => format!("{t}({len},{scale})"), "CHAR" | "VARCHAR" | "GRAPHIC" | "VARG" | "BINARY" | "VARBIN" => format!("{t}({len})"), _ => t.into() }
}
fn kind(code: &str) -> &'static str { match code { "V" => "view", "A" => "alias", "L" => "logical file", "M" => "materialized query", _ => "" } }

enum Line<'a> { Item { depth: usize, what: Option<What>, name: &'a str, detail: String, hint: &'a str, pick: Option<Pick>, table: Option<String> }, Note { depth: usize, text: String, retry: Option<What> } }

impl Browser {
    pub fn received(&mut self, w: What, mut r: Found) {
        // A reply can hold fewer columns than were asked for; show those as empty.
        if let Ok(v) = &mut r { for row in v { row.resize(w.width(), String::new()); } }
        self.got.insert(w, Some(r));
    }
    /// The names to show for a search: `schema.table`, or part of either.
    fn lines(&self) -> Vec<Line<'_>> {
        let q = self.find.trim().to_uppercase();
        let (qs, qt) = q.split_once(['.', '/']).map_or((q.as_str(), None), |(a, b)| (a, Some(b)));
        let mut out = vec![];
        let state = |out: &mut Vec<Line>, w: &What, depth: usize, empty: &str| match self.got.get(w) {
            None | Some(None) => out.push(Line::Note { depth, text: "Loading".into(), retry: None }),
            Some(Some(Err(e))) => out.push(Line::Note { depth, text: format!("Couldn't load. {e}"), retry: Some(w.clone()) }),
            Some(Some(Ok(v))) if v.is_empty() => out.push(Line::Note { depth, text: empty.into(), retry: None }),
            _ => {}
        };
        state(&mut out, &What::Schemas, 0, "No schemas");
        let Some(Some(Ok(schemas))) = self.got.get(&What::Schemas) else { return out };
        for s in schemas {
            let w = What::Tables(s[0].clone());
            let open = self.unfolded.contains(&w);
            let tables: &[Vec<String>] = match self.got.get(&w) { Some(Some(Ok(v))) if open => v, _ => &[] };
            let upper = s[0].to_uppercase();
            // With a plain search, a matching schema shows everything in it.
            let named = if qt.is_some() { upper.starts_with(qs) } else { upper.contains(qs) };
            let fits = |t: &str| { let t = t.to_uppercase(); match qt { Some(x) => t.contains(x), None => named || t.contains(qs) } };
            if !named && (qt.is_some() || !tables.iter().any(|t| fits(&t[0]))) { continue; }
            out.push(Line::Item { depth: 0, what: Some(w.clone()), name: &s[0], detail: String::new(), hint: &s[1], pick: None, table: None });
            if !open { continue; }
            state(&mut out, &w, 1, "No tables or views");
            for t in tables.iter().filter(|t| fits(&t[0])) {
                let full = format!("{}.{}", ident(&s[0]), ident(&t[0]));
                let c = What::Columns(s[0].clone(), t[0].clone());
                let open = self.unfolded.contains(&c);
                out.push(Line::Item { depth: 1, what: Some(c.clone()), name: &t[0], detail: kind(t[1].trim()).into(), hint: &t[2], pick: None, table: Some(full.clone()) });
                if !open { continue; }
                out.push(Line::Item { depth: 2, what: None, name: "Write a query for this", detail: String::new(), hint: "Adds SELECT * for this table to the editor", pick: Some(Pick::Query(format!("SELECT *\nFROM {full}"))), table: None });
                state(&mut out, &c, 2, "No columns");
                if let Some(Some(Ok(v))) = self.got.get(&c) { for r in v { out.push(Line::Item { depth: 2, what: None, name: &r[0], detail: format!("{}{}", column_type(r), if r[4].trim() == "N" { ", required" } else { "" }), hint: &r[5], pick: Some(Pick::Insert(ident(&r[0]))), table: None }); } }
            }
        }
        if out.is_empty() { out.push(Line::Note { depth: 0, text: "Nothing matches that".into(), retry: None }); }
        out
    }

    /// Draw the panel. `ask` looks something up.
    pub fn show(&mut self, ui: &mut Ui, mut ask: impl FnMut(What)) -> Option<Pick> {
        let p = palette(ui.ctx());
        let (mut toggle, mut retry, mut pick) = (None, None, None);
        if !self.got.contains_key(&What::Schemas) { retry = Some(What::Schemas); }
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Refresh").on_hover_text("Read the catalog again").clicked() { self.got.clear(); }
                ui.add(TextEdit::singleline(&mut self.find).id(Id::unique("schema-find")).hint_text("Find schema.table").desired_width(f32::INFINITY).margin(vec2(10.0, 6.0)));
            });
        });
        // Whatever is open and not loaded, after a refresh.
        for w in &self.unfolded { if !self.got.contains_key(w) && self.got.get(&What::Schemas).is_some_and(|s| s.is_some()) { retry = Some(w.clone()); } }
        let lines = self.lines();
        ui.spacing_mut().item_spacing.y = 0.0;
        const H: f32 = 26.0;
        ScrollArea::vertical().auto_shrink(false).show_rows(ui, H, lines.len(), |ui, range| for l in &lines[range] {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), H), Sense::click());
            let paint = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
            let left = |d: usize| r.left() + 8.0 + 14.0 * d as f32;
            match l {
                Line::Note { depth, text, retry: again } => {
                    paint.text(pos2(left(*depth) + 14.0, r.center().y), Align2::LEFT_CENTER, text, FontId::proportional(13.0), if again.is_some() { p.bad } else { p.dim });
                    if let Some(w) = again { if resp.on_hover_text(format!("{text}\nClick to try again")).clicked() { retry = Some(w.clone()); } }
                }
                Line::Item { depth, what, name, detail, hint, pick: chosen, table } => {
                    if resp.hovered() || resp.has_focus() { paint.rect_filled(r, 5, p.raised); }
                    let open = what.as_ref().is_some_and(|w| self.unfolded.contains(w));
                    if what.is_some() { theme::triangle(&paint, pos2(left(*depth) + 3.0, r.center().y), open, p.dim); }
                    let end = if detail.is_empty() { r.right() } else { paint.text(pos2(r.right() - 6.0, r.center().y), Align2::RIGHT_CENTER, detail, FontId::proportional(12.0), p.dim).left() - 6.0 };
                    let color = if matches!(chosen, Some(Pick::Query(_))) { p.accent } else { p.text };
                    paint.with_clip_rect(Rect::from_min_max(r.min, pos2(end, r.bottom())).intersect(ui.clip_rect())).text(pos2(left(*depth) + 14.0, r.center().y), Align2::LEFT_CENTER, *name, FontId::proportional(13.5), color);
                    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, open, *name));
                    let resp = resp.on_hover_text(if hint.trim().is_empty() { name.to_string() } else { format!("{name}\n{}", hint.trim()) });
                    if resp.clicked() {
                        if let Some(w) = what { toggle = Some(w.clone()); }
                        pick = match chosen { Some(Pick::Insert(s)) => Some(Pick::Insert(s.clone())), Some(Pick::Query(s)) => Some(Pick::Query(s.clone())), None => None };
                    }
                    if let Some(t) = table { resp.context_menu(|ui| {
                        ui.set_min_width(190.0);
                        if ui.button("Write a query for this").clicked() { pick = Some(Pick::Query(format!("SELECT *\nFROM {t}"))); }
                        if ui.button("Insert name").clicked() { pick = Some(Pick::Insert(t.clone())); }
                        if ui.button("Copy name").clicked() { ui.ctx().copy_text(t.clone()); }
                    }); }
                }
            }
        });
        if let Some(w) = toggle { if !self.unfolded.remove(&w) { if !self.got.contains_key(&w) { retry = Some(w.clone()); } self.unfolded.insert(w); } }
        if let Some(w) = retry { self.got.insert(w.clone(), None); ask(w); }
        pick
    }
    pub fn summary(&self) -> Option<String> { match self.got.get(&What::Schemas)? { Some(Ok(v)) => Some(count(v.len() as u64, "schema")), _ => None } }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn names(b: &Browser) -> String { b.lines().iter().map(|l| match l { Line::Item { name, .. } => name.to_string(), Line::Note { text, .. } => format!("({text})") }).collect::<Vec<_>>().join(" ") }
    #[test]
    fn searching_the_tree() {
        let mut b = Browser::default();
        let row = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(names(&b), "(Loading)");
        b.received(What::Schemas, Ok(vec![row(&["DATA", ""]), row(&["TESTDATA", ""])]));
        let w = What::Tables("DATA".into());
        b.received(w.clone(), Ok(vec![row(&["ORDERS", "T", ""]), row(&["Odd one", "V", ""])]));
        assert_eq!(names(&b), "DATA TESTDATA");
        b.unfolded.insert(w);
        for (q, want) in [("", "DATA ORDERS Odd one TESTDATA"), ("ord", "DATA ORDERS"), ("test", "TESTDATA"), ("data.od", "DATA Odd one"), ("zzz", "(Nothing matches that)")] { b.find = q.into(); assert_eq!(names(&b), want, "{q}"); }
        b.find.clear();
        let c = What::Columns("DATA".into(), "Odd one".into());
        b.unfolded.insert(c.clone());
        b.received(c.clone(), Err("no".into()));
        assert!(names(&b).contains("Odd one Write a query for this (Couldn't load. no)"));
        assert!(b.lines().iter().any(|l| matches!(l, Line::Item { pick: Some(Pick::Query(q)), .. } if q == "SELECT *\nFROM DATA.\"Odd one\"")));
        b.received(c, Ok(vec![row(&["AMT", "DECIMAL", "9", "2", "N", ""])]));
        assert!(b.lines().iter().any(|l| matches!(l, Line::Item { detail, .. } if detail == "DECIMAL(9,2), required")));
        // Short replies are shown as far as they go.
        for n in 0..6 {
            let short = |w: &What| Ok(vec![vec!["X".to_string(); n.min(w.width())]]);
            let (t, c) = (What::Tables(if n == 0 { "" } else { "X" }.into()), What::Columns(if n == 0 { "" } else { "X" }.into(), if n == 0 { "" } else { "X" }.into()));
            for w in [What::Schemas, t, c] { let r = short(&w); b.unfolded.insert(w.clone()); b.received(w, r); }
            assert_eq!(b.lines().len(), 4, "{n}");
        }
        assert!(What::Tables("O'X".into()).sql().contains("'O''X'"));
    }
}
