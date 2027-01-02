//! Colours, type and shared widgets.
use crate::term::screen::Color;
use eframe::egui::*;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool, pub bg: Color32, pub side: Color32, pub raised: Color32, pub line: Color32, pub text: Color32, pub dim: Color32,
    pub accent: Color32, pub on_accent: Color32, pub good: Color32, pub bad: Color32, pub screen: Color32, pub input: Color32,
}
const fn c(v: u32) -> Color32 { Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8) }

pub const DARK: Palette = Palette { dark: true, bg: c(0x151B22), side: c(0x10151B), raised: c(0x1F2831), line: c(0x2C3742), text: c(0xE4E9ED), dim: c(0x93A1AD),
    accent: c(0xF08A4B), on_accent: c(0x1C120B), good: c(0x6CC79A), bad: c(0xF0776C), screen: c(0x0D1216), input: c(0x18212A) };
pub const LIGHT: Palette = Palette { dark: false, bg: c(0xF7F8F8), side: c(0xECEFF1), raised: c(0xFFFFFF), line: c(0xD3DADF), text: c(0x1B2730), dim: c(0x5A6974),
    accent: c(0xB94E12), on_accent: c(0xFFFFFF), good: c(0x1E7A4C), bad: c(0xB8322A), screen: c(0xFDFDFC), input: c(0xEDF1F4) };

pub const SANS: &[u8] = include_bytes!("../../assets/FiraSans-Regular.otf");
pub const MEDIUM: &[u8] = include_bytes!("../../assets/FiraSans-Medium.otf");
pub const MONO: &[u8] = include_bytes!("../../assets/FiraMono-Regular.otf");

/// Every theme in menu order. "System" follows the desktop.
pub const THEMES: [&str; 9] = ["System", "Light", "Dark", "Slate", "Lagoon", "Forest", "Plum", "Mocha", "Graphite"];
/// The tinted themes, with Mailbench's colours: surface, panel, line, accent text, text and muted text.
const TINTED: [(&str, [u32; 6]); 6] = [
    ("Slate", [0x2B3444, 0x364154, 0x566479, 0xA3C5FB, 0xE8EDF5, 0xB3BFD0]), ("Lagoon", [0x1F3A40, 0x29484F, 0x47696F, 0x7FD6DE, 0xE4F1F2, 0xA9C4C8]),
    ("Forest", [0x26382F, 0x31463B, 0x506A5B, 0x8FDCB0, 0xE8F0EA, 0xB0C4B7]), ("Plum", [0x352C42, 0x423753, 0x62547A, 0xCDB4FA, 0xEEE9F5, 0xC0B4D0]),
    ("Mocha", [0x3A322C, 0x483E37, 0x6A5D53, 0xF2BD8F, 0xF3ECE5, 0xC9BBAE]), ("Graphite", [0x3A3D42, 0x474B51, 0x666B73, 0xADCBFA, 0xF0F1F3, 0xC1C5CB])];
pub fn mix(a: Color32, b: Color32, share: f32) -> Color32 {
    let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * share).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}
/// The colours of a named theme. "System" is the dark ones here; see `apply`.
pub fn named(theme: &str) -> Palette {
    if theme == "Light" { return LIGHT; }
    let Some((_, v)) = TINTED.iter().find(|t| t.0 == theme) else { return DARK };
    let [bg, side, line, accent, text, dim] = v.map(c);
    Palette { dark: true, bg, side, raised: mix(side, line, 0.35), line, text, dim, accent, on_accent: mix(bg, Color32::BLACK, 0.55),
        good: c(0x93DBA8), bad: c(0xF9A49C), screen: mix(bg, Color32::BLACK, 0.32), input: mix(bg, Color32::BLACK, 0.16) }
}
/// The same, but "System" is whichever the desktop asks for.
pub fn worn(ctx: &Context, theme: &str) -> Palette { if theme == "System" && ctx.system_theme().unwrap_or(ctx.options(|o| o.fallback_theme)) == Theme::Light { LIGHT } else { named(theme) } }
fn dark_now() -> Id { Id::unique("dark-palette") }
pub fn palette(ctx: &Context) -> Palette { if ctx.theme() == Theme::Light { LIGHT } else { ctx.data(|d| d.get_temp(dark_now())).unwrap_or(DARK) } }
/// Switch every window to a theme.
pub fn apply(ctx: &Context, theme: &str) {
    let p = named(theme);
    if p.dark { ctx.data_mut(|d| d.insert_temp(dark_now(), p)); ctx.set_visuals_of(Theme::Dark, visuals(p)); }
    ctx.set_theme(match theme { "System" => ThemePreference::System, _ if p.dark => ThemePreference::Dark, _ => ThemePreference::Light });
}

