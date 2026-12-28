//! A results grid: sortable, resizable columns, row selection, search and copy.
//! Only the visible cells are drawn, so size doesn't matter.
use super::theme::{self, palette};
use crate::export;
use crate::host::database::{Rows, Value};
use eframe::egui::{scroll_area::{DragScroll, ScrollSource}, *};
use std::collections::BTreeSet;
use std::sync::Arc;

const HEIGHT: f32 = 26.0;
const FONT: f32 = 13.0;
const WIDEST: f32 = 300.0;

#[derive(Default)]
pub struct Grid {
    pub data: Arc<Rows>,
    /// Row numbers in display order.
    pub order: Vec<usize>,
    /// Number shown for the first row.
    pub first: usize,
    widths: Vec<f32>, sort: Option<(usize, bool)>,
    /// Selected positions in `order`, where a range starts, and the current one.
    selected: BTreeSet<usize>, anchor: usize, pub current: usize,
    pub find: String, hits: Vec<(usize, usize)>, pub hit: usize, found_for: String,
    goto: Option<(usize, usize)>,
    /// Which columns can be changed, and the one the user wants to.
    pub editable: Vec<bool>, pub edit: Option<usize>,
}

fn number(v: &Value) -> Option<f64> { match v { Value::Number(n) => n.parse().ok(), _ => None } }
fn compare(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (number(a), number(b)) { (Some(x), Some(y)) => x.total_cmp(&y), _ => a.show().to_lowercase().cmp(&b.show().to_lowercase()) }
}
/// Sort by one column. Nulls come last either way, and ties keep their order.
pub fn sorted(d: &Rows, sort: Option<(usize, bool)>) -> Vec<usize> {
    let mut v: Vec<usize> = (0..d.rows.len()).collect();
    if let Some((c, desc)) = sort {
        v.sort_by(|&a, &b| {
            let (x, y) = (&d.rows[a][c], &d.rows[b][c]);
            (*x == Value::Null).cmp(&(*y == Value::Null)).then_with(|| { let o = compare(x, y); if desc { o.reverse() } else { o } })
        });
    }
    v
}
/// One line, short enough to lay out quickly.
fn flat(s: &str, max: usize) -> String {
    let mut out: String = s.chars().take(max).map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c }).collect();
    if s.chars().nth(max).is_some() { out.push('…'); }
    out
}

impl Grid {
    pub fn new(data: Arc<Rows>, first: usize) -> Grid { Grid { order: sorted(&data, None), data, first, ..Default::default() } }
    /// Show another page of the same query, keeping widths, sorting and search.
    pub fn replace(&mut self, data: Arc<Rows>, first: usize) {
        let same = self.data.columns == data.columns;
        let (widths, sort, find, editable) = (std::mem::take(&mut self.widths), self.sort, std::mem::take(&mut self.find), std::mem::take(&mut self.editable));
        *self = Grid::new(data, first);
        self.editable = editable;
        self.find = find;
        if same { self.widths = widths; self.sort = sort; self.order = sorted(&self.data, sort); }
        if !self.order.is_empty() { self.goto = Some((0, 0)); }
        self.search();
    }
    fn fit(&self, ui: &Ui, c: usize, rows: usize, limit: f32) -> f32 {
        let font = FontId::proportional(FONT);
        let head = ui.fonts_mut(|f| f.layout_no_wrap(self.data.columns[c].name.clone(), FontId::new(FONT, theme::medium()), Color32::WHITE).size().x) + 34.0;
        let longest = self.order.iter().take(rows).map(|&r| flat(&self.data.rows[r][c].show(), 160)).max_by_key(|s| s.chars().count()).unwrap_or_default();
        let body = ui.fonts_mut(|f| f.layout_no_wrap(longest, font, Color32::WHITE).size().x) + 22.0;
        head.max(body).clamp(56.0, limit)
    }
    pub fn set_sort(&mut self, s: Option<(usize, bool)>) {
        self.sort = s;
        // The current row stays current wherever it lands.
        let row = self.order.get(self.current).copied();
        self.order = sorted(&self.data, s);
        self.current = row.and_then(|r| self.order.iter().position(|&x| x == r)).unwrap_or(0);
        self.selected.clear();
        self.search();
    }
    pub fn go(&mut self, at: usize) {
        if self.order.is_empty() { return; }
        self.current = at.min(self.order.len() - 1);
        self.anchor = self.current;
        self.selected = [self.current].into();
        self.goto = Some((self.current, usize::MAX));
    }
    pub fn select_all(&mut self) { self.selected = (0..self.order.len()).collect(); }
    /// Selected rows in display order, or every row when nothing is selected.
    pub fn picked(&self) -> Vec<usize> {
        if self.selected.is_empty() { self.order.clone() } else { self.selected.iter().filter_map(|&i| self.order.get(i).copied()).collect() }
    }
    pub fn selected(&self) -> usize { self.selected.len() }
    pub fn copy(&self, ctx: &Context, headings: bool) -> usize {
        let v = self.picked();
        ctx.copy_text(export::tabbed(&self.data, &v, headings));
        v.len()
    }

