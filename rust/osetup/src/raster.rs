//! Paints what egui gives without a graphics card: Windows PE has no OpenGL and no Direct3D. Triangles by rows of pixels, the
//! screen cut in as many bands as there are cores.
use eframe::egui::epaint::{ClippedPrimitive, ImageData, Mesh, Primitive, Vertex};
use eframe::egui::{Color32, TextureId, TexturesDelta};
use std::collections::HashMap;

struct Texture {
    w: usize,
    h: usize,
    px: Vec<Color32>,
}
impl Texture {
    /// Between the four nearest points, as a graphics card does.
    fn at(&self, u: f32, v: f32) -> [f32; 4] {
        let (x, y) = ((u * self.w as f32 - 0.5).max(0.0), (v * self.h as f32 - 0.5).max(0.0));
        let (x0, y0) = ((x as usize).min(self.w - 1), (y as usize).min(self.h - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let get = |x: usize, y: usize| self.px[y.min(self.h - 1) * self.w + x.min(self.w - 1)].to_array().map(f32::from);
        let a = get(x0, y0);
        if fx < 0.01 && fy < 0.01 {
            return a;
        }
        let (b, c, d) = (get(x0 + 1, y0), get(x0, y0 + 1), get(x0 + 1, y0 + 1));
        std::array::from_fn(|i| (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy)
    }
}

/// The picture, as Windows wants it: 0x00RRGGBB from the top left corner.
#[derive(Default)]
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
    textures: HashMap<TextureId, Texture>,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Self {
        Self { w, h, px: vec![0; w * h], ..Default::default() }
    }

    /// Before painting. What is to be freed goes after it: `free`.
    pub fn load(&mut self, d: &TexturesDelta) {
        for (id, delta) in d.set.iter().flat_map(|(id, all)| all.iter().map(move |delta| (id, delta))) {
            let ImageData::Color(i) = &delta.image;
            let [w, h] = [i.width(), i.height()];
            match delta.pos {
                None => {
                    self.textures.insert(*id, Texture { w, h, px: i.pixels().to_vec() });
                }
                Some([x, y]) => {
                    let Some(t) = self.textures.get_mut(id) else { continue };
                    for row in 0..h {
                        let to = (y + row) * t.w + x;
                        t.px[to..to + w].copy_from_slice(&i.pixels()[row * w..(row + 1) * w]);
                    }
                }
            }
        }
    }
    pub fn free(&mut self, d: &TexturesDelta) {
        for id in &d.free {
            self.textures.remove(id);
        }
    }

    pub fn paint(&mut self, all: &[ClippedPrimitive], scale: f32, cores: usize) {
        let (w, h) = (self.w, self.h);
        let tall = h.div_ceil(cores.clamp(1, 16)).max(1);
        let textures = &self.textures;
        std::thread::scope(|s| {
            for (n, band) in self.px.chunks_mut(tall * w).enumerate() {
                s.spawn(move || {
                    band.fill(0);
                    let mut b = Band { px: band, w, top: n * tall };
                    for p in all {
                        let Primitive::Mesh(m) = &p.primitive else { continue };
                        let Some(t) = textures.get(&m.texture_id) else { continue };
                        let edge = |v: f32, most: usize| ((v * scale).round().max(0.0) as usize).min(most);
                        let c = Clip { left: edge(p.clip_rect.left(), w), right: edge(p.clip_rect.right(), w), top: edge(p.clip_rect.top(), h), bottom: edge(p.clip_rect.bottom(), h) };
                        b.mesh(m, t, c, scale);
                    }
                });
            }
        });
    }
}

#[derive(Clone, Copy)]
struct Clip {
    left: usize,
    right: usize,
    top: usize,
    bottom: usize,
}

struct Band<'a> {
    px: &'a mut [u32],
    w: usize,
    /// Its first row on the screen.
    top: usize,
}

fn over(dst: &mut u32, [r, g, b, a]: [u32; 4]) {
    if a >= 255 {
        *dst = r << 16 | g << 8 | b;
        return;
    }
    let (k, d) = (255 - a, *dst);
    // rounded, so that a light coat over and over does not darken the picture
    let mix = |s: u32, d: u32| (s + (d * k + 127) / 255).min(255);
    *dst = mix(r, d >> 16 & 255) << 16 | mix(g, d >> 8 & 255) << 8 | mix(b, d & 255);
}

impl Band<'_> {
    fn mesh(&mut self, m: &Mesh, t: &Texture, c: Clip, scale: f32) {
        let (top, bottom) = (c.top.max(self.top), c.bottom.min(self.top + self.px.len() / self.w));
        if top >= bottom || c.left >= c.right {
            return;
        }
        for i in m.indices.chunks_exact(3) {
            self.triangle([&m.vertices[i[0] as usize], &m.vertices[i[1] as usize], &m.vertices[i[2] as usize]], t, Clip { top, bottom, ..c }, scale);
        }
    }