impl Palette {
    /// The same colours for the web console.
    pub fn css(&self, dot: Color32) -> String {
        let warn = if self.dark { c(0xE5B95C) } else { c(0x8A5A00) };
        let all = [("bg", self.bg), ("side", self.side), ("raised", self.raised), ("line", self.line), ("text", self.text), ("dim", self.dim), ("accent", self.accent), ("on-accent", self.on_accent), ("good", self.good), ("bad", self.bad), ("warn", warn), ("input", self.input), ("dot", dot)];
        let v: String = all.iter().map(|(n, c)| format!("--{n}:#{:02x}{:02x}{:02x};", c.r(), c.g(), c.b())).collect();
        format!(":root{{--scheme:{};{v}}}", if self.dark { "dark" } else { "light" })
    }
    pub fn host(&self, col: Color) -> Color32 {
        let (d, l) = match col {
            Color::Green => (0x7FD4A0, 0x1B6B43), Color::White => (0xF4F6F7, 0x0F1A22), Color::Red => (0xFF8478, 0xB3261E),
            Color::Turquoise => (0x6FD3D8, 0x0B6970), Color::Yellow => (0xEBCB6B, 0x7A5600), Color::Pink => (0xE79AD0, 0x95317A), Color::Blue => (0x86B4F5, 0x1F56A8),
        };
        c(if self.dark { d } else { l })
    }
}

/// Terminal colour choices.
pub const SCREENS: [&str; 6] = ["Match the theme", "Classic", "Green", "Amber", "Paper", "Custom"];
pub const DISPLAY: [(Color, &str); 7] = [(Color::Green, "Green"), (Color::White, "White"), (Color::Red, "Red"), (Color::Turquoise, "Turquoise"), (Color::Yellow, "Yellow"), (Color::Pink, "Pink"), (Color::Blue, "Blue")];
const CLASSIC: [u32; 8] = [0x000000, 0x24D830, 0xFFFFFF, 0xFF5050, 0x58F0F0, 0xFFFF00, 0xFF80FF, 0x7890F0];
/// Colours of the terminal's own surface.
#[derive(Clone, Copy)]
pub struct Tube { pub bg: Color32, pub input: Color32, pub line: Color32, pub cursor: Color32, host: [Color32; 7] }
impl Tube {
    pub fn host(&self, col: Color) -> Color32 { self.host[DISPLAY.iter().position(|d| d.0 == col).unwrap_or(0)] }
    /// Background, then the display colours, as saved for "Custom".
    pub fn numbers(&self) -> [u32; 8] {
        let n = |c: Color32| (c.r() as u32) << 16 | (c.g() as u32) << 8 | c.b() as u32;
        std::array::from_fn(|i| n(if i == 0 { self.bg } else { self.host[i - 1] }))
    }
    /// Input fields, their lines and the cursor, as saved for "Custom".
    pub fn surface(&self) -> [u32; 3] { [self.input, self.line, self.cursor].map(|c| (c.r() as u32) << 16 | (c.g() as u32) << 8 | c.b() as u32) }
    fn of(v: [u32; 8]) -> Tube {
        let v = v.map(c);
        Tube { bg: v[0], input: mix(v[0], v[2], 0.10), line: mix(v[0], v[2], 0.35), cursor: v[2], host: std::array::from_fn(|i| v[i + 1]) }
    }
}
pub fn tube(p: &Palette, t: &crate::config::Look) -> Tube {
    match t.colors.as_str() {
        "Classic" => Tube::of(CLASSIC),
        "Green" => Tube::of([0x050F07, 0x3FD468, 0xB8FFC8, 0x8CFF9E, 0x55E880, 0x86F5A0, 0x6CEB90, 0x35B85A]),
        "Amber" => Tube::of([0x120B02, 0xF2A33A, 0xFFE0A8, 0xFFC04D, 0xF7B04A, 0xFFD27A, 0xF9BC62, 0xD08A2C]),
        "Paper" => Tube::of([0xFBF7EC, 0x1B6B43, 0x1A1A1A, 0xB3261E, 0x0B6970, 0x7A5600, 0x95317A, 0x1F56A8]),
        "Custom" => {
            let mut v = Tube::of(t.custom.unwrap_or(CLASSIC));
            if let Some(s) = t.surface { [v.input, v.line, v.cursor] = s.map(c); }
            v
        }
        _ => Tube { bg: p.screen, input: p.input, line: p.line, cursor: p.accent, host: DISPLAY.map(|d| p.host(d.0)) },
    }
}

