//! The pictures of the games on the screen: cover, wide art, logo and icon. Read on other threads, handed to the graphics
//! card a little per frame and let go when nobody has looked at them for long. A game without pictures gets a card in the
//! colour of its icon.
use crate::covers;
use crate::library::Game;
use dh_core::theme::{self, P};
use dh_core::{motion, ui};
use eframe::egui::epaint::RectShape;
use eframe::egui::{self, Color32, ColorImage, Context, CornerRadius, Id, Rect, TextureHandle, TextureOptions, Ui, Vec2, ViewportId, lerp, pos2, vec2};
use image::RgbaImage;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    Cover,
    Hero,
    Logo,
    Icon,
}

#[derive(Clone)]
pub struct Pic {
    pub tex: TextureHandle,
    /// The colour one remembers it by. None: it is grey.
    pub tint: Option<Color32>,
    /// When it came on the screen the first time.
    born: f64,
}
pub enum Look {
    /// On its way. `far`: from the internet, it may take a while.
    Wait { far: bool },
    None,
    Pic(Pic),
}

type Key = (u64, Kind);
enum Slot {
    Asked { far: bool },
    Read(ColorImage, Option<Color32>),
    Ready(Pic),
    None,
    /// There was none, and it is time to look again.
    Old,
}
struct Entry {
    slot: Slot,
    /// Bytes in memory.
    size: usize,
    /// Frame that wanted it last.
    seen: u64,
}
struct Ask {
    key: Key,
    game: Game,
    far: bool,
}
#[derive(Default)]
struct Shelf {
    all: HashMap<Key, Entry>,
    asks: Vec<Ask>,
    /// Threads at work: with the disk and with the internet.
    busy: [usize; 2],
    frame: u64,
    /// Bytes handed to the graphics card in this frame.
    sent: usize,
    /// Somebody looks from time to time whether the pictures are still wanted.
    watched: bool,
    /// They were let go while nobody saw the window: none is read before it is seen again.
    asleep: bool,
}
static SHELF: LazyLock<Mutex<Shelf>> = LazyLock::new(Default::default);
fn shelf() -> MutexGuard<'static, Shelf> {
    SHELF.lock().unwrap_or_else(|e| e.into_inner())
}

/// What one frame may send to the graphics card. One picture always goes, also when it alone is more than this.
const FRAME: usize = 3 << 20;
/// What all pictures may hold.
const MEMORY: usize = 96 << 20;
const THREADS: [usize; 2] = [3, 4];
/// All of a picture.
const WHOLE: Rect = Rect { min: pos2(0.0, 0.0), max: pos2(1.0, 1.0) };
/// The same from the other end.
const TURNED: Rect = Rect { min: pos2(1.0, 1.0), max: pos2(0.0, 0.0) };

fn key(g: &Game, kind: Kind) -> Key {
    let mut h = DefaultHasher::new();
    (&g.name, &g.steam_app_id, &g.store).hash(&mut h);
    if kind == Kind::Icon { (&g.exe_path, &g.shop.icon).hash(&mut h) } else { g.cover_path.hash(&mut h) }
    (h.finish(), kind)
}

