//! Toolbar buttons with a drawing instead of a word. The word shows on hover.
use eframe::egui::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon { Up, Refresh, Stop, Upload, Download, Folder, NewFolder, NewFile, Edit, Rename, Delete, Close, Messages, Print, Hold, Release, Change, Previous, Next, Save, Find, Replace, Keyboard, RunAll, Format, Schemas, Saved, Copy, Recent, Compile, Outline, Shell }
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Style { Usual, /// The one to press next.
    Main, /// Something switched on.
    On }

/// Lines on a grid of 24, and whether each one joins up.
fn lines(i: Icon) -> Vec<(Vec<(f32, f32)>, bool)> {
    let open = |v: &[(f32, f32)]| (v.to_vec(), false);
    let shut = |v: &[(f32, f32)]| (v.to_vec(), true);
    let folder = || shut(&[(3.0, 5.5), (9.0, 5.5), (11.5, 8.0), (21.0, 8.0), (21.0, 19.0), (3.0, 19.0)]);
    let plus = |x: f32, y: f32| [open(&[(x - 3.0, y), (x + 3.0, y)]), open(&[(x, y - 3.0), (x, y + 3.0)])];
    let tray = || open(&[(4.0, 15.0), (4.0, 20.0), (20.0, 20.0), (20.0, 15.0)]);
    match i {
        Icon::Up => vec![open(&[(12.0, 20.0), (12.0, 5.0)]), open(&[(6.0, 11.0), (12.0, 5.0), (18.0, 11.0)])],
        Icon::Refresh => {
            let at = |d: f32| { let a = d.to_radians(); (12.0 + 7.5 * a.cos(), 12.0 + 7.5 * a.sin()) };
            vec![((0..=20).map(|n| at(-20.0 - 15.0 * n as f32)).collect(), false), open(&[(19.5, 3.5), (19.3, 9.3), (13.6, 9.0)])]
        }
        Icon::Stop => vec![shut(&[(6.5, 6.5), (17.5, 6.5), (17.5, 17.5), (6.5, 17.5)])],
        Icon::Upload => vec![tray(), open(&[(12.0, 15.5), (12.0, 4.0)]), open(&[(7.0, 9.0), (12.0, 4.0), (17.0, 9.0)])],
        Icon::Download => vec![tray(), open(&[(12.0, 4.0), (12.0, 15.5)]), open(&[(7.0, 10.5), (12.0, 15.5), (17.0, 10.5)])],
        Icon::Folder => { let mut v = vec![folder()]; v.extend([8.0, 12.0, 16.0].map(|x| shut(&[(x - 0.5, 13.0), (x + 0.5, 13.0), (x + 0.5, 14.0), (x - 0.5, 14.0)]))); v }
        Icon::NewFolder => { let mut v = vec![folder()]; v.extend(plus(12.0, 13.5)); v }
        Icon::NewFile => { let mut v = vec![shut(&[(5.5, 3.0), (13.5, 3.0), (18.5, 8.0), (18.5, 21.0), (5.5, 21.0)]), open(&[(13.5, 3.0), (13.5, 8.0), (18.5, 8.0)])]; v.extend(plus(12.0, 14.5)); v }
        Icon::Edit => vec![shut(&[(4.0, 20.0), (5.0, 15.5), (16.0, 4.5), (19.5, 8.0), (8.5, 19.0)]), open(&[(13.3, 7.2), (16.8, 10.7)])],
        Icon::Rename => vec![open(&[(11.5, 8.0), (3.0, 8.0), (3.0, 16.0), (11.5, 16.0)]), open(&[(18.5, 8.0), (21.0, 8.0), (21.0, 16.0), (18.5, 16.0)]), open(&[(15.0, 4.0), (15.0, 20.0)]), open(&[(12.8, 4.0), (17.2, 4.0)]), open(&[(12.8, 20.0), (17.2, 20.0)])],
        Icon::Delete => vec![open(&[(4.0, 7.0), (20.0, 7.0)]), open(&[(9.0, 7.0), (9.0, 4.0), (15.0, 4.0), (15.0, 7.0)]), open(&[(6.0, 7.0), (7.0, 20.5), (17.0, 20.5), (18.0, 7.0)]), open(&[(10.0, 11.0), (10.0, 16.5)]), open(&[(14.0, 11.0), (14.0, 16.5)])],
        Icon::Close => vec![open(&[(6.0, 6.0), (18.0, 18.0)]), open(&[(18.0, 6.0), (6.0, 18.0)])],
        Icon::Messages => vec![shut(&[(3.0, 5.5), (21.0, 5.5), (21.0, 18.5), (3.0, 18.5)]), open(&[(3.0, 6.5), (12.0, 13.5), (21.0, 6.5)])],
        Icon::Print => vec![open(&[(7.0, 9.0), (7.0, 4.0), (17.0, 4.0), (17.0, 9.0)]), open(&[(7.0, 17.0), (4.0, 17.0), (4.0, 9.0), (20.0, 9.0), (20.0, 17.0), (17.0, 17.0)]), shut(&[(7.0, 14.0), (17.0, 14.0), (17.0, 20.5), (7.0, 20.5)])],
        Icon::Hold => vec![shut(&[(7.0, 5.5), (9.5, 5.5), (9.5, 18.5), (7.0, 18.5)]), shut(&[(14.5, 5.5), (17.0, 5.5), (17.0, 18.5), (14.5, 18.5)])],
        Icon::Release => vec![shut(&[(8.0, 5.0), (19.0, 12.0), (8.0, 19.0)])],
        // Sliders.
        Icon::Change => [(6.0, 15.0), (12.0, 8.0), (18.0, 13.0)].iter().flat_map(|&(y, x)| [open(&[(4.0, y), (20.0, y)]), open(&[(x, y - 2.3), (x, y + 2.3)])]).collect(),
        Icon::Previous => vec![open(&[(14.5, 5.5), (8.5, 12.0), (14.5, 18.5)])],
        Icon::Save => vec![shut(&[(4.0, 4.0), (16.0, 4.0), (20.0, 8.0), (20.0, 20.0), (4.0, 20.0)]), open(&[(8.0, 4.0), (8.0, 9.0), (15.0, 9.0), (15.0, 4.0)]), open(&[(7.0, 20.0), (7.0, 13.5), (17.0, 13.5), (17.0, 20.0)])],
        Icon::Find => vec![((0..24).map(|n| { let a = (n as f32 * 15.0).to_radians(); (10.0 + 6.0 * a.cos(), 10.0 + 6.0 * a.sin()) }).collect(), true), open(&[(14.3, 14.3), (20.5, 20.5)])],
        Icon::Replace => vec![open(&[(4.0, 8.0), (19.5, 8.0)]), open(&[(15.5, 4.0), (19.5, 8.0), (15.5, 12.0)]), open(&[(20.0, 16.5), (4.5, 16.5)]), open(&[(8.5, 12.5), (4.5, 16.5), (8.5, 20.5)])],
        Icon::Keyboard => { let mut v = vec![shut(&[(2.5, 6.0), (21.5, 6.0), (21.5, 18.0), (2.5, 18.0)]), open(&[(8.0, 14.5), (16.0, 14.5)])]; v.extend([6.0, 10.0, 14.0, 18.0].map(|x| open(&[(x - 0.8, 10.0), (x + 0.8, 10.0)]))); v }
        Icon::RunAll => vec![shut(&[(3.5, 5.5), (11.5, 12.0), (3.5, 18.5)]), shut(&[(12.5, 5.5), (20.5, 12.0), (12.5, 18.5)])],
        Icon::Format => vec![open(&[(4.0, 5.5), (20.0, 5.5)]), open(&[(8.0, 10.0), (20.0, 10.0)]), open(&[(8.0, 14.5), (16.0, 14.5)]), open(&[(4.0, 19.0), (13.0, 19.0)])],
        // A drum.
        Icon::Schemas => {
            let arc = |y: f32, from: i32, to: i32| (from..=to).map(|n| { let a = (n as f32 * 15.0).to_radians(); (12.0 + 7.5 * a.cos(), y + 2.5 * a.sin()) }).collect::<Vec<_>>();
            vec![(arc(6.0, 0, 23), true), (arc(12.0, 0, 12), false), (arc(18.0, 0, 12), false), open(&[(4.5, 6.0), (4.5, 18.0)]), open(&[(19.5, 6.0), (19.5, 18.0)])]
        }
        Icon::Saved => vec![shut(&[(6.0, 3.5), (18.0, 3.5), (18.0, 20.5), (12.0, 15.5), (6.0, 20.5)])],
        Icon::Copy => vec![shut(&[(8.0, 8.0), (20.0, 8.0), (20.0, 20.0), (8.0, 20.0)]), open(&[(16.0, 8.0), (16.0, 4.0), (4.0, 4.0), (4.0, 16.0), (8.0, 16.0)])],
        // A hammer.
        Icon::Compile => vec![shut(&[(4.0, 4.5), (15.5, 4.5), (20.0, 9.5), (4.0, 9.5)]), shut(&[(8.5, 9.5), (12.5, 9.5), (12.5, 20.5), (8.5, 20.5)])],
        // Lines set in under others.
        Icon::Outline => vec![open(&[(4.0, 5.5), (15.0, 5.5)]), open(&[(9.0, 10.0), (20.0, 10.0)]), open(&[(9.0, 14.5), (20.0, 14.5)]), open(&[(4.0, 19.0), (15.0, 19.0)])],
        // A prompt in a window.
        Icon::Shell => vec![shut(&[(3.0, 4.5), (21.0, 4.5), (21.0, 19.5), (3.0, 19.5)]), open(&[(7.0, 9.0), (10.5, 12.0), (7.0, 15.0)]), open(&[(12.5, 15.0), (17.0, 15.0)])],
        // A clock.
        Icon::Recent => vec![((0..24).map(|n| { let a = (n as f32 * 15.0).to_radians(); (12.0 + 8.5 * a.cos(), 12.0 + 8.5 * a.sin()) }).collect(), true), open(&[(12.0, 7.0), (12.0, 12.0), (15.5, 14.0)])],
        Icon::Next => vec![open(&[(9.5, 5.5), (15.5, 12.0), (9.5, 18.5)])],
    }
}

