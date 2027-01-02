//! Letters, icons, pictures and boxes with Direct2D, and the small tree that bars and widgets are made of. Everything is
//! drawn only when something changed: a bar that stands still costs nothing.
use crate::R;
use crate::draw::Gpu;
use desk_model::theme::Theme;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows::core::*;
use windows_numerics::{Matrix3x2, Vector2};

/// Left, top, right, bottom, in units of 1/96 inch.
pub type Box4 = [f32; 4];
pub fn inside([l, t, r, b]: Box4, [x, y]: [f32; 2]) -> bool {
    x >= l && x < r && y >= t && y < b
}
fn rect([left, top, right, bottom]: Box4) -> D2D_RECT_F {
    D2D_RECT_F { left, top, right, bottom }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Face {
    Text,
    Medium,
    Strong,
    Display,
    Mono,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    Ground,
    Panel,
    Raised,
    Line,
    Muted,
    Text,
    Strong,
    Corona,
    Iris,
    Ok,
    Warn,
    Bad,
}
const INKS: [&str; 12] = ["ground", "panel", "raised", "line", "muted", "text", "strong", "corona", "iris", "ok", "warn", "bad"];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Start,
    Center,
}
/// Readings that a graph has room for.
pub const PAST: usize = 60;
const SERIES: [Ink; 3] = [Ink::Corona, Ink::Iris, Ink::Ok];