pub fn install(ctx: &Context, theme: &str) {
    let mut f = FontDefinitions::default();
    for (n, b) in [("sans", SANS), ("medium", MEDIUM),
        ("mono", MONO)] {
        f.font_data.insert(n.into(), Arc::new(FontData::from_static(b)));
    }
    f.families.entry(FontFamily::Proportional).or_default().insert(0, "sans".into());
    f.families.entry(FontFamily::Monospace).or_default().insert(0, "mono".into());
    let mut m = f.families[&FontFamily::Proportional].clone();
    m.insert(0, "medium".into());
    f.families.insert(FontFamily::Name("medium".into()), m);
    ctx.set_fonts(f);
    let desktop = if crate::system::prefers_light() { Theme::Light } else { Theme::Dark };
    ctx.options_mut(|o| { o.zoom_with_keyboard = false; o.fallback_theme = desktop; });
    ctx.set_visuals_of(Theme::Light, visuals(LIGHT));
    apply(ctx, theme);
    ctx.all_styles_mut(|s| {
        use TextStyle::*;
        s.text_styles = [(Heading, FontId::new(20.0, medium())), (Body, FontId::proportional(14.5)), (Button, FontId::proportional(14.5)),
            (Monospace, FontId::monospace(13.0)), (Small, FontId::proportional(12.5))].into();
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.interact_size.y = 30.0;
        s.spacing.window_margin = Margin::same(22);
        s.spacing.icon_width = 18.0;
    });
}
fn visuals(p: Palette) -> Visuals {
    let mut v = if p.dark { Visuals::dark() } else { Visuals::light() };
    v.panel_fill = p.bg;
    v.window_fill = p.raised;
    v.window_stroke = Stroke::new(1.0, p.line);
    v.extreme_bg_color = p.input;
    v.override_text_color = Some(p.text);
    v.selection.bg_fill = p.accent.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.hyperlink_color = p.accent;
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(6);
        w.expansion = 0.0;
        w.fg_stroke = Stroke::new(1.0, p.text);
        w.bg_stroke = Stroke::new(1.0, p.line);
    }
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.dim.gamma_multiply(0.6));
    v.widgets.inactive.weak_bg_fill = p.raised;
    v.widgets.inactive.bg_fill = p.input;
    v.widgets.hovered.weak_bg_fill = p.line;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, p.dim);
    v.widgets.active.weak_bg_fill = p.line;
    v.widgets.active.bg_stroke = Stroke::new(1.0, p.accent);
    v
}
pub fn medium() -> FontFamily { FontFamily::Name("medium".into()) }