    /// Look for `find` in every loaded cell.
    pub fn search(&mut self) {
        let q = self.find.trim().to_lowercase();
        self.found_for = self.find.clone();
        self.hit = 0;
        self.hits.clear();
        if q.is_empty() { return; }
        for (at, &r) in self.order.iter().enumerate() {
            for (c, v) in self.data.rows[r].iter().enumerate() { if *v != Value::Null && v.show().to_lowercase().contains(&q) { self.hits.push((at, c)); } }
        }
    }
    pub fn searched(&mut self) { if self.found_for != self.find { self.search(); self.goto = self.hits.first().copied(); } }
    pub fn step(&mut self, back: bool) {
        let n = self.hits.len();
        if n == 0 { return; }
        self.hit = (self.hit + if back { n - 1 } else { 1 }) % n;
        self.goto = Some(self.hits[self.hit]);
    }
    /// Show a cell's new value.
    pub fn put(&mut self, row: usize, col: usize, v: Value) {
        if let Some(x) = Arc::make_mut(&mut self.data).rows.get_mut(row).and_then(|r| r.get_mut(col)) { *x = v; }
        self.search();
    }
    pub fn found(&self) -> usize { self.hits.len() }

    /// Draw the grid. Returns true when the current row should open on its own.
    pub fn show(&mut self, ui: &mut Ui) -> bool {
        let p = palette(ui.ctx());
        let d = self.data.clone();
        if self.widths.len() != d.columns.len() { self.widths = (0..d.columns.len()).map(|c| self.fit(ui, c, 200, WIDEST)).collect(); }
        let id = ui.scope_id().with("grid");
        let area = ui.available_rect_before_wrap();
        let gutter = 18.0 + 8.0 * (self.first + self.order.len()).max(100).to_string().len() as f32;
        let head = Rect::from_min_max(pos2(area.left() + gutter, area.top()), pos2(area.right(), area.top() + HEIGHT + 4.0));
        let body = Rect::from_min_max(pos2(head.left(), head.bottom()), area.max);
        let edges: Vec<f32> = std::iter::once(0.0).chain(self.widths.iter().scan(0.0, |x, w| { *x += w; Some(*x) })).collect();
        let total = vec2(edges[edges.len() - 1], self.order.len() as f32 * HEIGHT);
        let mut open = false;

        let mut child = ui.new_child(UiBuilder::new().max_rect(body).id_salt("grid-body"));
        let mut scroll = ScrollArea::both().auto_shrink(false).id_salt("cells").scroll_source(ScrollSource { drag: DragScroll::Never, ..ScrollSource::ALL });
        if let Some((row, col)) = self.goto.take() {
            let old = child.ctx().data(|m| m.get_temp::<Vec2>(id)).unwrap_or_default();
            let near = |now: f32, lo: f32, hi: f32, room: f32| if lo < now { lo } else if hi > now + room { hi - room } else { now };
            let room = body.size() - vec2(14.0, 14.0);
            let y = row as f32 * HEIGHT;
            let mut to = vec2(old.x, near(old.y, y, y + HEIGHT, room.y));
            if col < d.columns.len() { to.x = near(old.x, edges[col], edges[col + 1], room.x); }
            scroll = scroll.scroll_offset(to.max(Vec2::ZERO));
        }
        let out = scroll.show_viewport(&mut child, |ui, view| {
            ui.set_min_size(total);
            let origin = ui.min_rect().min;
            let grid = Rect::from_min_size(origin + view.min.to_vec2(), view.size());
            let resp = ui.interact(grid, id, Sense::click_and_drag());
            resp.widget_info(|| WidgetInfo::labeled(Role::ListBox, true, format!("Results, {} rows", self.order.len())));
            let count = self.order.len();
            let row_at = move |y: f32| { let r = ((y - origin.y) / HEIGHT).floor(); (r >= 0.0 && (r as usize) < count).then_some(r as usize) };
            let over = resp.interact_pointer_pos().and_then(|q| row_at(q.y));
            if resp.clicked() || resp.drag_started() || resp.secondary_clicked() { resp.request_focus(); }
            if let Some(r) = over {
                let m = ui.input(|i| i.modifiers);
                if resp.clicked() && m.shift { self.selected = (self.anchor.min(r)..=self.anchor.max(r)).collect(); }
                else if resp.clicked() && m.command { if !self.selected.remove(&r) { self.selected.insert(r); } self.anchor = r; }
                else if resp.clicked() || resp.drag_started_by(PointerButton::Primary) || (resp.secondary_clicked() && !self.selected.contains(&r)) { self.selected = [r].into(); self.anchor = r; }
                else if resp.dragged_by(PointerButton::Primary) { self.selected = (self.anchor.min(r)..=self.anchor.max(r)).collect(); }
                if resp.clicked() || resp.dragged() || resp.secondary_clicked() { self.current = r; }
                if resp.double_clicked() { open = true; }
            }
            // A right click aims at one cell as well as a row.
            if resp.secondary_clicked() {
                let c = resp.interact_pointer_pos().map_or(0, |q| edges.partition_point(|e| *e <= q.x - origin.x).saturating_sub(1)).min(d.columns.len().saturating_sub(1));
                ui.data_mut(|m| m.insert_temp(id.with("cell"), c));
            }
            if !self.order.is_empty() { Popup::context_menu(&resp).show(|ui| {
                ui.set_min_width(190.0);
                let c = ui.data(|m| m.get_temp::<usize>(id.with("cell"))).unwrap_or(0);
                if ui.button("Copy").clicked() { self.copy(ui.ctx(), false); }
                if ui.button("Copy with headings").clicked() { self.copy(ui.ctx(), true); }
                if let Some(v) = self.order.get(self.current).and_then(|&r| d.rows[r].get(c)) { if ui.button("Copy this cell").clicked() { ui.ctx().copy_text(v.show().into_owned()); } }
                if self.editable.get(c) == Some(&true) && ui.button("Edit this cell…").clicked() { self.edit = Some(c); }
                ui.separator();
                if ui.button("Select all").clicked() { self.select_all(); }
                if ui.button("Show as a record").clicked() { open = true; }
            }); }
            if resp.has_focus() {
                ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { vertical_arrows: true, horizontal_arrows: false, tab: false, escape: false }));
                let page = (view.height() / HEIGHT).max(2.0) as usize - 1;
                let (last, now) = (self.order.len().saturating_sub(1), self.current);
                let (to, shift, copy, all, enter) = ui.input(|i| {
                    let k = |k| i.key_pressed(k);
                    let to = if k(Key::ArrowDown) { Some(now + 1) } else if k(Key::ArrowUp) { Some(now.saturating_sub(1)) } else if k(Key::PageDown) { Some(now + page) } else if k(Key::PageUp) { Some(now.saturating_sub(page)) }
                        else if k(Key::Home) { Some(0) } else if k(Key::End) { Some(last) } else { None };
                    (to, i.modifiers.shift, i.events.iter().any(|e| matches!(e, Event::Copy)), i.modifiers.command && k(Key::A), k(Key::Enter))
                });
                if let Some(t) = to {
                    let from = self.anchor;
                    self.go(t);
                    if shift { self.anchor = from; self.selected = (from.min(self.current)..=from.max(self.current)).collect(); }
                }
                if copy { self.copy(ui.ctx(), false); }
                if all { self.select_all(); }
                open |= enter && !self.order.is_empty();
            }

            let paint = ui.painter();
            let (top, end) = ((view.top() / HEIGHT) as usize, ((view.bottom() / HEIGHT).ceil() as usize).min(self.order.len()));
            let left = edges.partition_point(|e| *e <= view.left()).saturating_sub(1);
            let hovered = resp.hover_pos().and_then(|q| row_at(q.y));
            let here = self.hits.get(self.hit).copied();
            for at in top..end {
                let y = origin.y + at as f32 * HEIGHT;
                let line = Rect::from_min_size(pos2(grid.left(), y), vec2(grid.width().min(total.x - view.left()), HEIGHT));
                if self.selected.contains(&at) { paint.rect_filled(line, 0, p.accent.gamma_multiply(0.20)); }
                else if hovered == Some(at) { paint.rect_filled(line, 0, p.raised); }
                else if at % 2 == 1 { paint.rect_filled(line, 0, p.side.gamma_multiply(0.7)); }
                for c in left..d.columns.len() {
                    if edges[c] > view.right() { break; }
                    let v = &d.rows[self.order[at]][c];
                    let cell = Rect::from_min_size(pos2(origin.x + edges[c], y), vec2(self.widths[c], HEIGHT));
                    if !self.hits.is_empty() && self.hits.binary_search(&(at, c)).is_ok() {
                        paint.rect_filled(cell.shrink(1.0), 3, if here == Some((at, c)) { p.accent.gamma_multiply(0.75) } else { p.accent.gamma_multiply(0.28) });
                    }
                    let inner = cell.shrink2(vec2(9.0, 0.0));
                    let color = match v { Value::Null | Value::Bad => p.dim.gamma_multiply(0.7), _ if here == Some((at, c)) => p.on_accent, _ => p.text };
                    let text = if *v == Value::Null { "null".to_string() } else { flat(&v.show(), (self.widths[c] / 4.0) as usize) };
                    let galley = paint.layout_no_wrap(text, FontId::proportional(FONT), color);
                    // Long numbers keep their first digits in view.
                    let x = if d.columns[c].numeric() && galley.size().x <= inner.width() { inner.right() - galley.size().x } else { inner.left() };
                    paint.with_clip_rect(inner.expand2(vec2(5.0, 0.0)).intersect(ui.clip_rect())).galley(pos2(x, cell.center().y - galley.size().y / 2.0), galley, color);
                }
            }
            for c in left..d.columns.len() {
                let x = origin.x + edges[c + 1] - 0.5;
                if x > grid.right() { break; }
                paint.line_segment([pos2(x, grid.top()), pos2(x, grid.bottom().min(origin.y + total.y))], Stroke::new(1.0, p.line.gamma_multiply(0.6)));
            }
        });
        let offset = out.state.clamped_offset();
        ui.ctx().data_mut(|m| m.insert_temp(id, offset));

        // Row numbers and headings follow the body's scroll position.
        let side = ui.painter().with_clip_rect(Rect::from_min_max(pos2(area.left(), body.top()), pos2(body.left(), body.bottom())));
        for at in (offset.y / HEIGHT) as usize..self.order.len() {
            let y = body.top() + at as f32 * HEIGHT - offset.y;
            if y > body.bottom() { break; }
            side.text(pos2(body.left() - 9.0, y + HEIGHT / 2.0), Align2::RIGHT_CENTER, self.first + at, FontId::proportional(12.0), if at == self.current && self.selected.contains(&at) { p.accent } else { p.dim });
        }
        let clip = head.intersect(ui.clip_rect());
        ui.painter().rect_filled(Rect::from_min_max(area.min, head.max), 0, p.side);
        ui.painter().line_segment([pos2(area.left(), head.bottom()), head.right_bottom()], Stroke::new(1.0, p.line));
        let mut sort = None;
        let mut hui = ui.new_child(UiBuilder::new().max_rect(head).id_salt("grid-head"));
        hui.set_clip_rect(clip);
        for (c, col) in d.columns.iter().enumerate() {
            let cell = Rect::from_min_size(pos2(head.left() + edges[c] - offset.x, head.top()), vec2(self.widths[c], head.height()));
            if cell.right() < head.left() || cell.left() > head.right() { continue; }
            let r = hui.interact(cell, id.with(("head", c)), Sense::click()).on_hover_text(format!("{}, {}", col.name, col.type_name()));
            let on = self.sort.filter(|s| s.0 == c);
            r.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Sort by {}{}", col.name, match on { Some((_, true)) => ", sorted descending", Some(_) => ", sorted ascending", None => "" })));
            if r.hovered() { hui.painter().rect_filled(cell, 0, p.raised); }
            // Ascending, then descending, then the order the system sent.
            if r.clicked() { sort = Some(match on { None => Some((c, false)), Some((_, false)) => Some((c, true)), _ => None }); }
            r.context_menu(|ui| {
                ui.set_min_width(190.0);
                if ui.button("Sort ascending").clicked() { sort = Some(Some((c, false))); }
                if ui.button("Sort descending").clicked() { sort = Some(Some((c, true))); }
                if ui.button("Original order").clicked() { sort = Some(None); }
                ui.separator();
                if ui.button("Fit column to contents").clicked() { self.widths[c] = self.fit(ui, c, 5000, 600.0); }
                if ui.button("Copy column name").clicked() { ui.ctx().copy_text(col.name.clone()); }
            });
            let inner = cell.shrink2(vec2(9.0, 0.0));
            let paint = hui.painter().with_clip_rect(inner.expand2(vec2(4.0, 0.0)).intersect(clip));
            let galley = paint.layout_no_wrap(flat(&col.name, 130), FontId::new(FONT, theme::medium()), if on.is_some() { p.text } else { p.dim });
            let arrow = if on.is_some() { 14.0 } else { 0.0 };
            let x = if col.numeric() && galley.size().x + arrow <= inner.width() { inner.right() - galley.size().x - arrow } else { inner.left() };
            let right = (x + galley.size().x + 9.0).min(inner.right() - 5.0);
            paint.galley(pos2(x, cell.center().y - galley.size().y / 2.0), galley, p.text);
            if let Some((_, desc)) = on { let s = if desc { 2.5 } else { -2.5 }; let m = pos2(right, cell.center().y); paint.add(Shape::convex_polygon(vec![m + vec2(-4.0, -s), m + vec2(4.0, -s), m + vec2(0.0, s)], p.accent, Stroke::NONE)); }
            let grip = Rect::from_center_size(cell.right_center(), vec2(9.0, cell.height()));
            let g = hui.interact(grip, id.with(("grip", c)), Sense::click_and_drag()).on_hover_cursor(CursorIcon::ResizeColumn);
            hui.painter().line_segment([cell.right_top() - vec2(0.5, -5.0), cell.right_bottom() - vec2(0.5, 5.0)], Stroke::new(1.0, if g.hovered() || g.dragged() { p.accent } else { p.line }));
            if g.dragged() { self.widths[c] = (self.widths[c] + g.drag_delta().x).clamp(40.0, 1200.0); }
            if g.double_clicked() { self.widths[c] = self.fit(ui, c, 5000, 600.0); }
        }
        if let Some(s) = sort { self.set_sort(s); }
        ui.allocate_rect(area, Sense::hover());
        open
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::database::Column;
    fn grid() -> Grid {
        let n = |s: &str| Value::Number(s.into());
        Grid::new(Arc::new(Rows { columns: vec![Column::test("N", 497), Column::test("T", 449)], complete: true,
            rows: vec![vec![n("10"), Value::Text("b".into())], vec![Value::Null, Value::Text("A".into())], vec![n("9.5"), Value::Text("null b".into())], vec![n("-3"), Value::Null]] }), 1)
    }
    #[test]
    fn sorting_is_numeric_with_nulls_last() {
        let g = grid();
        assert_eq!(sorted(&g.data, Some((0, false))), [3, 2, 0, 1]);
        assert_eq!(sorted(&g.data, Some((0, true))), [0, 2, 3, 1]);
        assert_eq!(sorted(&g.data, Some((1, false))), [1, 0, 2, 3]);
        assert_eq!(sorted(&g.data, None), [0, 1, 2, 3]);
    }
    #[test]
    fn search_and_selection_follow_the_sort() {
        let mut g = grid();
        g.find = "B".into();
        g.search();
        assert_eq!(g.hits, [(0, 1), (2, 1)]);
        g.go(2);
        g.set_sort(Some((0, false)));
        assert_eq!((g.hits.clone(), g.current, g.selected()), (vec![(1, 1), (2, 1)], 1, 0));
        // A null isn't the word "null".
        g.find = "null".into();
        g.search();
        assert_eq!(g.hits, [(1, 1)]);
        assert_eq!(g.picked(), [3, 2, 0, 1]);
        g.go(99);
        assert_eq!(g.picked(), [1]);
        g.step(true);
        assert_eq!(g.hit, 0);
    }
}