/// The picture as it is now; asks for it the first time. Never waits.
pub fn get(ctx: &Context, g: &Game, kind: Kind) -> Look {
    let k = key(g, kind);
    let now = ctx.cumulative_frame_nr();
    let mut s = shelf();
    let s = &mut *s;
    if s.frame != now {
        (s.frame, s.sent) = (now, 0);
        s.asleep = s.asleep && unseen();
    }
    if s.asleep {
        return Look::Wait { far: false };
    }
    let e = match s.all.get_mut(&k) {
        Some(e) if !matches!(e.slot, Slot::Old) => e,
        was => {
            // what stands for a picture that is not there stays until the answer comes
            let far = was.is_some();
            s.all.insert(k, Entry { slot: Slot::Asked { far }, size: 0, seen: now });
            s.asks.push(Ask { key: k, game: g.clone(), far: false });
            hire(s, ctx, false);
            return Look::Wait { far };
        }
    };
    e.seen = now;
    match &mut e.slot {
        Slot::Asked { far } => Look::Wait { far: *far },
        Slot::None | Slot::Old => Look::None,
        Slot::Ready(p) => Look::Pic(p.clone()),
        Slot::Read(..) if !fits(s.sent, e.size) => {
            ctx.request_repaint();
            Look::Wait { far: false }
        }
        Slot::Read(image, tint) => {
            s.sent += e.size;
            // made smaller by the card itself in small lists, without flicker
            let look = TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
            let p = Pic { tex: ctx.load_texture("game", std::mem::take(image), look), tint: *tint, born: ctx.input(|i| i.time) };
            e.slot = Slot::Ready(p.clone());
            forget(s);
            if !std::mem::replace(&mut s.watched, true) {
                watch(ctx.clone());
            }
            Look::Pic(p)
        }
    }
}
/// The pictures that were not there are looked for again, once each: the internet may be back, or Steam brought them now.
pub fn again() {
    shelf().all.values_mut().filter(|e| matches!(e.slot, Slot::None)).for_each(|e| e.slot = Slot::Old);
}
/// Reads what the page of a game shows first, before it is asked for.
pub fn soon(ctx: &Context, g: &Game) {
    for kind in [Kind::Hero, Kind::Logo] {
        get(ctx, g, kind);
    }
}
fn fits(sent: usize, more: usize) -> bool {
    sent == 0 || sent + more <= FRAME
}
/// Lets the pictures go that were wanted longest ago, never one of the last frames.
fn forget(s: &mut Shelf) {
    let mut held: usize = s.all.values().map(|e| e.size).sum();
    if held <= MEMORY {
        return;
    }
    let mut old: Vec<(u64, Key, usize)> = s.all.iter().filter(|e| e.1.size > 0 && e.1.seen + 2 < s.frame).map(|(k, e)| (e.seen, *k, e.size)).collect();
    old.sort_unstable_by_key(|o| o.0);
    for (_, k, size) in old {
        if held <= MEMORY {
            return;
        }
        s.all.remove(&k);
        held -= size;
    }
}

/// The window is in the notification area, minimised, or behind a game that fills the screen.
fn unseen() -> bool {
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::{IsIconic, IsWindowVisible}};
    let w = HWND(dh_core::sys::window() as *mut _);
    // SAFETY: only questions; a window that is gone answers no
    eframe::COVERED.load(Relaxed) || !w.is_invalid() && unsafe { !IsWindowVisible(w).as_bool() || IsIconic(w).as_bool() }
}
/// Lets all pictures go after five minutes in which none was on the screen: a game needs the memory of the card more. They
/// are read again when they are looked at.
fn watch(ctx: Context) {
    std::thread::spawn(move || {
        let mut away = 0;
        while away < 10 {
            std::thread::sleep(Duration::from_secs(30));
            let drawn = shelf().frame + 2 >= ctx.cumulative_frame_nr_for(ViewportId::ROOT);
            away = if drawn && !unseen() { 0 } else { away + 1 };
        }
        let hidden = unseen();
        let old = sleep(&mut shelf(), hidden);
        drop(old);
        // the card gives the memory back in the next picture of the window, which a hidden one only has when it is asked for
        if hidden {
            ctx.send_viewport_cmd_to(ViewportId::ROOT, egui::ViewportCommand::RequestPaintWhileHidden);
            std::thread::sleep(Duration::from_secs(1)); // the order is read in one turn and obeyed in the next
        }
        ctx.request_repaint_of(ViewportId::ROOT);
    });
}
/// Takes out what holds memory; that a game has no picture is still known.
fn sleep(s: &mut Shelf, hidden: bool) -> Vec<Entry> {
    (s.watched, s.asleep) = (false, hidden);
    s.all.extract_if(|_, e| e.size > 0).map(|e| e.1).collect()
}