/// A button showing `icon`. `name` is what it does, in a word or two.
pub fn button(ui: &mut Ui, enabled: bool, icon: Icon, name: &str) -> Response { hinted(ui, enabled, icon, name, "") }
/// The same, with more to say on hover.
pub fn hinted(ui: &mut Ui, enabled: bool, icon: Icon, name: &str, hint: &str) -> Response { styled(ui, enabled, icon, name, hint, Style::Usual) }
pub fn styled(ui: &mut Ui, enabled: bool, icon: Icon, name: &str, hint: &str, style: Style) -> Response {
    let p = super::theme::palette(ui.ctx());
    let b = Button::new("").min_size(vec2(36.0, 30.0));
    let r = ui.add_enabled(enabled, match style { Style::Usual => b, Style::Main => b.fill(p.accent).stroke(Stroke::NONE), Style::On => b.selected(true) });
    // For screen readers.
    r.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, name));
    let mut color = if style == Style::Main { p.on_accent } else { ui.style().interact(&r).text_color() };
    if !enabled { color = color.gamma_multiply(ui.visuals().disabled_alpha()); }
    let size = 18.0;
    let at = |p: (f32, f32)| r.rect.center() + (vec2(p.0, p.1) - vec2(12.0, 12.0)) * size / 24.0;
    let stroke = Stroke::new(1.5, color);
    for (v, joined) in lines(icon) {
        let v: Vec<Pos2> = v.into_iter().map(at).collect();
        ui.painter().add(if joined { Shape::closed_line(v, stroke) } else { Shape::line(v, stroke) });
    }
    #[cfg(test)]
    ui.ctx().data_mut(|d| d.insert_temp(place(name), r.rect.center()));
    let tip = |ui: &mut Ui| { ui.label(name); if !hint.is_empty() { super::theme::dim(ui, hint); } };
    r.on_hover_ui(tip).on_disabled_hover_ui(tip)
}
/// Where tests find a button by its name.
#[cfg(test)]
pub fn place(name: &str) -> Id { Id::unique(("icon", name.to_string())) }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{paint::Offscreen, ui::theme};
    #[test]
    fn icons_fit_their_grid() {
        const ALL: [Icon; 32] = [Icon::Shell, Icon::Compile, Icon::Recent, Icon::Up, Icon::Refresh, Icon::Stop, Icon::Upload, Icon::Download, Icon::Folder, Icon::NewFolder, Icon::NewFile, Icon::Edit, Icon::Rename, Icon::Delete, Icon::Close, Icon::Messages, Icon::Print, Icon::Hold, Icon::Release, Icon::Change, Icon::Previous, Icon::Save, Icon::Find, Icon::Replace, Icon::Keyboard, Icon::RunAll, Icon::Format, Icon::Outline, Icon::Schemas, Icon::Saved, Icon::Copy, Icon::Next];
        for i in ALL { for (v, _) in lines(i) { assert!(v.len() > 1 && v.iter().all(|p| (2.0..=22.0).contains(&p.0) && (2.0..=22.0).contains(&p.1)), "{i:?}"); } }
        let mut o = Offscreen::new(vec2(400.0, 100.0), 3.0);
        theme::apply(&o.ctx, "Mocha");
        for _ in 0..2 { o.frame(vec![], |ui| { ui.horizontal_wrapped(|ui| for i in ALL { button(ui, i != Icon::Next, i, &format!("{i:?}")); }); }); }
        if let Some(d) = std::env::var_os("HALYARD_SHOTS") { std::fs::write(std::path::Path::new(&d).join("icons.png"), o.png().unwrap()).unwrap(); }
    }
}
