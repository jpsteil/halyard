//! Draws the interface into a picture without a window or graphics card, for
//! screenshots and for running headless.
use eframe::egui::{epaint::{ImageData, Primitive, Vertex}, *};
use std::collections::HashMap;

/// Dots, row by row.
struct Picture { size: [usize; 2], pixels: Vec<Color32> }

/// Draws what a [`Context`] produced. Keeps the textures between frames.
#[derive(Default)]
pub struct Canvas { textures: HashMap<TextureId, Picture> }
impl Canvas {
    pub fn textures(&mut self, d: &TexturesDelta) {
        for (&id, delta) in d.set.iter().flat_map(|(id, v)| v.iter().map(move |d| (id, d))) {
            let ImageData::Color(new) = &delta.image;
            let new = Picture { size: new.resolution(), pixels: new.pixels().to_vec() };
            match (delta.pos, self.textures.get_mut(&id)) {
                (Some([x, y]), Some(old)) => for r in 0..new.size[1] { let at = (y + r) * old.size[0] + x; old.pixels[at..at + new.size[0]].copy_from_slice(&new.pixels[r * new.size[0]..(r + 1) * new.size[0]]); },
                _ => { self.textures.insert(id, new); }
            }
        }
    }
    /// Draw triangles on a picture of `size` pixels.
    fn draw(&self, size: [usize; 2], scale: f32, list: &[ClippedPrimitive]) -> Picture {
        let mut out = Picture { size, pixels: vec![Color32::BLACK; size[0] * size[1]] };
        for c in list {
            let Primitive::Mesh(m) = &c.primitive else { continue };
            let Some(tex) = self.textures.get(&m.texture_id) else { continue };
            let edge = |v: f32, most: usize| (v * scale).round().clamp(0.0, most as f32) as usize;
            let clip = [edge(c.clip_rect.min.x, size[0]), edge(c.clip_rect.min.y, size[1]), edge(c.clip_rect.max.x, size[0]), edge(c.clip_rect.max.y, size[1])];
            for t in m.indices.as_chunks::<3>().0 { triangle(&mut out, tex, clip, scale, t.map(|i| &m.vertices[i as usize])); }
        }
        out
    }
}
fn triangle(out: &mut Picture, tex: &Picture, clip: [usize; 4], scale: f32, mut v: [&Vertex; 3]) {
    let cross = |a: Pos2, b: Pos2, p: Pos2| (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
    let mut p = v.map(|v| pos2(v.pos.x * scale, v.pos.y * scale));
    let mut area = cross(p[0], p[1], p[2]);
    if area < 0.0 { v.swap(1, 2); p.swap(1, 2); area = -area; }
    if area.is_nan() || area < 1e-6 { return; }
    // A pixel on an edge two triangles share belongs to just one of them.
    let owns = [(1, 2), (2, 0), (0, 1)].map(|(a, b)| { let d = p[b] - p[a]; d.y < 0.0 || (d.y == 0.0 && d.x > 0.0) });
    let low = |a: f32, b: f32, c: f32, from: usize| (a.min(b).min(c) - 0.5).floor().max(from as f32) as usize;
    let high = |a: f32, b: f32, c: f32, to: usize| ((a.max(b).max(c) + 0.5).ceil().max(0.0) as usize).min(to);
    for y in low(p[0].y, p[1].y, p[2].y, clip[1])..high(p[0].y, p[1].y, p[2].y, clip[3]) {
        for x in low(p[0].x, p[1].x, p[2].x, clip[0])..high(p[0].x, p[1].x, p[2].x, clip[2]) {
            let q = pos2(x as f32 + 0.5, y as f32 + 0.5);
            let w = [cross(p[1], p[2], q), cross(p[2], p[0], q), cross(p[0], p[1], q)];
            if (0..3).any(|i| w[i] < 0.0 || w[i] == 0.0 && !owns[i]) { continue; }
            let w = w.map(|w| w / area);
            let mix = |f: fn(&Vertex) -> f32| f(v[0]) * w[0] + f(v[1]) * w[1] + f(v[2]) * w[2];
            let t = sample(tex, mix(|v| v.uv.x), mix(|v| v.uv.y));
            let c = [mix(|v| v.color.r() as f32), mix(|v| v.color.g() as f32), mix(|v| v.color.b() as f32), mix(|v| v.color.a() as f32)];
            let s: [f32; 4] = std::array::from_fn(|i| c[i] * t[i] / 255.0);
            let d = &mut out.pixels[y * out.size[0] + x];
            let keep = 1.0 - s[3] / 255.0;
            let on = |s: f32, d: u8| (s + d as f32 * keep).round().clamp(0.0, 255.0) as u8;
            *d = Color32::from_rgb(on(s[0], d.r()), on(s[1], d.g()), on(s[2], d.b()));
        }
    }
}
/// The colour between the four nearest dots of a texture.
fn sample(t: &Picture, u: f32, v: f32) -> [f32; 4] {
    let [w, h] = t.size;
    let (x, y) = (u * w as f32 - 0.5, v * h as f32 - 0.5);
    let (fx, fy) = (x - x.floor(), y - y.floor());
    let at = |dx: f32, dy: f32| { let c = |v: f32, n: usize| (v.max(0.0) as usize).min(n - 1); t.pixels[c(y.floor() + dy, h) * w + c(x.floor() + dx, w)].to_array() };
    let (a, b, c, d) = (at(0.0, 0.0), at(1.0, 0.0), at(0.0, 1.0), at(1.0, 1.0));
    std::array::from_fn(|i| (a[i] as f32 * (1.0 - fx) + b[i] as f32 * fx) * (1.0 - fy) + (c[i] as f32 * (1.0 - fx) + d[i] as f32 * fx) * fy)
}

/// An interface that isn't on any display.
pub struct Offscreen { pub ctx: Context, canvas: Canvas, pub(crate) size: Vec2, scale: f32, begun: std::time::Instant, last: Option<(Vec<epaint::ClippedShape>, f32)> }
impl Offscreen {
    pub fn new(size: Vec2, scale: f32) -> Offscreen {
        let ctx = Context::default();
        ctx.set_pixels_per_point(scale);
        Offscreen { ctx, canvas: Canvas::default(), size, scale, begun: std::time::Instant::now(), last: None }
    }
    /// Run one frame.
    pub fn frame(&mut self, events: Vec<Event>, ui: impl FnMut(&mut Ui)) {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)), time: Some(self.begun.elapsed().as_secs_f64()), focused: true, events, ..Default::default() };
        let mut o = self.ctx.run_ui(input, ui);
        let mut d = std::mem::take(&mut o.textures_delta);
        self.canvas.textures(&d);
        d.clear();
        self.last = Some((std::mem::take(&mut o.shapes), o.pixels_per_point));
    }
    #[cfg(test)]
    fn seek(&self, text: &str) -> Option<Pos2> {
        fn look(s: &Shape, text: &str) -> Option<Pos2> { match s { Shape::Text(t) if t.galley.text() == text => Some(t.visual_bounding_rect().center()), Shape::Vec(v) => v.iter().rev().find_map(|s| look(s, text)), _ => None } }
        self.last.iter().flat_map(|l| l.0.iter().rev()).find_map(|c| look(&c.shape, text))
    }
    #[cfg(test)]
    pub fn shows(&self, text: &str) -> bool { self.seek(text).is_some() }
    /// The middle of the topmost text that reads exactly this.
    #[cfg(test)]
    pub fn find(&self, text: &str) -> Pos2 { self.seek(text).unwrap_or_else(|| panic!("{text} isn't on show")) }
    /// The last frame as a PNG file.
    pub fn png(&self) -> Result<Vec<u8>, String> {
        use eframe::icon_data::IconDataExt;
        let (shapes, scale) = self.last.clone().ok_or("Nothing has been drawn yet")?;
        let size = [(self.size.x * self.scale).round() as usize, (self.size.y * self.scale).round() as usize];
        let i = self.canvas.draw(size, scale, &self.ctx.tessellate(shapes, scale));
        IconData { rgba: i.pixels.iter().flat_map(|c| c.to_array()).collect(), width: size[0] as u32, height: size[1] as u32 }.to_png_bytes()
    }
}