/// One more thread, when there is work for it.
fn hire(s: &mut Shelf, ctx: &Context, far: bool) {
    let lane = usize::from(far);
    if s.busy[lane] < THREADS[lane] {
        s.busy[lane] += 1;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            dh_core::work::quiet();
            while let Some(a) = next(far) {
                // a picture that breaks its reader is a picture that is not there; the thread goes on
                let r = std::panic::catch_unwind(|| read(&a.game, a.key.1, far)).unwrap_or(Found::Nothing);
                done(a, r, &ctx);
                ctx.request_repaint_of(ViewportId::ROOT);
            }
        });
    }
}
/// The newest request that is still on the screen: what was scrolled away is not read. The thread leaves when there is none.
fn next(far: bool) -> Option<Ask> {
    let mut s = shelf();
    let s = &mut *s;
    while let Some(i) = s.asks.iter().rposition(|a| a.far == far) {
        let a = s.asks.remove(i);
        match s.all.get(&a.key) {
            Some(e) if e.seen + 2 >= s.frame => return Some(a),
            _ => _ = s.all.remove(&a.key),
        }
    }
    s.busy[usize::from(far)] -= 1;
    None
}
fn done(a: Ask, r: Found, ctx: &Context) {
    let mut s = shelf();
    let Some(e) = s.all.get_mut(&a.key) else { return };
    match r {
        Found::Picture(image, tint) => {
            e.size = image.pixels().len() * 4;
            e.slot = Slot::Read(image, tint);
        }
        Found::Nothing => e.slot = Slot::None,
        Found::AskTheStore => {
            e.slot = Slot::Asked { far: true };
            s.asks.push(Ask { far: true, ..a });
            hire(&mut s, ctx, true);
        }
    }
}

enum Found {
    Picture(ColorImage, Option<Color32>),
    Nothing,
    AskTheStore,
}
fn read(g: &Game, kind: Kind, far: bool) -> Found {
    let file = if far { covers::fetch(g, kind) } else { covers::local(g, kind) };
    let image = match kind {
        Kind::Icon => file.and_then(|f| icon(&f)),
        Kind::Logo => match file.map(|f| open(&f)) {
            // a logo that cannot be used is not looked for again
            Some(i) => return i.and_then(logo_of).map_or(Found::Nothing, picture),
            None => None,
        },
        Kind::Cover => file.and_then(|f| open(&f)).map(|i| within(i, 400, 600)),
        Kind::Hero => file.and_then(|f| open(&f)).map(|i| within(i, 1920, 900)),
    };
    match image {
        Some(i) => picture(i),
        None if !far && covers::may_be_online(g, kind) => Found::AskTheStore,
        // the cover, out of focus, is better than nothing behind the name
        None if kind == Kind::Hero => covers::local(g, Kind::Cover).and_then(|f| open(&f)).map_or(Found::Nothing, |i| picture(soft(&i))),
        None => Found::Nothing,
    }
}
fn picture(i: RgbaImage) -> Found {
    let tint = tint_of(&i);
    Found::Picture(ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], &i), tint)
}
fn open(file: &Path) -> Option<RgbaImage> {
    Some(image::ImageReader::open(file).ok()?.with_guessed_format().ok()?.decode().ok()?.to_rgba8())
}
/// Smaller when it is larger than what is ever shown.
fn within(i: RgbaImage, w: u32, h: u32) -> RgbaImage {
    if i.width() <= w && i.height() <= h { i } else { image::DynamicImage::from(i).thumbnail(w, h).to_rgba8() }
}
/// The middle of a cover as wide art without any detail.
fn soft(i: &RgbaImage) -> RgbaImage {
    let (w, h) = i.dimensions();
    let tall = (w * 31 / 96).clamp(1, h);
    let band = image::imageops::crop_imm(i, 0, (h - tall) / 3, w, tall).to_image();
    image::imageops::blur(&image::imageops::thumbnail(&band, 96, 31), 3.0)
}

