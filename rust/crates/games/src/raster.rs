//! Turns what egui wants painted into pixels without the graphics card. A window over a game must not share a swap
//! chain, a driver queue or a vertical sync with the app or with the game: that is what used to freeze both.
use eframe::egui::{Color32, TextureId, TexturesDelta};
use eframe::epaint::{ClippedPrimitive, ImageData, Primitive, Vertex};
use std::collections::HashMap;

struct Texture {
    size: [usize; 2],
    pixels: Vec<Color32>,
}
impl Texture {
    fn at(&self, x: isize, y: isize) -> Color32 {
        let [w, h] = self.size;
        let (x, y) = (x.clamp(0, w as isize - 1) as usize, y.clamp(0, h as isize - 1) as usize);
        self.pixels[y * w + x]
    }
    /// Colour between the four pixels around a point. None: nothing is there, as in most of what surrounds a letter.
    fn sample(&self, u: f32, v: f32) -> Option<[f32; 4]> {
        const EMPTY: Color32 = Color32::TRANSPARENT;
        let (x, y) = (u * self.size[0] as f32 - 0.5, v * self.size[1] as f32 - 0.5);
        let (l, t) = (x.floor(), y.floor());
        let (fx, fy) = (x - l, y - t);
        let (l, t) = (l as isize, t as isize);
        // text is drawn pixel over pixel: one read is enough
        if (fx < 0.01 || fx > 0.99) && (fy < 0.01 || fy > 0.99) {
            return Some(self.at(l + (fx > 0.5) as isize, t + (fy > 0.5) as isize)).filter(|c| *c != EMPTY).map(|c| c.to_array().map(f32::from));
        }
        let four = [self.at(l, t), self.at(l + 1, t), self.at(l, t + 1), self.at(l + 1, t + 1)];
        if four == [EMPTY; 4] {
            return None;
        }
        let [a, b, c, d] = four.map(|c| c.to_array().map(f32::from));
        Some(std::array::from_fn(|i| (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy))
    }
}

/// Blue, green, red, alpha already multiplied: the order Windows wants for a transparent window.
pub type Pixel = [u8; 4];

#[derive(Default)]
pub struct Raster {
    textures: HashMap<TextureId, Texture>,
}
impl Raster {
    /// For a window that nobody sees now: what it will need when it shows again, and nothing painted.
    pub fn textures(&mut self, d: &mut TexturesDelta) {
        self.load(d);
        self.free(d);
    }
    fn free(&mut self, d: &mut TexturesDelta) {
        for id in d.free.drain() {
            self.textures.remove(&id);
        }
    }
    fn load(&mut self, d: &mut TexturesDelta) {
        for (id, l) in d.set.drain() {
            for i in l {
                let ImageData::Color(c) = &i.image;
                let Some([x, y]) = i.pos else {
                    self.textures.insert(id, Texture { size: c.resolution(), pixels: c.pixels().to_vec() });
                    continue;
                };
                let Some(t) = self.textures.get_mut(&id) else { continue };
                for (n, row) in c.pixels().chunks_exact(c.resolution()[0].max(1)).enumerate() {
                    let at = (y + n) * t.size[0] + x;
                    if let Some(to) = t.pixels.get_mut(at..at + row.len()) {
                        to.copy_from_slice(row);
                    }
                }
            }
        }
    }
    /// Clears `out` (as wide as `size`) and paints one frame. `k` is pixels per point.
    pub fn paint(&mut self, out: &mut [Pixel], size: [usize; 2], k: f32, shapes: &[ClippedPrimitive], d: &mut TexturesDelta) {
        self.load(d);
        // what is over a game all the time takes one thread; the panel is many times bigger, and must follow the hand
        let parts = if out.len() > 200_000 { 3 } else { 1 };
        let rows = size[1].div_ceil(parts).max(1);
        let textures = &self.textures;
        std::thread::scope(|all| {
            for (n, out) in out.chunks_mut(rows * size[0].max(1)).enumerate() {
                let mut to = Target { top: n * rows, wide: size[0].max(1), out };
                let mut part = move || to.paint(size, k, shapes, textures);
                if parts == 1 { part() } else { drop(all.spawn(part)) }
            }
        });
        self.free(d);
    }
}
/// The same number means the same picture: a sample that changed nothing on the screen costs no painting.
pub fn fingerprint(size: [usize; 2], k: f32, shapes: &[ClippedPrimitive]) -> u64 {
    let mut h = 0u64;
    let mut add = |v: u32| h = (h.rotate_left(5) ^ u64::from(v)).wrapping_mul(0x517c_c1b7_2722_0a95);
    [size[0] as u32, size[1] as u32, k.to_bits()].into_iter().for_each(&mut add);
    for s in shapes {
        [s.clip_rect.min.x, s.clip_rect.min.y, s.clip_rect.max.x, s.clip_rect.max.y].into_iter().for_each(|v| add(v.to_bits()));
        let Primitive::Mesh(m) = &s.primitive else { continue };
        add(m.indices.len() as u32);
        m.indices.iter().for_each(|i| add(*i));
        for v in &m.vertices {
            [v.pos.x.to_bits(), v.pos.y.to_bits(), v.uv.x.to_bits(), v.uv.y.to_bits(), u32::from_ne_bytes(v.color.to_array())].into_iter().for_each(&mut add);
        }
    }
    h
}

/// Some rows of the picture.
struct Target<'a> {
    top: usize,
    wide: usize,
    out: &'a mut [Pixel],
}
fn over(to: &mut Pixel, [b, g, r, a]: Pixel) {
    if a == 255 {
        *to = [b, g, r, a];
        return;
    }
    let rest = 255 - u32::from(a);
    for (t, s) in to.iter_mut().zip([b, g, r, a]) {
        let x = u32::from(*t) * rest + 128;
        *t = s.saturating_add(((x + (x >> 8)) >> 8) as u8);
    }
}
impl Target<'_> {
    fn paint(&mut self, size: [usize; 2], k: f32, shapes: &[ClippedPrimitive], textures: &HashMap<TextureId, Texture>) {
        self.out.fill([0; 4]);
        let own = [self.top as i32, (self.top + self.out.len() / self.wide) as i32];
        for s in shapes {
            let r = s.clip_rect;
            let edge = |v: f32, max: usize| (v * k).round().clamp(0.0, max as f32) as i32;
            let clip = [edge(r.min.x, size[0]), edge(r.min.y, size[1]).max(own[0]), edge(r.max.x, size[0]), edge(r.max.y, size[1]).min(own[1])];
            let Primitive::Mesh(m) = &s.primitive else { continue };
            let Some(t) = textures.get(&m.texture_id) else { continue };
            for i in m.indices.chunks_exact(3) {
                self.triangle([0, 1, 2].map(|n| &m.vertices[i[n] as usize]), clip, t, k);
            }
        }
    }
    fn triangle(&mut self, v: [&Vertex; 3], clip: [i32; 4], t: &Texture, k: f32) {
        let p = v.map(|v| [v.pos.x * k, v.pos.y * k]);
        let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
        if !area.is_finite() || area == 0.0 {
            return;
        }
        // a pixel is painted when its centre is inside, so two triangles with a common edge never paint one twice
        let first = |v: f32| (v - 0.5).ceil() as i32;
        let (top, bottom) = (p[0][1].min(p[1][1]).min(p[2][1]), p[0][1].max(p[1][1]).max(p[2][1]));
        let rows = first(top).max(clip[1])..first(bottom).min(clip[3]);
        // most of what is painted has one point of the texture, one colour, or both
        let texel = if v[0].uv == v[1].uv && v[1].uv == v[2].uv {
            let Some(c) = t.sample(v[0].uv.x, v[0].uv.y) else { return };
            Some(c)
        } else {
            None
        };
        let one = (v[0].color == v[1].color && v[1].color == v[2].color).then(|| v[0].color.to_array().map(f32::from));
        let flat = one.zip(texel).map(|(c, t)| mix(c, t));
        if one == Some([0.0; 4]) {
            return;
        }
        // each value of a vertex as a plane: base + x * dx + y * dy
        let value = |n: usize, v: &Vertex| if n < 4 { f32::from(v.color[n]) } else if n == 4 { v.uv.x } else { v.uv.y };
        let plane: [[f32; 3]; 6] = std::array::from_fn(|n| {
            let [a, b, c] = v.map(|v| value(n, v));
            let dx = ((b - a) * (p[2][1] - p[0][1]) - (c - a) * (p[1][1] - p[0][1])) / area;
            let dy = ((c - a) * (p[1][0] - p[0][0]) - (b - a) * (p[2][0] - p[0][0])) / area;
            [a - p[0][0] * dx - p[0][1] * dy, dx, dy]
        });
        for y in rows {
            let cy = y as f32 + 0.5;
            let (mut l, mut r) = (f32::INFINITY, f32::NEG_INFINITY);
            for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                // always from the upper point: the neighbour gets the very same number for the common edge
                let (a, b) = if (p[a][1], p[a][0]) <= (p[b][1], p[b][0]) { (p[a], p[b]) } else { (p[b], p[a]) };
                if a[1] <= cy && cy < b[1] {
                    let x = a[0] + (cy - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
                    (l, r) = (l.min(x), r.max(x));
                }
            }
            let (x0, x1) = (first(l).max(clip[0]), first(r).min(clip[2]));
            if x0 >= x1 {
                continue;
            }
            let row = (y as usize - self.top) * self.wide;
            let line = &mut self.out[row + x0 as usize..row + x1 as usize];
            if let Some(c) = flat {
                if c[3] == 255 { line.fill(c) } else { line.iter_mut().for_each(|to| over(to, c)) }
                continue;
            }
            let start = plane.map(|[a, _, dy]| a + cy * dy);
            for (n, to) in line.iter_mut().enumerate() {
                let cx = (x0 + n as i32) as f32 + 0.5;
                let at = |n: usize| start[n] + cx * plane[n][1];
                if let Some(t) = texel.or_else(|| t.sample(at(4), at(5))) {
                    over(to, mix(one.unwrap_or_else(|| std::array::from_fn(at)), t));
                }
            }
        }
    }
}
/// Colour of the vertex times colour of the texture, in the order of a pixel.
fn mix(c: [f32; 4], t: [f32; 4]) -> Pixel {
    let m = |n: usize| (c[n].clamp(0.0, 255.0) * t[n] / 255.0 + 0.5) as u8;
    [m(2), m(1), m(0), m(3)]
}