/// A piece of the desktop, asked for from the outside in. `A`: what a click on it does.
pub enum Node<A> {
    Col(f32, Vec<Node<A>>),
    /// Side by side, on the same middle line.
    Row(f32, Vec<Node<A>>),
    /// Takes the width that is left in a row.
    Grow(Box<Node<A>>),
    /// The same width for each.
    Even(f32, Vec<Node<A>>),
    Pad([f32; 4], Box<Node<A>>),
    Text(String, Face, f32, Ink, Side),
    Icon(&'static str, f32, Ink),
    Picture { key: String, size: [f32; 2], round: f32, or: &'static str },
    /// Lights up under the mouse; `on`: chosen.
    Button { act: A, tip: String, on: bool, round: f32, kid: Box<Node<A>> },
    Ring { of: f32, size: f32, text: String, name: String },
    Bars { tall: f32, of: Vec<f32> },
    /// Smooth lines over time, 0..1, the newest at the right. Each series has its own ink by its place: a hidden one is left empty.
    Graph { tall: f32, of: Vec<Vec<f32>> },
    Progress(f32),
    Rule,
    /// A short line in the middle: the program is open.
    Dash(f32, Ink),
    /// Something on a ground of its own.
    Block(Ink, f32, Box<Node<A>>),
    /// Exactly this wide.
    Fix(f32, Box<Node<A>>),
    Space(f32),
}
/// What has light on it and how much, 0..1. The one under the mouse, or the last that was, is at the end.
pub type Lit<'a> = &'a [(usize, f32)];
pub fn lit(l: Lit, n: usize) -> f32 {
    l.iter().find(|x| x.0 == n).map_or(0.0, |x| x.1)
}
pub struct Hit<A> {
    pub at: Box4,
    pub act: A,
    pub tip: String,
}

pub struct Kit {
    pub g: Gpu,
    pub dc: ID2D1DeviceContext,
    write: IDWriteFactory5,
    fonts: IDWriteFontCollection,
    _loader: IDWriteInMemoryFontFileLoader,
    ink: ID2D1SolidColorBrush,
    inks: [D2D1_COLOR_F; 12],
    named: HashMap<String, D2D1_COLOR_F>,
    /// By face and tenths of size.
    formats: RefCell<HashMap<(Face, u32), IDWriteTextFormat>>,
    drawings: HashMap<String, String>,
    masks: RefCell<HashMap<(&'static str, u32), Option<ID2D1Bitmap1>>>,
    pub pictures: RefCell<HashMap<String, ID2D1Bitmap1>>,
    scale: Cell<f32>,
}
const FONTS: [&[u8]; 5] = [
    include_bytes!("../../../../core/assets/fonts/RedHatText-400.ttf"),
    include_bytes!("../../../../core/assets/fonts/RedHatText-500.ttf"),
    include_bytes!("../../../../core/assets/fonts/RedHatText-600.ttf"),
    include_bytes!("../../../../core/assets/fonts/RedHatDisplay-600.ttf"),
    include_bytes!("../../../../core/assets/fonts/RedHatMono-500.ttf"),
];

fn colour([r, g, b]: [u8; 3], a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: f32::from(r) / 255.0, g: f32::from(g) / 255.0, b: f32::from(b) / 255.0, a }
}
fn colours(t: &Theme) -> (HashMap<String, D2D1_COLOR_F>, [D2D1_COLOR_F; 12]) {
    let named: HashMap<String, D2D1_COLOR_F> = t.tokens.color.keys().filter_map(|k| Some((k.clone(), colour(t.colour(k)?.srgb(), 1.0)))).collect();
    // a theme that does not name one gets it from Eclipse
    let house = |n: usize| colour([[12, 11, 10], [15, 14, 12], [34, 32, 30], [43, 41, 39], [138, 135, 130], [217, 215, 212], [247, 246, 245], [240, 232, 212], [200, 49, 69], [90, 209, 133], [240, 185, 85], [230, 105, 105]][n], 1.0);
    let inks = std::array::from_fn(|n| named.get(INKS[n]).copied().unwrap_or_else(|| house(n)));
    (named, inks)
}
impl Kit {
    pub fn new(t: &Theme) -> R<Self> {
        let g = Gpu::new(false)?;
        unsafe {
            let d2 = D2D1CreateDevice(&g.d.cast::<IDXGIDevice>()?, None)?;
            let dc = d2.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            // the colours under it are not known: letters with coloured edges would be wrong
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let write: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_ISOLATED)?;
            let loader = write.CreateInMemoryFontFileLoader()?;
            write.RegisterFontFileLoader(&loader)?;
            let set = write.CreateFontSetBuilder()?;
            for f in FONTS {
                set.AddFontFile(&loader.CreateInMemoryFontFileReference(&write, f.as_ptr().cast(), f.len() as u32, None)?)?;
            }
            let fonts = write.CreateFontCollectionFromFontSet(&set.CreateFontSet()?)?.cast()?;
            let (named, inks) = colours(t);
            let ink = dc.CreateSolidColorBrush(&inks[6], None)?;
            let drawings = serde_json::from_str(include_str!("../../../../core/assets/icons.json")).map_err(|e| e.to_string())?;
            Ok(Self { g, dc, write, fonts, _loader: loader, ink, inks, named, formats: RefCell::default(), drawings, masks: RefCell::default(), pictures: RefCell::default(), scale: Cell::new(1.0) })
        }
    }
    /// The colours of another theme, or of another tone of this one.
    pub fn wear(&mut self, t: &Theme) {
        (self.named, self.inks) = colours(t);
    }
    /// Draws on a texture, of which `size` is in pixels.
    pub fn on(&self, t: &ID3D11Texture2D, scale: f32, clear: bool, f: impl FnOnce(&Self)) -> R<()> {
        self.scale.set(scale);
        unsafe {
            let p = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, ..Default::default() };
            let b = self.dc.CreateBitmapFromDxgiSurface(&t.cast::<IDXGISurface>()?, Some(&p))?;
            self.dc.SetTarget(&b);
            self.dc.BeginDraw();
            if clear {
                self.dc.Clear(None);
            }
            self.at([0.0, 0.0]);
            f(self);
            let r = self.dc.EndDraw(None, None);
            self.dc.SetTarget(None);
            Ok(r?)
        }
    }
    pub fn scaled(&self, s: f32, at: [f32; 2]) {
        self.scale.set(s);
        self.at(at);
    }
    /// Where 0, 0 is from now on.
    pub fn at(&self, [x, y]: [f32; 2]) {
        let s = self.scale.get();
        unsafe { self.dc.SetTransform(&Matrix3x2 { M11: s, M12: 0.0, M21: 0.0, M22: s, M31: x * s, M32: y * s }) };
    }
    fn brush(&self, c: D2D1_COLOR_F, a: f32) -> &ID2D1SolidColorBrush {
        unsafe { self.ink.SetColor(&D2D1_COLOR_F { a: c.a * a, ..c }) };
        &self.ink
    }
    pub fn ink(&self, i: Ink) -> D2D1_COLOR_F {
        self.inks[i as usize]
    }
    /// A colour of the theme by its name.
    pub fn named(&self, n: &str) -> D2D1_COLOR_F {
        self.named.get(n).copied().unwrap_or(self.inks[1])
    }
    pub fn fill(&self, at: Box4, round: f32, c: D2D1_COLOR_F, a: f32) {
        let r = D2D1_ROUNDED_RECT { rect: rect(at), radiusX: round, radiusY: round };
        unsafe { self.dc.FillRoundedRectangle(&r, self.brush(c, a)) };
    }
    /// A line inside the edge of a box, sharp at any scale.
    pub fn edge(&self, [l, t, r, b]: Box4, round: f32, c: D2D1_COLOR_F, a: f32) {
        let s = self.scale.get();
        let w = s.round().max(1.0) / s;
        let h = w / 2.0;
        let r = D2D1_ROUNDED_RECT { rect: rect([l + h, t + h, r - h, b - h]), radiusX: round - h, radiusY: round - h };
        unsafe { self.dc.DrawRoundedRectangle(&r, self.brush(c, a), w, None) };
    }
    pub fn dot(&self, [x, y]: [f32; 2], r: f32, c: D2D1_COLOR_F, a: f32) {
        unsafe { self.dc.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: r, radiusY: r }, self.brush(c, a)) };
    }
    fn arc(&self, [x, y]: [f32; 2], r: f32, of: f32, wide: f32, c: D2D1_COLOR_F) {
        let of = of.clamp(0.0, 1.0);
        unsafe {
            if of > 0.995 {
                self.dc.DrawEllipse(&D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: r, radiusY: r }, self.brush(c, 1.0), wide, None);
                return;
            }
            let draw = || -> Result<()> {
                let f = self.dc.GetFactory()?;
                let p = f.CreatePathGeometry()?;
                let s = p.Open()?;
                let (sin, cos) = (of * std::f32::consts::TAU).sin_cos();
                s.BeginFigure(Vector2 { X: x, Y: y - r }, D2D1_FIGURE_BEGIN_HOLLOW);
                s.AddArc(&D2D1_ARC_SEGMENT { point: Vector2 { X: x + sin * r, Y: y - cos * r }, size: D2D_SIZE_F { width: r, height: r }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: if of > 0.5 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL } });
                s.EndFigure(D2D1_FIGURE_END_OPEN);
                s.Close()?;
                let cap = D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_FLAT, lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 1.0, dashStyle: D2D1_DASH_STYLE_SOLID, dashOffset: 0.0 };
                self.dc.DrawGeometry(&p, self.brush(c, 1.0), wide, &f.CreateStrokeStyle(&cap, None)?);
                Ok(())
            };
            let _ = draw();
        }
    }

    /// A smooth line through the readings with a light fill under it.
    fn graph(&self, [l, t, r, b]: Box4, l_of: &[f32], c: D2D1_COLOR_F) {
        if l_of.len() < 2 {
            return;
        }
        let l_of = &l_of[l_of.len().saturating_sub(PAST)..];
        let step = (r - l) / (PAST - 1) as f32;
        let p: Vec<[f32; 2]> = l_of.iter().enumerate().map(|(i, v)| [r - (l_of.len() - 1 - i) as f32 * step, b - 1.0 - v.clamp(0.0, 1.0) * (b - t - 2.0)]).collect();
        let at = |i: usize| p[i.min(p.len() - 1)];
        let point = |[x, y]: [f32; 2]| Vector2 { X: x, Y: y };
        // the turns never take it out of its box
        let held = |[x, y]: [f32; 2]| point([x, y.clamp(t + 1.0, b - 1.0)]);
        let curves: Vec<D2D1_BEZIER_SEGMENT> = (0..p.len() - 1).map(|i| {
            let (a, from, to, z) = (at(i.saturating_sub(1)), at(i), at(i + 1), at(i + 2));
            D2D1_BEZIER_SEGMENT { point1: held([from[0] + (to[0] - a[0]) / 6.0, from[1] + (to[1] - a[1]) / 6.0]), point2: held([to[0] - (z[0] - from[0]) / 6.0, to[1] - (z[1] - from[1]) / 6.0]), point3: point(to) }
        }).collect();
        unsafe {
            let draw = |fill: bool| -> Result<()> {
                let f = self.dc.GetFactory()?;
                let g = f.CreatePathGeometry()?;
                let s = g.Open()?;
                if fill {
                    s.BeginFigure(point([p[0][0], b]), D2D1_FIGURE_BEGIN_FILLED);
                    s.AddLine(point(p[0]));
                } else {
                    s.BeginFigure(point(p[0]), D2D1_FIGURE_BEGIN_HOLLOW);
                }
                for x in &curves {
                    s.AddBezier(x);
                }
                if fill {
                    s.AddLine(point([at(p.len() - 1)[0], b]));
                }
                s.EndFigure(if fill { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
                s.Close()?;
                if fill {
                    self.dc.FillGeometry(&g, self.brush(c, 0.14), None);
                } else {
                    self.dc.DrawGeometry(&g, self.brush(c, 1.0), 1.6, None);
                }
                Ok(())
            };
            let _ = draw(true);
            let _ = draw(false);
        }
    }

    fn format(&self, face: Face, size: f32) -> Result<IDWriteTextFormat> {
        let key = (face, (size * 10.0) as u32);
        if let Some(f) = self.formats.borrow().get(&key) {
            return Ok(f.clone());
        }
        let (family, weight) = match face {
            Face::Text => (w!("Red Hat Text"), DWRITE_FONT_WEIGHT_NORMAL),
            Face::Medium => (w!("Red Hat Text"), DWRITE_FONT_WEIGHT_MEDIUM),
            Face::Strong => (w!("Red Hat Text"), DWRITE_FONT_WEIGHT_SEMI_BOLD),
            Face::Display => (w!("Red Hat Display"), DWRITE_FONT_WEIGHT_SEMI_BOLD),
            Face::Mono => (w!("Red Hat Mono"), DWRITE_FONT_WEIGHT_MEDIUM),
        };
        unsafe {
            let f = self.write.CreateTextFormat(family, &self.fonts, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("pt-BR"))?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            f.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() }, &self.write.CreateEllipsisTrimmingSign(&f)?)?;
            self.formats.borrow_mut().insert(key, f.clone());
            Ok(f)
        }
    }
    fn set(&self, text: &str, face: Face, size: f32, wide: f32) -> Result<IDWriteTextLayout> {
        let t: Vec<u16> = text.encode_utf16().take(400).collect();
        unsafe {
            let l = self.write.CreateTextLayout(&t, &self.format(face, size)?, wide.max(0.0), 1000.0)?;
            // numbers that change do not push what is beside them
            let y = self.write.CreateTypography()?;
            y.AddFontFeature(DWRITE_FONT_FEATURE { nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, parameter: 1 })?;
            y.AddFontFeature(DWRITE_FONT_FEATURE { nameTag: DWRITE_FONT_FEATURE_TAG_KERNING, parameter: 1 })?;
            l.SetTypography(&y, DWRITE_TEXT_RANGE { startPosition: 0, length: t.len() as u32 })?;
            Ok(l)
        }
    }
    pub fn wide(&self, text: &str, face: Face, size: f32) -> [f32; 2] {
        let mut m = DWRITE_TEXT_METRICS::default();
        match self.set(text, face, size, 4000.0) {
            Ok(l) if unsafe { l.GetMetrics(&mut m) }.is_ok() => [m.widthIncludingTrailingWhitespace.ceil(), m.height],
            _ => [0.0, size],
        }
    }
    pub fn text(&self, text: &str, face: Face, size: f32, c: D2D1_COLOR_F, [l, t, r, _]: Box4, side: Side) {
        let Ok(x) = self.set(text, face, size, r - l) else { return };
        unsafe {
            let _ = x.SetTextAlignment(match side {
                Side::Start => DWRITE_TEXT_ALIGNMENT_LEADING,
                Side::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            });
            self.dc.DrawTextLayout(Vector2 { X: l, Y: t }, &x, self.brush(c, 1.0), D2D1_DRAW_TEXT_OPTIONS_NONE);
        }
    }

    /// One of the drawings of DarkHub, made again for each size in pixels.
    pub fn icon(&self, name: &'static str, [x, y]: [f32; 2], size: f32, c: D2D1_COLOR_F) {
        let s = self.scale.get();
        let px = (size * s).round().max(1.0) as u32;
        let mut masks = self.masks.borrow_mut();
        let m = masks.entry((name, px)).or_insert_with(|| self.drawings.get(name).and_then(|d| raster(d, px)).and_then(|b| self.bitmap(&b, [px, px]).ok()));
        let Some(m) = m else { return };
        // on whole pixels, or the edges would blur
        let snap = |v: f32| (v * s).round() / s;
        let (x, y) = (snap(x - size / 2.0), snap(y - size / 2.0));
        let to = rect([x, y, x + px as f32 / s, y + px as f32 / s]);
        unsafe {
            self.dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            self.dc.FillOpacityMask(&*m, self.brush(c, 1.0), Some(&to), None);
            self.dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
    }
    /// Blue, green, red and what lets the back through, already multiplied by it.
    pub fn bitmap(&self, b: &[u8], [w, h]: [u32; 2]) -> R<ID2D1Bitmap1> {
        if b.len() < (w * h * 4) as usize || w == 0 || h == 0 {
            return Err("half a picture".into());
        }
        let p = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
        Ok(unsafe { self.dc.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(b.as_ptr().cast()), w * 4, &p)? })
    }
    /// Fills the box without stretching. False: there is no such picture yet.
    pub fn picture(&self, key: &str, at: Box4, round: f32, a: f32) -> bool {
        let all = self.pictures.borrow();
        let Some(b) = all.get(key) else { return false };
        unsafe {
            let s = b.GetSize();
            let (w, h) = (at[2] - at[0], at[3] - at[1]);
            let k = (w / s.width).max(h / s.height);
            let (x, y) = ((s.width - w / k) / 2.0, (s.height - h / k) / 2.0);
            let from = rect([x, y, s.width - x, s.height - y]);
            let draw = |k: &Self| k.dc.DrawBitmap(b, Some(&rect(at)), a, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, Some(&from), None);
            if round <= 0.0 {
                draw(self);
                return true;
            }
            let Ok(f) = self.dc.GetFactory() else { return false };
            let Ok(g) = f.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT { rect: rect(at), radiusX: round, radiusY: round }) else { return false };
            let g: Result<ID2D1Geometry> = g.cast();
            let Ok(g) = g else { return false };
            let mut p = D2D1_LAYER_PARAMETERS1 { contentBounds: rect(at), geometricMask: std::mem::ManuallyDrop::new(Some(g)), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: Matrix3x2::identity(), opacity: 1.0, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE };
            self.dc.PushLayer(&p, None);
            draw(self);
            self.dc.PopLayer();
            std::mem::ManuallyDrop::drop(&mut p.geometricMask);
        }
        true
    }

    /// Width and height that `n` wants, in no more than `max` of width.
    pub fn size<A>(&self, n: &Node<A>, max: f32) -> [f32; 2] {
        match n {
            Node::Col(gap, l) => {
                let s: Vec<_> = l.iter().map(|k| self.size(k, max)).collect();
                [s.iter().map(|x| x[0]).fold(0.0, f32::max), s.iter().map(|x| x[1]).sum::<f32>() + gap * l.len().saturating_sub(1) as f32]
            }
            Node::Row(gap, l) => {
                let s = self.row(*gap, l, max);
                [s.iter().map(|x| x[0]).sum::<f32>() + gap * l.len().saturating_sub(1) as f32, s.iter().map(|x| x[1]).fold(0.0, f32::max)]
            }
            Node::Grow(k) => [max, self.size(k, max)[1]],
            Node::Even(gap, l) => {
                let w = (max - gap * l.len().saturating_sub(1) as f32) / l.len().max(1) as f32;
                [max, l.iter().map(|k| self.size(k, w)[1]).fold(0.0, f32::max)]
            }
            Node::Pad([a, b, c, d], k) => {
                let s = self.size(k, max - a - c);
                [s[0] + a + c, s[1] + b + d]
            }
            Node::Text(t, f, s, _, _) => {
                let [w, h] = self.wide(t, *f, *s);
                [w.min(max), h]
            }
            Node::Icon(_, s, _) => [*s, *s],
            Node::Picture { size, .. } => [if size[0] == 0.0 { max } else { size[0] }, size[1]],
            Node::Button { kid, .. } | Node::Block(_, _, kid) => self.size(kid, max),
            // without a name under it, it is only the ring
            Node::Ring { size, name, .. } => [size.min(max), size + if name.is_empty() { 0.0 } else { 22.0 }],
            Node::Bars { tall, .. } | Node::Graph { tall, .. } => [max, *tall],
            Node::Progress(_) => [max, 3.0],
            Node::Rule => [max, 1.0],
            Node::Dash(..) => [1.0, 3.0],
            Node::Fix(w, k) => [*w, self.size(k, *w)[1]],
            Node::Space(s) => [*s, *s],
        }
    }
    fn row<A>(&self, gap: f32, l: &[Node<A>], max: f32) -> Vec<[f32; 2]> {
        let mut left = max - gap * l.len().saturating_sub(1) as f32;
        let mut s: Vec<Option<[f32; 2]>> = l.iter().map(|k| (!matches!(k, Node::Grow(_))).then(|| {
            let s = self.size(k, left.max(0.0));
            left -= s[0];
            s
        })).collect();
        let each = left.max(0.0) / s.iter().filter(|x| x.is_none()).count().max(1) as f32;
        s.iter_mut().zip(l).map(|(s, k)| s.unwrap_or_else(|| self.size(k, each))).collect()
    }
    /// Draws `n` in the box and writes down what can be clicked. `hot`: which of those are lit.
    pub fn put<A: Clone>(&self, n: &Node<A>, at: Box4, hot: Lit, hits: &mut Vec<Hit<A>>) {
        let [l, t, r, b] = at;
        match n {
            Node::Col(gap, kids) => {
                let mut y = t;
                for k in kids {
                    let h = self.size(k, r - l)[1];
                    self.put(k, [l, y, r, y + h], hot, hits);
                    y += h + gap;
                }
            }
            Node::Row(gap, kids) => {
                let mut x = l;
                for (k, [w, h]) in kids.iter().zip(self.row(*gap, kids, r - l)) {
                    let y = t + (b - t - h) / 2.0;
                    self.put(k, [x, y, x + w, y + h], hot, hits);
                    x += w + gap;
                }
            }
            Node::Even(gap, kids) => {
                let w = (r - l - gap * kids.len().saturating_sub(1) as f32) / kids.len().max(1) as f32;
                for (i, k) in kids.iter().enumerate() {
                    let x = l + i as f32 * (w + gap);
                    self.put(k, [x, t, x + w, b], hot, hits);
                }
            }
            Node::Grow(k) => self.put(k, at, hot, hits),
            Node::Pad([a, p, c, d], k) => self.put(k, [l + a, t + p, r - c, b - d], hot, hits),
            Node::Text(s, f, size, i, side) => self.text(s, *f, *size, self.ink(*i), at, *side),
            Node::Icon(name, s, i) => self.icon(name, [(l + r) / 2.0, (t + b) / 2.0], *s, self.ink(*i)),
            Node::Picture { key, round, or, .. } => {
                let icon = self.pictures.borrow().get(key).filter(|_| key.starts_with("icon:")).map(|b| unsafe { b.GetSize() });
                if let Some(s) = icon {
                    // never stretched or cut: whole, and on a tile of a widget with a ground and room around it
                    let tile = (r - l).min(b - t) > 24.0;
                    if tile {
                        self.fill(at, *round, self.ink(Ink::Raised), 1.0);
                    }
                    let side = if tile { ((r - l).min(b - t) * 0.66).min(56.0) } else { (r - l).min(b - t) };
                    let k = side / s.width.max(s.height).max(1.0) / 2.0;
                    let (x, y, w, h) = ((l + r) / 2.0, (t + b) / 2.0, s.width * k, s.height * k);
                    self.picture(key, [x - w, y - h, x + w, y + h], 0.0, 1.0);
                } else if !self.picture(key, at, *round, 1.0) {
                    self.fill(at, *round, self.ink(Ink::Raised), 1.0);
                    self.icon(or, [(l + r) / 2.0, (t + b) / 2.0], ((b - t) * 0.42).min(26.0), self.ink(Ink::Muted));
                }
            }
            Node::Button { act, tip, on, round, kid } => {
                let over = lit(hot, hits.len());
                hits.push(Hit { at, act: act.clone(), tip: tip.clone() });
                if *on || over > 0.0 {
                    self.fill(at, *round, self.ink(Ink::Raised), if *on { 1.0 } else { 0.75 * over });
                }
                self.put(kid, at, hot, hits);
            }
            Node::Ring { of, size, text, name } => {
                let (c, r) = ([(l + r) / 2.0, t + size / 2.0], size / 2.0 - 4.0);
                self.arc(c, r, 1.0, 5.0, self.ink(Ink::Line));
                // a ring of seconds is not one that is nearly full
                self.arc(c, r, *of, 5.0, self.ink(if *of > 0.92 && !name.is_empty() { Ink::Iris } else { Ink::Corona }));
                let h = self.wide(text, Face::Mono, 15.0)[1];
                self.text(text, Face::Mono, 15.0, self.ink(Ink::Strong), [c[0] - r, c[1] - h / 2.0, c[0] + r, 0.0], Side::Center);
                self.text(name, Face::Text, 12.0, self.ink(Ink::Muted), [l, t + size + 5.0, at[2], 0.0], Side::Center);
            }
            Node::Bars { of, .. } => {
                let (n, h) = (of.len().max(1) as f32, b - t);
                let step = (r - l) / n;
                let w = (step * 0.62).max(1.0);
                for (i, v) in of.iter().enumerate() {
                    let x = l + step * i as f32 + (step - w) / 2.0;
                    let v = (v * h).max(w.min(3.0));
                    self.fill([x, b - v, x + w, b], w / 2.0, self.ink(Ink::Corona), 1.0);
                }
            }
            Node::Graph { of, .. } => {
                self.fill([l, b - 1.0, r, b], 0.0, self.ink(Ink::Line), 0.8);
                for (s, i) in of.iter().zip(SERIES) {
                    self.graph(at, s, self.ink(i));
                }
            }
            Node::Progress(v) => {
                self.fill(at, 1.5, self.ink(Ink::Line), 1.0);
                if *v > 0.0 {
                    self.fill([l, t, l + (r - l) * v.min(1.0), b], 1.5, self.ink(Ink::Corona), 1.0);
                }
            }
            Node::Rule => self.fill(at, 0.0, self.ink(Ink::Line), 0.7),
            Node::Dash(w, i) => self.fill([(l + r - w) / 2.0, t, (l + r + w) / 2.0, b], 1.5, self.ink(*i), 1.0),
            Node::Block(i, round, k) => {
                self.fill(at, *round, self.ink(*i), 1.0);
                self.put(k, at, hot, hits);
            }
            Node::Fix(_, k) => self.put(k, at, hot, hits),
            Node::Space(_) => {}
        }
    }
}