pub fn primary(ui: &mut Ui, text: &str) -> Response {
    let p = palette(ui.ctx());
    ui.add(Button::new(RichText::new(text).color(p.on_accent).family(medium())).fill(p.accent).stroke(Stroke::NONE))
}
/// A theme in a menu, with a sample of its colours.
pub fn choice(ui: &mut Ui, theme: &str, on: bool) -> Response {
    let r = ui.add(Button::selectable(on, theme).min_size(vec2(ui.available_width(), 30.0)));
    let v = if theme == "System" { [LIGHT.bg, DARK.bg, DARK.accent] } else { let p = named(theme); [p.bg, p.side, p.accent] };
    for (i, col) in v.into_iter().enumerate() { ui.painter().circle(pos2(r.rect.right() - 40.0 + 13.0 * i as f32, r.rect.center().y), 5.0, col, Stroke::new(1.0, palette(ui.ctx()).dim)); }
    r
}
/// A name in a column of its own width, with what goes beside it.
/// A row of tabs for a dialog's pages. The open one joins the page below. Returns whether another was picked.
pub fn tabs<T: Copy + PartialEq>(ui: &mut Ui, now: &mut T, list: &[(T, &str)]) -> bool {
    let p = palette(ui.ctx());
    let before = *now;
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    let (mut x, foot, line) = (row.left(), row.bottom() - 0.5, Stroke::new(1.0, p.dim.gamma_multiply(0.6)));
    let mut open = Rect::NOTHING;
    for &(page, name) in list {
        let font = FontId::new(15.0, if page == before { medium() } else { FontFamily::Proportional });
        let text = ui.painter().layout_no_wrap(name.into(), font, Color32::PLACEHOLDER);
        let r = Rect::from_min_max(pos2(x, row.top()), pos2(x + text.size().x + 28.0, foot));
        let resp = ui.interact(r, ui.scope_id().with(name), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, page == before, name));
        if resp.clicked() { *now = page; }
        if page == before { open = r; }
        let round = CornerRadius { nw: 6, ne: 6, sw: 0, se: 0 };
        if page != before && resp.hovered() { ui.painter().rect_filled(r, round, p.dim.gamma_multiply(0.15)); }
        if resp.has_focus() { ui.painter().rect_stroke(r.shrink(3.0), 4, Stroke::new(1.0, p.accent), StrokeKind::Inside); }
        ui.painter().galley(r.center() - text.size() / 2.0, text, if page == before || resp.hovered() { p.text } else { p.dim });
        x = r.right() + 2.0;
    }
    // One line runs under the closed tabs and up around the open one.
    let (l, t, r) = (open.left() + 0.5, open.top() + 0.5, open.right() - 0.5);
    ui.painter().add(Shape::line(vec![pos2(row.left(), foot), pos2(l, foot), pos2(l, t + 5.0), pos2(l + 1.5, t + 1.5), pos2(l + 5.0, t), pos2(r - 5.0, t), pos2(r - 1.5, t + 1.5), pos2(r, t + 5.0), pos2(r, foot), pos2(row.right(), foot)], line));
    ui.painter().line_segment([pos2(l + 5.0, t), pos2(r - 5.0, t)], Stroke::new(2.0, p.accent));
    *now != before
}
pub fn named_row(ui: &mut Ui, name: &str, width: f32) -> Response {
    ui.allocate_ui_with_layout(vec2(width, 28.0), Layout::left_to_right(Align::Center), |ui| { ui.set_min_width(width); ui.add(Label::new(name).truncate()) }).inner
}
pub fn dim(ui: &mut Ui, text: impl Into<String>) -> Response { let p = palette(ui.ctx()); ui.label(RichText::new(text).color(p.dim)) }
pub fn field(ui: &mut Ui, label: &str, value: &mut String, hint: &str, secret: bool) -> Response {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        let l = ui.label(RichText::new(label).small().color(palette(ui.ctx()).dim));
        ui.add(TextEdit::singleline(value).hint_text(hint).password(secret).desired_width(f32::INFINITY).margin(vec2(10.0, 7.0))).labelled_by(l.id)
    }).inner
}

pub struct Col<'a> { pub text: &'a str, pub width: f32, pub color: Option<Color32>, pub right: bool }
pub fn col(text: &str, width: f32) -> Col<'_> { Col { text, width, color: None, right: false } }