/// What the windows over a game look like, for the tests of the other files.
#[cfg(test)]
pub mod shots {
    use super::*;
    use dh_core::theme;
    use eframe::egui::{self, Rect, pos2, vec2};
    use std::time::{Duration, Instant};

    /// Runs passes until the fonts are in and nothing is measured any more, and paints the last one.
    pub fn frame(size: [usize; 2], k: f32, add: impl FnMut(&mut egui::Ui)) -> Vec<Pixel> {
        timed(size, k, add).0
    }
    /// And what the last pass took: the content, and its pixels.
    pub fn timed(size: [usize; 2], k: f32, mut add: impl FnMut(&mut egui::Ui)) -> (Vec<Pixel>, [Duration; 2]) {
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        theme::install(&ctx);
        let mut r = Raster::default();
        let mut px = vec![[0; 4]; size[0] * size[1]];
        let mut took = [Duration::ZERO; 2];
        for n in 0..6 {
            let t = Instant::now();
            let mut i = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(size[0] as f32, size[1] as f32) / k)), time: Some(f64::from(n)), ..Default::default() };
            i.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(k);
            let mut o = ctx.run_ui(i, |ui| if n > 0 { add(ui) });
            let shapes = ctx.tessellate(std::mem::take(&mut o.shapes), o.pixels_per_point);
            took[0] = t.elapsed();
            r.paint(&mut px, size, o.pixels_per_point, &shapes, &mut o.textures_delta);
            took[1] = t.elapsed() - took[0];
        }
        (px, took)
    }
    /// The room of a page in a window of 1366x820 and in the smallest one, and that one with Windows at 125, 150 and 200 %.
    pub const ROOMS: [(&str, [f32; 2], f32); 5] = [("1366", [1060.0, 760.0], 1.0), ("960", [890.0, 560.0], 1.0), ("960-125", [890.0, 560.0], 1.25), ("960-150", [890.0, 560.0], 1.5), ("960-200", [890.0, 560.0], 2.0)];
    /// A page in each of them, in both languages, as pictures to look at. `start` gives it as new, `show` draws it.
    pub fn rooms<S>(name: &str, id: &'static str, start: impl Fn(&dh_core::i18n::I18n) -> S, mut show: impl FnMut(&mut S, &mut egui::Ui, &dh_core::i18n::I18n)) {
        if std::env::var_os("DH_RASTER").is_none() {
            return;
        }
        for (room, size, k) in ROOMS {
            for (lang, l) in [(dh_core::i18n::Lang::Pt, "pt"), (dh_core::i18n::Lang::En, "en")] {
                let t = dh_core::i18n::I18n::new(lang);
                let (mut s, px) = (start(&t), size.map(|v| (v * k) as usize));
                let p = frame(px, k, |ui| {
                    ui.painter().rect_filled(ui.max_rect(), 0, theme::P.panel);
                    dh_core::ui::set_here(ui.ctx(), dh_core::ui::Here { id, icon: "Overlay", tint: theme::P.violet });
                    ui.scope_builder(egui::UiBuilder::new().max_rect(ui.max_rect().shrink(17.0)), |ui| show(&mut s, ui, &t));
                });
                save(&format!("{name}-{room}-{l}"), px, &p);
            }
        }
    }
    /// Only with a folder in `DH_RASTER`: pictures to look at.
    pub fn save(name: &str, size: [usize; 2], px: &[Pixel]) {
        let Some(f) = std::env::var_os("DH_RASTER") else { return };
        let b = px.iter().flat_map(|[b, g, r, a]| [*r, *g, *b, *a]).collect();
        image::RgbaImage::from_raw(size[0] as u32, size[1] as u32, b).unwrap().save(std::path::Path::new(&f).join(format!("{name}.png"))).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::shots::{frame, save};
    use super::*;
    use dh_core::theme::{self, P};
    use eframe::egui::{Rect, RichText, pos2, vec2};

    #[test]
    fn see_through_colours_are_painted_once() {
        let half = Color32::from_rgba_unmultiplied(255, 0, 0, 128);
        let px = frame([64, 48], 1.0, |ui| {
            let p = ui.painter();
            p.rect_filled(Rect::from_min_size(pos2(8.0, 8.0), vec2(32.0, 24.0)), 0, half);
            p.circle_filled(pos2(52.0, 24.0), 6.0, half);
        });
        let at = |x: usize, y: usize| px[y * 64 + x];
        assert_eq!((at(2, 2), at(60, 44)), ([0; 4], [0; 4]), "outside stays fully transparent");
        // the diagonal between the two triangles of the box is neither a gap nor twice as strong
        for y in 9..31 {
            for x in 9..39 {
                assert_eq!(at(x, y), at(12, 12), "{x},{y}");
            }
        }
        assert_eq!(at(12, 12)[3], 128);
        assert!(px.iter().all(|p| p[3] <= 129 && p[2] <= p[3] && p[0] <= p[3]), "colour is never stronger than its alpha");
        assert_eq!(at(52, 24), at(12, 12));
    }
    #[test]
    fn text_and_icons_are_there_at_any_scale() {
        for k in [1.0, 1.5] {
            let size = [(300.0 * k) as usize, (80.0 * k) as usize];
            let px = frame(size, k, |ui| {
                ui.painter().rect_filled(ui.max_rect(), 0, P.panel);
                ui.label(RichText::new("144 FPS").font(theme::semibold(28.0)).color(Color32::WHITE));
                dh_core::ui::icon(ui, "Zap", 24.0, P.corona);
            });
            let white = px.iter().filter(|p| p[0] > 230 && p[1] > 230 && p[2] > 230).count() as f32 / (k * k);
            assert!((200.0..2500.0).contains(&white), "{white} white points at {k}");
            assert!(px.iter().all(|p| p[3] == 255));
            save(&format!("raster-{k}"), size, &px);
        }
    }
}