/// How light a colour is for the eye, 0 to 1.
fn light(c: [u8; 3]) -> f32 {
    let l = |v: u8| { let v = f32::from(v) / 255.0; if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } };
    0.2126 * l(c[0]) + 0.7152 * l(c[1]) + 0.0722 * l(c[2])
}
/// Empty borders cut. None when it is a whole picture, or when most of its lines would be lost on the dark end of the art:
/// the name is written instead.
fn logo_of(i: RgbaImage) -> Option<RgbaImage> {
    let (mut x, mut y) = ([u32::MAX, 0], [u32::MAX, 0]);
    for (px, py, _) in i.enumerate_pixels().filter(|p| p.2[3] > 16) {
        (x, y) = ([x[0].min(px), x[1].max(px)], [y[0].min(py), y[1].max(py)]);
    }
    if x[0] > x[1] {
        return None;
    }
    let logo = within(image::imageops::crop_imm(&i, x[0], y[0], x[1] - x[0] + 1, y[1] - y[0] + 1).to_image(), 640, 360);
    let small = within(logo.clone(), 160, 90);
    let ground = light([P.panel.r(), P.panel.g(), P.panel.b()]) + 0.05;
    // how solid each point is, how light on its own and how light over the ground
    let v: Vec<[f32; 3]> = small.pixels().map(|c| (f32::from(c[3]) / 255.0, light([c[0], c[1], c[2]]) + 0.05)).map(|(a, l)| [a, l, l * a + ground * (1.0 - a)]).collect();
    let far = |a: f32, b: f32| a.max(b) >= 2.0 * a.min(b);
    let (wide, mut lines, mut seen) = (small.width() as usize, 0, 0);
    for (n, a) in v.iter().enumerate() {
        for b in [v.get(n + 1).filter(|_| (n + 1) % wide != 0), v.get(n + wide)].into_iter().flatten() {
            if (a[0] - b[0]).abs() > 0.4 || a[0].min(b[0]) > 0.6 && far(a[1], b[1]) {
                lines += 1;
                seen += usize::from(far(a[2], b[2]));
            }
        }
    }
    let solid = v.iter().filter(|p| p[0] > 0.5).count();
    (solid * 40 < v.len() * 39 && seen * 100 > lines * 46).then_some(logo)
}

/// The strongest colour of a picture, light enough to be read on black. None when it is grey.
fn tint_of(i: &RgbaImage) -> Option<Color32> {
    let mut hues = [[0f32; 4]; 12];
    let step = (i.pixels().len() / 4000).max(1);
    for c in i.pixels().step_by(step).filter(|c| c[3] > 128) {
        let c = [c[0], c[1], c[2]];
        // how strong the colour is, also a dark one
        let w = f32::from(c.iter().max().unwrap() - c.iter().min().unwrap()) / 255.0;
        if w > 0.12 {
            let b = &mut hues[(egui::ecolor::Hsva::from_srgb(c).h * 12.0) as usize % 12];
            for (sum, v) in b.iter_mut().zip(c) {
                *sum += f32::from(v) * w;
            }
            b[3] += w;
        }
    }
    let b = hues.iter().max_by(|a, b| a[3].total_cmp(&b[3])).filter(|b| b[3] > 0.02 * (i.pixels().len() / step) as f32)?;
    let mut h = egui::ecolor::Hsva::from_srgb([0, 1, 2].map(|n| (b[n] / b[3]) as u8));
    (h.s, h.v) = (h.s.clamp(0.35, 0.72), h.v.clamp(0.78, 0.95));
    let [r, g, b] = h.to_srgb();
    Some(Color32::from_rgb(r, g, b))
}