fn twice() -> Id { Id::unique("open-with-two-clicks") }
/// Whether opening things takes a double click.
pub fn double(ctx: &Context) -> bool { ctx.data(|d| d.get_temp(twice())).unwrap_or(false) }
pub fn set_double(ctx: &Context, on: bool) { ctx.data_mut(|d| d.insert_temp(twice(), on)); }
/// Whether this was asked to open. The keyboard has no double click, so Enter always does it.
pub fn opens(r: &Response) -> bool { if double(&r.ctx) { r.double_clicked() || r.clicked() && !r.clicked_by(PointerButton::Primary) } else { r.clicked() } }
pub const ROW: f32 = 32.0;
/// One table row. Widths are fractions of the available width.
pub fn row(ui: &mut Ui, cols: &[Col], selected: bool, header: bool) -> Response {
    let p = palette(ui.ctx());
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), if header { Sense::hover() } else { Sense::click() });
    if !header {
        let name = cols.first().map_or("", |c| c.text).to_string();
        resp.widget_info(|| WidgetInfo::selected(Role::ListBoxOption, true, selected, name.clone()));
    }
    let paint = ui.painter();
    if selected { paint.rect_filled(r, 6, p.accent.gamma_multiply(0.18)); }
    else if !header && (resp.hovered() || resp.has_focus()) { paint.rect_filled(r, 6, p.raised); }
    let mut x = r.left() + 10.0;
    let usable = r.width() - 20.0;
    for c in cols {
        let w = usable * c.width;
        let color = if header { p.dim } else { c.color.unwrap_or(p.text) };
        let cell = Rect::from_min_size(pos2(x, r.top()), vec2(w - 10.0, r.height()));
        let (at, anchor) = if c.right { (cell.right_center(), Align2::RIGHT_CENTER) } else { (cell.left_center(), Align2::LEFT_CENTER) };
        paint.with_clip_rect(cell.intersect(ui.clip_rect())).text(at, anchor, c.text, FontId::proportional(if header { 12.5 } else { 14.0 }), color);
        x += w;
    }
    resp
}
pub fn dialog(ctx: &Context) -> Frame {
    let p = palette(ctx);
    Frame::new().fill(p.raised).stroke(Stroke::new(1.0, p.line)).corner_radius(10).inner_margin(22)
}

/// One item in the status bar.
pub fn status(ui: &mut Ui, text: &str, color: Color32) -> Response {
    ui.add(Label::new(RichText::new(text).size(13.0).color(color)).truncate())
}
pub fn status_busy(ui: &mut Ui) { ui.add(Spinner::new().size(13.0)); }
pub fn encryption(ui: &mut Ui, tls: bool) {
    let p = palette(ui.ctx());
    if tls { status(ui, "Encrypted", p.good); }
    else { status(ui, "Not encrypted", p.bad).on_hover_text("This connection crosses the network in the clear."); }
}