/// A drawing of 24 by 24 as `px` by `px` points: only how much of each point is covered counts.
fn raster(svg: &str, px: u32) -> Option<Vec<u8>> {
    let t = resvg::usvg::Tree::from_str(svg, &Default::default()).ok()?;
    let mut p = resvg::tiny_skia::Pixmap::new(px, px)?;
    let k = px as f32 / t.size().width().max(1.0);
    resvg::render(&t, resvg::tiny_skia::Transform::from_scale(k, k), &mut p.as_mut());
    Some(p.take())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_graph_draws_each_series_that_has_readings() {
        let theme = Theme::read(include_str!("../../../themes/pokeralho.eclipse/darkhub-theme.json")).unwrap();
        let k = Kit::new(&theme).unwrap();
        let c = k.g.canvas([200, 60]).unwrap();
        let drawn = |of: Vec<Vec<f32>>| {
            let n: Node<()> = Node::Graph { tall: 60.0, of };
            assert_eq!(k.size(&n, 200.0), [200.0, 60.0]);
            k.on(&c, 1.0, true, |k| k.put(&n, [0.0, 0.0, 200.0, 60.0], &[], &mut vec![])).unwrap();
            k.g.read(&c, [200, 60]).unwrap()
        };
        let wave: Vec<f32> = (0..200).map(|i| (i as f32 * 0.3).sin().abs()).collect();
        let (none, one) = (drawn(vec![]), drawn(vec![wave.clone()]));
        assert!(none != one && drawn(vec![vec![0.5]]) == none, "one reading is no line yet");
        // the same readings of another series have another ink
        assert!(drawn(vec![vec![], wave]) != one);
        // what is not a number from 0 to 1 breaks nothing
        drawn(vec![vec![f32::NAN, 9.0, -4.0, f32::INFINITY]]);
    }
}