/// Icon of a program or of an `.ico` file, 128 pixels wide.
fn icon(file: &Path) -> Option<RgbaImage> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO, PrivateExtractIconsW};
    const N: i32 = 128;
    let mut name = [0u16; 260];
    let w: Vec<u16> = file.as_os_str().encode_wide().collect();
    name.get_mut(..w.len()).filter(|n| n.len() < 260)?.copy_from_slice(&w);
    let mut i = [HICON::default()];
    unsafe {
        let n = PrivateExtractIconsW(&name, 0, N, N, Some(&mut i), None, 0);
        if n != 1 || i[0].is_invalid() {
            return None;
        }
        let mut info = ICONINFO::default();
        let ok = GetIconInfo(i[0], &mut info).is_ok();
        let _ = DestroyIcon(i[0]);
        if !ok {
            return None;
        }
        let head = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: N, biHeight: -N, biPlanes: 1, biBitCount: 32, ..Default::default() };
        let screen = GetDC(None);
        let bits = |b: HBITMAP| {
            let mut v = vec![0u8; (N * N * 4) as usize];
            let mut head = BITMAPINFO { bmiHeader: head, ..Default::default() };
            (GetDIBits(screen, b, 0, N as u32, Some(v.as_mut_ptr().cast()), &mut head, DIB_RGB_COLORS) == N).then_some(v)
        };
        let (color, mask) = (Some(info.hbmColor).filter(|b| !b.is_invalid()).and_then(&bits), bits(info.hbmMask));
        ReleaseDC(None, screen);
        let _ = (DeleteObject(info.hbmColor.into()), DeleteObject(info.hbmMask.into()));
        let mut v = color?;
        // icons of long ago have no transparency of their own: the mask says what is empty
        let plain = v.chunks_exact(4).all(|p| p[3] == 0);
        for (n, p) in v.chunks_exact_mut(4).enumerate() {
            p.swap(0, 2);
            if plain {
                p[3] = if mask.as_ref().is_some_and(|m| m[n * 4] != 0) { 0 } else { 255 };
            }
        }
        RgbaImage::from_raw(N as u32, N as u32, v)
    }
}

/// Part of the picture that fills `to` without squeezing it; `at`: which part stays, 0 to 1.
pub fn crop(pic: Vec2, to: Vec2, at: Vec2) -> Rect {
    let part = to / (pic * (to.x / pic.x).max(to.y / pic.y));
    Rect::from_min_size(((Vec2::splat(1.0) - part) * at).to_pos2(), part)
}

/// The colour of a game, for its light and its card.
pub fn tint(ctx: &Context, g: &Game) -> Color32 {
    for kind in [Kind::Cover, Kind::Icon] {
        // the icon only when there is no cover: nobody else needs it
        match get(ctx, g, kind) {
            Look::Pic(p) => return p.tint.unwrap_or(P.soft),
            Look::Wait { far: false } => return P.soft,
            _ => {}
        }
    }
    let mut h = DefaultHasher::new();
    g.name.hash(&mut h);
    [P.rose, P.peach, P.lime, P.teal, P.sky, P.violet, P.corona][h.finish() as usize % 7]
}

/// 0..1 while a picture that just arrived shows itself.
fn arrive(ui: &Ui, p: &Pic) -> f32 {
    if ui.input(|i| i.time) - p.born > 1.0 { 1.0 } else { motion::enter(ui.ctx(), Id::unique(("art", p.tex.id())), motion::SLOW) }
}

/// The cover of a game, or a card of its own. `words`: how much of the name on a card is seen, 0 to 1.
pub fn cover(ui: &Ui, r: Rect, g: &Game, radius: f32, words: f32) {
    if !ui.is_rect_visible(r) {
        return;
    }
    let ground = |c| ui.painter().rect_filled(r, radius, c);
    match get(ui.ctx(), g, Kind::Cover) {
        Look::Wait { far: false } => {
            ground(P.raised);
        }
        Look::Pic(p) => {
            let a = arrive(ui, &p);
            if a < 1.0 {
                ground(P.raised);
            }
            let (size, shown) = (p.tex.resolution_vec2(), Color32::WHITE.gamma_multiply(a));
            if size.x > size.y {
                // a wide picture of the store: whole, over itself in the dark
                let back = crop(size, r.size(), vec2(0.5, 0.5));
                ui.painter().add(RectShape::filled(r, radius, Color32::from_gray(70).gamma_multiply(a)).with_texture(p.tex.id(), back));
                let part = Rect::from_center_size(r.center(), vec2(r.width(), r.width() * size.y / size.x));
                ui.painter().image(p.tex.id(), part, WHOLE, shown);
            } else {
                ui.painter().add(RectShape::filled(r, radius, shown).with_texture(p.tex.id(), crop(size, r.size(), vec2(0.5, 0.5))));
            }
        }
        _ => card(ui, r, g, radius, words),
    }
}