/// Table headings that sort. `sorted` is the active column and whether it is
/// descending. Returns the heading that was clicked.
pub fn headings(ui: &mut Ui, cols: &[Col], sorted: (usize, bool)) -> Option<usize> {
    let p = palette(ui.ctx());
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let mut x = r.left() + 10.0;
    let mut clicked = None;
    for (i, c) in cols.iter().enumerate() {
        let w = (r.width() - 20.0) * c.width;
        let cell = Rect::from_min_size(pos2(x, r.top()), vec2(w - 10.0, r.height()));
        x += w;
        let on = sorted.0 == i;
        let resp = ui.interact(cell, ui.scope_id().with(("heading", i)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(format!("Sort by {}", c.text.to_lowercase()));
        let order = match (on, sorted.1) { (false, _) => "", (_, true) => ", sorted descending", _ => ", sorted ascending" };
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{}{order}", c.text)));
        let color = if on || resp.hovered() || resp.has_focus() { p.text } else { p.dim };
        let paint = ui.painter().with_clip_rect(cell.expand2(vec2(9.0, 0.0)).intersect(ui.clip_rect()));
        let (at, anchor) = if c.right { (cell.right_center(), Align2::RIGHT_CENTER) } else { (cell.left_center(), Align2::LEFT_CENTER) };
        let text = paint.text(at, anchor, c.text, FontId::proportional(12.5), color);
        if on {
            let m = pos2(if c.right { text.left() - 9.0 } else { text.right() + 9.0 }, text.center().y);
            let d = if sorted.1 { 2.5 } else { -2.5 };
            paint.add(Shape::convex_polygon(vec![m + vec2(-4.0, -d), m + vec2(4.0, -d), m + vec2(0.0, d)], p.accent, Stroke::NONE));
        }
        if resp.clicked() { clicked = Some(i); }
    }
    clicked
}

/// A small arrow, pointing down or right.
pub fn triangle(paint: &Painter, at: Pos2, down: bool, color: Color32) {
    let v = if down { [vec2(-4.5, -2.5), vec2(4.5, -2.5), vec2(0.0, 3.0)] } else { [vec2(-2.5, -4.5), vec2(3.0, 0.0), vec2(-2.5, 4.5)] };
    paint.add(Shape::convex_polygon(v.map(|d| at + d).to_vec(), color, Stroke::NONE));
}
/// A foldable group heading in a list.
pub fn group(ui: &mut Ui, label: &str, detail: &str, open: bool) -> Response {
    let p = palette(ui.ctx());
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, open, format!("{label}, {detail}")));
    let paint = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    paint.rect_filled(r.shrink2(vec2(0.0, 1.0)), 6, if resp.hovered() || resp.has_focus() { p.line } else { p.raised });
    triangle(&paint, pos2(r.left() + 16.0, r.center().y), open, p.dim);
    let t = paint.text(pos2(r.left() + 30.0, r.center().y), Align2::LEFT_CENTER, label, FontId::new(14.0, medium()), p.text);
    paint.text(pos2(t.right() + 12.0, r.center().y), Align2::LEFT_CENTER, detail, FontId::proportional(13.0), p.dim);
    resp
}

#[cfg(test)]
mod tests {
    use super::*;
    /// WCAG contrast ratio.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let l = |c: Color32| { let v = [c.r(), c.g(), c.b()].map(|x| { let x = x as f32 / 255.0; if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) } }); 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2] };
        let (a, b) = (l(a), l(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
    #[test]
    fn every_theme_is_readable() {
        for t in THEMES {
            let p = named(t);
            for (what, a, b) in [("text", p.text, p.bg), ("text on the side", p.text, p.side), ("raised text", p.text, p.raised), ("muted", p.dim, p.bg), ("muted on the side", p.dim, p.side), ("button", p.on_accent, p.accent), ("accent", p.accent, p.bg), ("good", p.good, p.side), ("bad", p.bad, p.side)] {
                assert!(contrast(a, b) >= 4.5, "{t}: {what} is {:.2}", contrast(a, b));
            }
            use Color::*;
            for col in [Green, White, Red, Turquoise, Yellow, Pink, Blue] { assert!(contrast(p.host(col), p.screen) >= 4.5, "{t}: {col:?} on the terminal"); }
        }
        for s in &SCREENS[1..5] {
            let t = tube(&DARK, &crate::config::Look { colors: s.to_string(), ..Default::default() });
            for (col, name) in DISPLAY { for (what, bg) in [("screen", t.bg), ("field", t.input)] { assert!(contrast(t.host(col), bg) >= 4.5, "{s}: {name} on the {what} is {:.2}", contrast(t.host(col), bg)); } }
        }
        let mut own = crate::config::Look { colors: "Custom".into(), custom: Some(CLASSIC), ..Default::default() };
        let usual = tube(&DARK, &own).surface();
        own.surface = Some([0, 1, 2]);
        assert!(usual != [0, 1, 2] && tube(&DARK, &own).surface() == [0, 1, 2] && tube(&DARK, &own).numbers() == CLASSIC);
        assert!(TINTED.iter().all(|t| THEMES.contains(&t.0)));
    }
}