    fn triangle(&mut self, v: [&Vertex; 3], t: &Texture, c: Clip, scale: f32) {
        let p = v.map(|v| (v.pos.x * scale, v.pos.y * scale));
        let area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (p[1].1 - p[0].1);
        if area.abs() < 1e-6 || !area.is_finite() {
            return;
        }
        let (low, high) = (p[0].1.min(p[1].1).min(p[2].1), p[0].1.max(p[1].1).max(p[2].1));
        // a pixel is inside when its middle is
        let first = ((low - 0.5).ceil().max(0.0) as usize).max(c.top);
        let last = ((high - 0.5).ceil().max(0.0) as usize).min(c.bottom);
        if first >= last {
            return;
        }
        let color = v.map(|v| v.color.to_array().map(f32::from));
        let flat = v[0].color == v[1].color && v[1].color == v[2].color;
        let one = v[0].uv == v[1].uv && v[1].uv == v[2].uv;
        if flat && v[0].color == Color32::TRANSPARENT {
            return;
        }
        let texel = if one { t.at(v[0].uv.x, v[0].uv.y) } else { [0.0; 4] };
        let times = |c: [f32; 4], x: [f32; 4]| -> [u32; 4] { std::array::from_fn(|i| (c[i] * x[i] / 255.0 + 0.5) as u32) };
        let solid = (flat && one).then(|| times(color[0], texel));
        if solid.is_some_and(|s| s[3] == 0 && s[0] + s[1] + s[2] == 0) {
            return;
        }
        for y in first..last {
            let yc = y as f32 + 0.5;
            let (mut from, mut to) = (f32::INFINITY, f32::NEG_INFINITY);
            for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                // the same edge of two triangles gives the same number: no gap between them and nothing painted twice
                let (a, b) = if (p[a].1, p[a].0) <= (p[b].1, p[b].0) { (p[a], p[b]) } else { (p[b], p[a]) };
                if a.1 <= yc && yc < b.1 {
                    let x = a.0 + (b.0 - a.0) * ((yc - a.1) / (b.1 - a.1));
                    from = from.min(x);
                    to = to.max(x);
                }
            }
            if from >= to {
                continue;
            }
            let from = ((from - 0.5).ceil().max(0.0) as usize).max(c.left);
            let to = ((to - 0.5).ceil().max(0.0) as usize).min(c.right);
            if from >= to {
                continue;
            }
            let row = &mut self.px[(y - self.top) * self.w..][from..to];
            if let Some(s) = solid {
                if s[3] >= 255 {
                    row.fill(s[0] << 16 | s[1] << 8 | s[2]);
                } else {
                    row.iter_mut().for_each(|d| over(d, s));
                }
                continue;
            }
            for (n, d) in row.iter_mut().enumerate() {
                let xc = (from + n) as f32 + 0.5;
                let k1 = (((xc - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (yc - p[0].1)) / area).clamp(0.0, 1.0);
                let k2 = (((p[1].0 - p[0].0) * (yc - p[0].1) - (xc - p[0].0) * (p[1].1 - p[0].1)) / area).clamp(0.0, 1.0 - k1);
                let k0 = 1.0 - k1 - k2;
                let c = if flat { color[0] } else { std::array::from_fn(|i| color[0][i] * k0 + color[1][i] * k1 + color[2][i] * k2) };
                let x = if one { texel } else { t.at(v[0].uv.x * k0 + v[1].uv.x * k1 + v[2].uv.x * k2, v[0].uv.y * k0 + v[1].uv.y * k1 + v[2].uv.y * k2) };
                over(d, times(c, x));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Pos2, Rect, epaint::ColorImage, pos2, vec2};

    fn canvas() -> Canvas {
        let mut c = Canvas::new(40, 30);
        c.textures.insert(TextureId::default(), Texture { w: 1, h: 1, px: vec![Color32::WHITE] });
        c
    }
    fn quad(r: Rect, color: Color32) -> ClippedPrimitive {
        let mut m = Mesh::default();
        m.add_colored_rect(r, color);
        ClippedPrimitive { clip_rect: Rect::from_min_size(Pos2::ZERO, vec2(40.0, 30.0)), primitive: Primitive::Mesh(m) }
    }

    /// The two halves of a square meet: a see-through one has the same colour all over, whatever the number of bands.
    #[test]
    fn a_square_has_no_seam() {
        for cores in [1, 3, 8] {
            let mut c = canvas();
            c.paint(&[quad(Rect::from_min_max(pos2(3.0, 4.0), pos2(33.0, 21.0)), Color32::from_rgba_premultiplied(100, 50, 25, 128))], 1.0, cores);
            for y in 0..30 {
                for x in 0..40 {
                    let inside = (3..33).contains(&x) && (4..21).contains(&y);
                    assert_eq!(c.px[y * 40 + x], if inside { 100 << 16 | 50 << 8 | 25 } else { 0 }, "{x} {y} {cores}");
                }
            }
        }
    }

    #[test]
    fn the_clip_and_the_edge_of_the_screen_hold() {
        let mut c = canvas();
        let mut p = quad(Rect::from_min_max(pos2(-50.0, -50.0), pos2(500.0, 500.0)), Color32::WHITE);
        p.clip_rect = Rect::from_min_max(pos2(10.0, 10.0), pos2(20.0, 12.0));
        c.paint(&[p], 1.0, 4);
        assert_eq!(c.px.iter().filter(|p| **p == 0xff_ffff).count(), 20);
    }

    #[test]
    fn a_patch_changes_only_its_part_of_a_texture() {
        let mut c = canvas();
        let id = TextureId::default();
        let img = |w: usize, h: usize, color| ColorImage::filled([w, h], color);
        let set = |image: ColorImage, pos| TexturesDelta { set: [(id, std::iter::once(eframe::egui::epaint::ImageDelta { image: image.into(), options: Default::default(), pos }).collect())].into_iter().collect(), free: Default::default() };
        for mut d in [set(img(4, 4, Color32::BLACK), None), set(img(2, 1, Color32::WHITE), Some([1, 2]))] {
            c.load(&d);
            d.clear();
        }
        let lit: Vec<usize> = c.textures[&id].px.iter().enumerate().filter(|p| *p.1 == Color32::WHITE).map(|p| p.0).collect();
        assert_eq!(lit, [9, 10]);
    }
}