/// A game without a cover: its colour, its icon in a halo and its name.
fn card(ui: &Ui, r: Rect, g: &Game, radius: f32, seen: f32) {
    let (p, tint) = (ui.painter(), tint(ui.ctx(), g));
    p.rect_filled(r, radius, P.card);
    p.add(RectShape::filled(r, radius, tint.gamma_multiply(0.42)).with_texture(ramp(ui.ctx(), false), TURNED));
    let words = r.width() >= 90.0;
    let side = (r.width() * if words { 0.44 } else { 0.62 }).min(r.height() * 0.7).min(104.0);
    let at = r.center() - vec2(0.0, if words { r.height() * 0.08 } else { 0.0 });
    if words {
        ui::crescent(p, at, side * 0.80, side * 0.045, -0.9, tint.gamma_multiply(0.75));
    }
    match get(ui.ctx(), g, Kind::Icon) {
        Look::Pic(i) => {
            p.image(i.tex.id(), Rect::from_center_size(at, Vec2::splat(side)), WHOLE, Color32::WHITE.gamma_multiply(arrive(ui, &i)));
        }
        Look::Wait { .. } => {}
        Look::None => {
            let first = covers::clean_name(&g.name).chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
            p.text(at, egui::Align2::CENTER_CENTER, first, theme::display(side * 0.72), P.strong.gamma_multiply(0.85));
        }
    }
    if words {
        let font = theme::semibold((r.width() * 0.088).clamp(12.0, 17.0));
        let g = ui::text_in(ui, &g.name, font, P.strong.gamma_multiply(seen), r.width() - 24.0, 2);
        p.galley(pos2(r.center().x - g.size().x / 2.0, r.bottom() - r.height() * 0.10 - g.size().y), g, P.strong);
    }
}

/// White that comes out of nothing from top to bottom, or from left to right, for light and shadow with soft ends.
fn ramp(ctx: &Context, across: bool) -> egui::TextureId {
    let id = Id::unique(("art-ramp", across));
    if let Some(t) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return t.id();
    }
    let shades = (0..64).map(|n| { let t = n as f32 / 63.0; Color32::WHITE.gamma_multiply(t * t * (3.0 - 2.0 * t)) }).collect();
    let t = ctx.load_texture("ramp", ColorImage::new(if across { [64, 1] } else { [1, 64] }, shades), TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    t.id()
}

/// How much of the wide art of a game can be drawn now, 0 to 1. Nothing while it is read, so that what was there stays.
pub fn shown(ui: &Ui, g: &Game) -> f32 {
    match get(ui.ctx(), g, Kind::Hero) {
        Look::Pic(p) => arrive(ui, &p),
        Look::Wait { far: false } => 0.0,
        _ => 1.0,
    }
}
/// The wide art of a game over all of `r`, `a` of it (0 to 1).
pub fn wide(ui: &Ui, r: Rect, g: &Game, corners: CornerRadius, a: f32) {
    if a <= 0.0 || !ui.is_rect_visible(r) {
        return;
    }
    let p = ui.painter();
    match get(ui.ctx(), g, Kind::Hero) {
        Look::Pic(pic) => {
            p.add(RectShape::filled(r, corners, Color32::WHITE.gamma_multiply(a)).with_texture(pic.tex.id(), crop(pic.tex.resolution_vec2(), r.size(), vec2(0.5, 0.35))));
        }
        Look::Wait { far: false } => {}
        _ => {
            // no art anywhere: the light of the game, and its icon large
            let tint = tint(ui.ctx(), g);
            p.add(RectShape::filled(r, corners, P.card.gamma_multiply(a)));
            p.add(RectShape::filled(r, corners, tint.gamma_multiply(0.34 * a)).with_texture(ramp(ui.ctx(), false), TURNED));
            let (at, side) = (pos2(lerp(r.x_range(), 0.78), lerp(r.y_range(), 0.46)), r.height() * 0.44);
            ui::glow(ui, r, at, r.height() * 0.95, tint, 0.30 * a);
            ui::crescent(p, at, side * 0.86, side * 0.05, -0.9, tint.gamma_multiply(0.55 * a));
            if let Look::Pic(i) = get(ui.ctx(), g, Kind::Icon) {
                p.image(i.tex.id(), Rect::from_center_size(at, Vec2::splat(side)), WHOLE, Color32::WHITE.gamma_multiply(0.95 * a * arrive(ui, &i)));
            }
        }
    }
}
/// What makes words readable on any art: dark at the bottom and on the left. `ground`: what is behind the art.
pub fn shade(ui: &Ui, r: Rect, corners: CornerRadius, ground: Color32) {
    if !ui.is_rect_visible(r) {
        return;
    }
    dusk(ui, r.with_min_y(lerp(r.y_range(), 0.30)), CornerRadius { nw: 0, ne: 0, ..corners }, ground);
    let left = RectShape::filled(r.with_max_x(lerp(r.x_range(), 0.62)), CornerRadius { ne: 0, se: 0, ..corners }, ground.gamma_multiply(0.80));
    ui.painter().add(left.with_texture(ramp(ui.ctx(), true), TURNED));
}
/// Dark that grows to the bottom of `r`.
pub fn dusk(ui: &Ui, r: Rect, corners: CornerRadius, color: Color32) {
    ui.painter().add(RectShape::filled(r, corners, color).with_texture(ramp(ui.ctx(), false), WHOLE));
}

/// The logo of a game, or its name when it has none that can be read, standing on the lower left corner of `area`.
/// Answers with the top of what it drew, or none while the logo is on its way: the name would only blink.
pub fn title(ui: &Ui, area: Rect, g: &Game) -> Option<f32> {
    let look = get(ui.ctx(), g, Kind::Logo);
    if let Look::Pic(p) = &look {
        let size = p.tex.resolution_vec2();
        let k = (area.width() / size.x).min(area.height() / size.y).min(1.0);
        let at = Rect::from_min_size(area.left_bottom() - vec2(0.0, size.y * k), size * k);
        ui.painter().image(p.tex.id(), at, WHOLE, Color32::WHITE.gamma_multiply(arrive(ui, p)));
        return Some(at.top());
    }
    if let Look::Wait { far: false } = look {
        return None;
    }
    let big = (area.height() * 0.46).clamp(24.0, 44.0);
    let text = ui::text_in(ui, &g.name, theme::display(big), P.strong, area.width(), if area.height() > big * 2.4 { 2 } else { 1 });
    let top = area.bottom() - text.size().y;
    ui.painter().galley(pos2(area.left(), top), text, P.strong);
    Some(top)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn a_picture_fills_without_being_squeezed() {
        let r = crop(vec2(300.0, 450.0), vec2(200.0, 200.0), vec2(0.5, 0.5));
        assert!((r.width() - 1.0).abs() < 1e-6 && (r.height() - 2.0 / 3.0).abs() < 1e-6 && (r.top() - 1.0 / 6.0).abs() < 1e-6);
        let r = crop(vec2(1920.0, 620.0), vec2(1000.0, 235.0), vec2(0.5, 0.0));
        assert!(r.top() == 0.0 && r.width() == 1.0 && (r.height() - 235.0 / (620.0 * 1000.0 / 1920.0)).abs() < 1e-6);
        assert_eq!(crop(vec2(2.0, 3.0), vec2(20.0, 30.0), vec2(0.5, 0.5)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)));
    }
    #[test]
    fn what_was_not_there_is_looked_for_again() {
        let (ctx, g) = (Context::default(), Game { name: "No such game".into(), ..Default::default() });
        let none = || (0..300).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            matches!(get(&ctx, &g, Kind::Cover), Look::None)
        });
        assert!(matches!(get(&ctx, &g, Kind::Cover), Look::Wait { far: false }) && none());
        again();
        // the card that stands for it stays until the answer
        assert!(matches!(get(&ctx, &g, Kind::Cover), Look::Wait { far: true }) && none());
    }
    #[test]
    fn pictures_that_nobody_sees_are_let_go() {
        let mut s = Shelf { watched: true, ..Default::default() };
        for (n, size) in [(1, 0), (2, 5), (3, 7)] {
            s.all.insert((n, Kind::Cover), Entry { slot: Slot::None, size, seen: 0 });
        }
        assert_eq!(sleep(&mut s, true).len(), 2);
        // a new watch begins with the next picture, and what is not there is not asked for again
        assert!(s.asleep && !s.watched && s.all.keys().map(|k| k.0).eq([1]));
    }
    #[test]
    fn logos_lose_their_borders_and_dark_ones_give_way() {
        let mut i = RgbaImage::new(100, 60);
        let bars = |c: [u8; 4], i: &mut RgbaImage| (20..30).chain(50..60).flat_map(|x| (10..30).map(move |y| (x, y))).for_each(|(x, y)| i.put_pixel(x, y, Rgba(c)));
        bars([240, 240, 230, 255], &mut i);
        assert_eq!(logo_of(i.clone()).unwrap().dimensions(), (40, 20));
        // dark letters, also with a light point between them
        bars([30, 26, 20, 255], &mut i);
        assert!(logo_of(i.clone()).is_none());
        i.put_pixel(40, 20, Rgba([255; 4]));
        assert!(logo_of(i).is_none());
        // nothing, and a whole picture
        assert!(logo_of(RgbaImage::new(5, 5)).is_none() && logo_of(RgbaImage::from_fn(64, 64, |x, _| Rgba([(x * 4) as u8, 200, 0, 255]))).is_none());
    }
    #[test]
    fn the_colour_of_a_picture() {
        let red = tint_of(&RgbaImage::from_fn(64, 64, |x, _| if x < 20 { Rgba([200, 20, 30, 255]) } else { Rgba([20, 20, 22, 255]) })).unwrap();
        assert!(red.r() > 180 && red.g() < 130, "{red:?}");
        assert_eq!(tint_of(&RgbaImage::from_pixel(64, 64, Rgba([128, 128, 128, 255]))), None);
        assert_eq!(tint_of(&RgbaImage::new(64, 64)), None);
        // almost black, but blue: light enough to be seen
        let blue = tint_of(&RgbaImage::from_pixel(8, 8, Rgba([0, 0, 90, 255]))).unwrap();
        assert!(blue.b() > 190, "{blue:?}");
    }
    #[test]
    fn a_frame_sends_little_but_always_something() {
        assert!(fits(0, 5 << 20) && fits(1 << 20, 1 << 20) && !fits(1, 3 << 20));
        let mut s = Shelf { frame: 100, ..Default::default() };
        for n in 0..100u64 {
            s.all.insert((n, Kind::Cover), Entry { slot: Slot::None, size: 2 << 20, seen: n });
        }
        forget(&mut s);
        assert_eq!(s.all.values().map(|e| e.size).sum::<usize>(), MEMORY);
        assert!(s.all.values().all(|e| e.seen >= 52));
        // all of them on the screen now: nothing can go
        s.all.values_mut().for_each(|e| (e.seen, e.size) = (99, 4 << 20));
        forget(&mut s);
        assert_eq!(s.all.len(), 48);
    }
    #[test]
    fn a_wide_picture_out_of_a_cover() {
        assert_eq!(soft(&RgbaImage::from_pixel(300, 450, Rgba([9, 9, 9, 255]))).dimensions(), (96, 31));
        assert_eq!(within(RgbaImage::new(600, 900), 400, 600).dimensions(), (400, 600));
        assert_eq!(within(RgbaImage::new(300, 450), 400, 600).dimensions(), (300, 450));
    }
    #[test]
    fn icon_of_a_program_of_windows() {
        let i = icon(Path::new(r"C:\Windows\explorer.exe")).unwrap();
        assert!(i.pixels().any(|p| p[3] == 255) && i.pixels().any(|p| p[3] == 0) && tint_of(&i).is_some());
        assert!(icon(Path::new(r"C:\Windows\win.ini")).is_none() && icon(Path::new(&"x".repeat(300))).is_none());
    }
}
